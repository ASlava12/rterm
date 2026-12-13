//! Only explicitly attached snapshots enter a submitted project prompt.
use super::{
    acp,
    project::{Project, Remote},
    worktrees::git,
};
use std::{path::Path, sync::mpsc, time::Duration};

#[derive(Clone, Debug, PartialEq, serde::Deserialize)]
struct File {
    path: String,
    code: String,
}
#[derive(Default)]
struct Snapshot {
    branch: String,
    unavailable: bool,
    files: Vec<File>,
    selected: Option<File>,
    patches: Vec<(&'static str, String)>,
    rows: Vec<Vec<std::ops::Range<usize>>>,
}
type Result<T> = std::result::Result<T, String>;

fn snapshot(dir: &Path, selected: Option<File>, cancel: &mpsc::Receiver<()>) -> Result<Snapshot> {
    read_snapshot(dir, selected, cancel).map(index_rows)
}
fn index_rows(mut result: Snapshot) -> Snapshot {
    // Index lines once on the worker, even for large patches in busy chats.
    for (_, text) in &result.patches {
        let mut start = 0;
        let mut rows = Vec::new();
        for line in text.split_inclusive('\n') {
            let end = start + line.trim_end_matches(['\r', '\n']).len();
            rows.push(start..end);
            start += line.len();
        }
        result.rows.push(rows);
    }
    result
}
fn remote_snapshot(
    remote: Remote,
    selected: Option<File>,
    cancel: &mpsc::Receiver<()>,
) -> Result<Snapshot> {
    let mut args = serde_json::json!({"action":"native_git"});
    if let Some(file) = &selected {
        args["path"] = file.path.clone().into();
        args["code"] = file.code.clone().into();
    }
    let worker = acp::start(
        remote.cwd.clone(),
        Some(remote),
        None,
        acp::Request::Report(args),
        None,
    );
    let started = std::time::Instant::now();
    loop {
        if started.elapsed() >= Duration::from_secs(45) {
            return Err("Git не ответил за 45 секунд. Проверьте подключение SSH.".into());
        }
        if cancel.try_recv() != Err(mpsc::TryRecvError::Empty) {
            return Err("Отменено".into());
        }
        match worker.events.recv_timeout(Duration::from_millis(100)) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Ok(acp::Event::Report(report)) => {
                return parse_remote(report, selected).map(index_rows)
            }
            Ok(acp::Event::Done(Err(error))) => return Err(error),
            _ => {
                return Err(
                    "Не удалось получить состояние Git через SSH. Проверьте версию Rook.".into(),
                )
            }
        }
    }
}

fn parse_remote(report: serde_json::Value, selected: Option<File>) -> Result<Snapshot> {
    #[derive(serde::Deserialize)]
    struct Report {
        kind: String,
        branch: String,
        files: Vec<File>,
        selected: Option<File>,
        staged: Option<String>,
        unstaged: Option<String>,
        preview: Option<String>,
        unavailable: Option<bool>,
    }
    let r: Report = serde_json::from_value(report).map_err(|_| "Неверный ответ Git через SSH")?;
    if r.kind != "git_review"
        || r.files
            .iter()
            .any(|f| f.code.len() != 2 || !f.code.is_ascii() || f.path.is_empty())
    {
        return Err("Неизвестный формат Git".into());
    }
    let mut v = Snapshot {
        branch: r.branch,
        files: r.files,
        ..Default::default()
    };
    if r.selected.is_none() {
        if selected.is_some() {
            v.patches
                .push(("Статус файла изменился", "Выберите файл заново.".into()));
        }
        return Ok(v);
    }
    let file = selected
        .filter(|f| Some(f) == r.selected.as_ref() && v.files.contains(f))
        .ok_or("Ответ Git относится к другому файлу")?;
    if file.code == "??" {
        let text = if r.unavailable == Some(true) {
            v.unavailable = true;
            "Предпросмотр недоступен. Проверьте размер, тип и кодировку файла.".into()
        } else {
            r.preview.ok_or("Отсутствует предпросмотр Git")?
        };
        v.patches.push(("Новый файл", text));
    } else {
        for (i, (title, delta)) in [("В индексе", r.staged), ("Рабочий каталог", r.unstaged)]
            .into_iter()
            .enumerate()
        {
            if file.code.as_bytes()[i] != b' ' {
                let text = delta.ok_or("Неполный ответ Git")?;
                v.patches.push((
                    title,
                    if text.is_empty() {
                        "Нет текстовых изменений. Обновите список.".into()
                    } else {
                        text
                    },
                ));
            }
        }
    }
    v.selected = Some(file);
    Ok(v)
}
fn read_snapshot(
    dir: &Path,
    selected: Option<File>,
    cancel: &mpsc::Receiver<()>,
) -> Result<Snapshot> {
    let prefix = git(dir, &["rev-parse", "--show-prefix"], cancel)?;
    let prefix = prefix.strip_suffix('\n').ok_or("Git не вернул каталог")?;
    let status = git(
        dir,
        &[
            "status",
            "--branch",
            "--porcelain=v1",
            "-z",
            "--no-renames",
            "--untracked-files=all",
            "--",
            ".",
        ],
        cancel,
    )?;
    let mut rows = status.split_terminator('\0');
    let branch = rows
        .next()
        .and_then(|s| s.strip_prefix("## "))
        .ok_or("Git не вернул ветку")?;
    let mut view = Snapshot {
        branch: branch.into(),
        ..Default::default()
    };
    for row in rows {
        let code = row.get(..2).ok_or("Неизвестный статус Git")?;
        let path = row
            .get(2..)
            .and_then(|p| p.strip_prefix(' '))
            .and_then(|p| p.strip_prefix(prefix))
            .ok_or("Файл за пределами проекта")?;
        view.files.push(File {
            path: path.to_owned(),
            code: code.into(),
        });
    }
    let Some(file) = selected else {
        return Ok(view);
    };
    if !view.files.contains(&file) {
        view.patches
            .push(("Статус файла изменился", "Выберите файл заново.".into()));
        return Ok(view);
    }
    if file.code == "??" {
        let path = dir.join(&file.path);
        let info = path.symlink_metadata().map_err(|e| e.to_string())?;
        let preview = if !info.is_file() || info.len() > 256 * 1024 {
            view.unavailable = true;
            "Предпросмотр доступен для обычных текстовых файлов до 256 КиБ.".into()
        } else {
            let root = dir.canonicalize().map_err(|e| e.to_string())?;
            if !path
                .canonicalize()
                .is_ok_and(|p| p == root.join(&file.path))
            {
                return Err("Путь файла изменился".into());
            }
            use std::io::Read;
            let mut data = Vec::new();
            std::fs::File::open(path)
                .and_then(|f| f.take(256 * 1024 + 1).read_to_end(&mut data))
                .map_err(|e| e.to_string())?;
            if data.contains(&0) || data.len() > 256 * 1024 {
                view.unavailable = true;
                "Двоичный или слишком большой файл".into()
            } else {
                String::from_utf8(data).unwrap_or_else(|_| {
                    view.unavailable = true;
                    "Файл вне UTF-8".into()
                })
            }
        };
        view.patches.push(("Новый файл", preview));
    } else {
        for (i, title) in ["В индексе", "Рабочий каталог"].iter().enumerate()
        {
            if file.code.as_bytes()[i] == b' ' {
                continue;
            }
            let mut args = vec![
                "--literal-pathspecs",
                "diff",
                "--relative",
                "--no-ext-diff",
                "--no-textconv",
                "--no-color",
                "--no-renames",
            ];
            if i == 0 {
                args.push("--cached")
            }
            args.extend(["--", &file.path]);
            let delta = git(dir, &args, cancel)?;
            view.patches.push((
                title,
                if delta.is_empty() {
                    "Нет текстовых изменений. Обновите список.".into()
                } else {
                    delta
                },
            ));
        }
    }
    view.selected = Some(file);
    Ok(view)
}

struct Pending {
    _cancel: mpsc::Sender<()>,
    result: mpsc::Receiver<Result<Snapshot>>,
}
#[derive(Default)]
pub(super) struct Review {
    view: Snapshot,
    pending: Option<Pending>,
    error: Option<String>,
    reveal: bool,
}
impl Review {
    fn start(&mut self, cwd: String, remote: Option<Remote>, selected: Option<File>) {
        let (stop, cancel) = mpsc::channel();
        let (tx, result) = mpsc::channel();
        self.pending = Some(Pending {
            _cancel: stop,
            result,
        });
        self.error = None;
        self.reveal = true;
        std::thread::spawn(move || {
            let _ = tx.send(match remote {
                Some(profile) => remote_snapshot(profile, selected, &cancel),
                None => snapshot(Path::new(&cwd), selected, &cancel),
            });
        });
    }
    fn poll(&mut self) {
        let Some(p) = &self.pending else { return };
        match p.result.try_recv() {
            Err(mpsc::TryRecvError::Empty) => return,
            Err(_) => self.error = Some("Чтение Git прервано".into()),
            Ok(Err(e)) => self.error = Some(e),
            Ok(Ok(v)) => self.view = v,
        }
        if self.error.is_some() {
            self.view.selected = None;
            self.view.patches.clear();
            self.view.rows.clear();
        }
        self.pending = None;
    }
}
impl Project {
    pub(super) fn open_git(&mut self) {
        let review = self.git.get_or_insert_with(Default::default);
        if review.pending.is_none() {
            review.start(
                self.cwd.clone(),
                self.remote.clone(),
                review.view.selected.clone(),
            )
        }
    }
}
fn display(path: &str) -> String {
    if path.chars().any(char::is_control) {
        format!("{path:?}")
    } else {
        path.to_owned()
    }
}
impl Snapshot {
    fn attach(
        &self,
        draft: &mut super::attachments::Draft,
        section: usize,
        hunk: Option<usize>,
    ) -> bool {
        let Some(file) = &self.selected else {
            return false;
        };
        let Some((title, text)) = self.patches.get(section) else {
            return false;
        };
        if self.unavailable || text.is_empty() {
            return false;
        }
        let (body, part) = if let Some(row) = hunk {
            let Some(span) = self.rows.get(section).and_then(|rows| rows.get(row)) else {
                return false;
            };
            if file.code == "??" || !text[span.clone()].starts_with("@@ ") {
                return false;
            }
            let tail = &text[span.start..];
            let end = tail.find("\n@@ ").map_or(tail.len(), |i| i + 1);
            (
                &tail[..end],
                format!(
                    " · {}",
                    text[span.clone()].split(" @@").next().unwrap_or_default()
                ),
            )
        } else {
            (text.as_str(), String::new())
        };
        if body.lines().any(|line| line.len() > 4096) {
            draft.error =
                Some("В выборе есть сокращённые строки. Выберите другой фрагмент.".into());
            return false;
        }
        let name = display(&file.path);
        let label = if file.code == "??" {
            "new"
        } else if *title == "В индексе" {
            "staged"
        } else {
            "unstaged"
        };
        let filename = file.path.rsplit('/').next().unwrap_or("file");
        let short = display(filename).chars().take(64).collect::<String>();
        draft.attach_review(
            format!("{label}-{short}{part}"),
            format!("Git · {title} · {name}\n{body}"),
        )
    }
}
fn review_button(ui: &mut egui::Ui, draft: &str, ready: bool) -> bool {
    let fits = super::project::is_review(draft)
        || (!draft.trim_start().starts_with(['/', '@']) && draft.chars().count() + 8 <= 4096);
    ui.add_enabled(ready && fits, egui::Button::new("На ревью").small())
        .on_disabled_hover_text("Проверьте вложения и завершите текущую команду")
        .on_hover_text("Прикрепить к черновику /review. Отправка вручную, только чтение.")
        .clicked()
}
pub(super) fn view(
    ui: &mut egui::Ui,
    p: &mut Project,
    accent: egui::Color32,
    draft: &str,
    prefix: &mut Option<&'static str>,
) {
    let Some(r) = &mut p.git else { return };
    r.poll();
    let mut close = false;
    ui.horizontal(|ui| {
        ui.strong(if p.remote.is_some() {
            "Git · SSH"
        } else {
            "Git"
        });
        if r.pending.is_some() {
            ui.spinner();
            ui.ctx().request_repaint_after(Duration::from_millis(80));
        } else if ui.small_button("Обновить").clicked() {
            r.start(p.cwd.clone(), p.remote.clone(), r.view.selected.clone())
        }
        close = ui.small_button("Закрыть").clicked();
    });
    if r.pending.is_none() && std::mem::take(&mut r.reveal) {
        ui.scroll_to_cursor(Some(egui::Align::Min));
    }
    if close {
        p.git = None;
        return;
    }
    if let Some(e) = &r.error {
        ui.colored_label(egui::Color32::LIGHT_RED, e);
        if !r.view.files.is_empty() {
            ui.weak("Список с последнего успешного обновления");
        }
    }
    if r.pending.is_some() || r.view.branch.is_empty() {
        return;
    }
    let v = &r.view;
    ui.label(format!("{} · {}", v.branch, v.files.len()));
    if v.files.is_empty() {
        ui.weak("Нет изменений");
        return;
    }
    ui.weak("Слева индекс · справа рабочий каталог");
    let mut selection = None;
    egui::ScrollArea::vertical()
        .id_salt("git-files")
        .max_height(155.)
        .show_rows(
            ui,
            ui.spacing().interact_size.y,
            v.files.len(),
            |ui, range| {
                for i in range {
                    let file = &v.files[i];
                    let label = display(&file.path);
                    let selected = v.selected.as_ref() == Some(file);
                    if ui
                        .add(
                            egui::Button::new(
                                egui::RichText::new(format!("{}  {}", file.code, label))
                                    .monospace(),
                            )
                            .selected(selected)
                            .truncate(),
                        )
                        .on_hover_text(label)
                        .clicked()
                    {
                        selection = Some((!selected).then(|| file.clone()));
                    }
                }
            },
        );
    if let Some(file) = selection {
        r.start(p.cwd.clone(), p.remote.clone(), file);
        return;
    }
    for (section, ((title, delta), lines)) in v.patches.iter().zip(&v.rows).enumerate() {
        let can_attach = v.selected.is_some()
            && !v.unavailable
            && !delta.is_empty()
            && (v.selected.as_ref().is_some_and(|f| f.code == "??") || delta.starts_with("diff "));
        ui.horizontal_wrapped(|ui| {
            ui.strong(*title);
            if can_attach
                && review_button(ui, draft, p.attachments.ready())
                && v.attach(&mut p.attachments, section, None)
            {
                *prefix = Some("/review ");
            }
        });
        if lines.is_empty() {
            ui.weak("Пустой файл");
            continue;
        }
        let h = ui
            .text_style_height(&egui::TextStyle::Monospace)
            .max(ui.spacing().interact_size.y);
        egui::ScrollArea::both()
            .id_salt(("git-patch", title, &v.selected.as_ref().map(|f| &f.path)))
            .max_height(240.)
            .show_rows(ui, h, lines.len(), |ui, range| {
                for row in range {
                    let span = &lines[row];
                    let line = &delta[span.clone()];
                    let mut text = if line.len() > 4096 {
                        let mut end = 4096;
                        while !line.is_char_boundary(end) {
                            end -= 1
                        }
                        egui::RichText::new(format!("{}… [строка сокращена]", &line[..end]))
                    } else {
                        egui::RichText::new(line)
                    }
                    .monospace();
                    if *title != "Новый файл" {
                        if line.starts_with('+') {
                            text = text.color(accent)
                        } else if line.starts_with('-') {
                            text = text.color(egui::Color32::LIGHT_RED)
                        } else if line.starts_with("@@") {
                            text = text.color(egui::Color32::LIGHT_BLUE)
                        }
                    }
                    ui.horizontal(|ui| {
                        if can_attach
                            && *title != "Новый файл"
                            && line.starts_with("@@ ")
                            && review_button(ui, draft, p.attachments.ready())
                            && v.attach(&mut p.attachments, section, Some(row))
                        {
                            *prefix = Some("/review ");
                        }
                        ui.add(egui::Label::new(text).extend().selectable(true));
                    });
                }
            });
    }
    ui.separator();
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    struct Temp(std::path::PathBuf);
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }
    #[test]
    #[ignore = "run with tests/rook_ssh_git.py"]
    fn remote_git_round_trip() {
        let (_tx, cancel) = mpsc::channel();
        let data = super::super::call(&["acp", "--ssh-profiles"], Vec::new(), &cancel).unwrap();
        let mut panel = super::super::Panel::default();
        panel.select_remote("lab", serde_json::from_str(&data).unwrap());
        panel.question = "/git".into();
        assert!(panel.local(None));
        panel.question = "черновик".into();
        let project = panel.project.as_mut().unwrap();
        let review = project.git.as_mut().unwrap();
        let wait = |r: &mut Review| {
            let start = std::time::Instant::now();
            while r.pending.is_some() {
                assert!(start.elapsed() < Duration::from_secs(30));
                r.poll();
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(r.error.is_none(), "{:?}", r.error);
        };
        wait(review);
        assert_eq!(review.view.files.len(), 5);
        let inspect = |r: &mut Review, name: &str| {
            let f = r
                .view
                .files
                .iter()
                .find(|f| f.path == name)
                .unwrap()
                .clone();
            r.start(project.cwd.clone(), project.remote.clone(), Some(f));
            wait(r);
        };
        inspect(review, "a[1].txt");
        assert_eq!(review.view.patches.len(), 2);
        assert!(review.view.patches[0].1.contains("+index"));
        assert!(!review.view.patches[0].1.contains("other"));
        assert!(review.view.patches[1].1.contains("+working"));
        let large = review
            .view
            .files
            .iter()
            .find(|f| f.path == "big")
            .unwrap()
            .clone();
        review.start(project.cwd.clone(), project.remote.clone(), Some(large));
        let start = std::time::Instant::now();
        while review.pending.is_some() {
            assert!(start.elapsed() < Duration::from_secs(30));
            review.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(review.error.is_some());
        assert!(review.view.selected.is_none() && review.view.patches.is_empty());
        inspect(review, "новый файл");
        assert_eq!(review.view.patches[0].1.trim(), "привет");
        inspect(review, "link");
        assert!(!review.view.patches[0].1.contains("root:"));
        assert!(project.session.is_none());
        assert_eq!(panel.question, "черновик");
        assert!(!panel.project_busy());
    }

    #[test]
    fn remote_selection_must_match_the_status_and_the_request() {
        let f = File {
            path: "a".into(),
            code: " M".into(),
        };
        let mut data = serde_json::json!({"kind":"git_review","branch":"main",
            "files":[{"path":"b","code":" M"}],"unstaged":"other",
            "selected":{"path":"b","code":" M"}});
        assert!(parse_remote(data.clone(), Some(f.clone())).is_err());
        data["selected"] = serde_json::Value::Null;
        let v = parse_remote(data, Some(f)).unwrap();
        assert!(v.selected.is_none());
        assert_eq!(v.patches[0].0, "Статус файла изменился");
    }

    #[test]
    fn only_selected_hunk_is_attached_and_queueable() {
        use super::super::{Panel, Policy};
        let snapshot=index_rows(Snapshot{
            selected:Some(File{path:"src/тест.rs".into(),code:" M".into()}),
            patches:vec![("Рабочий каталог","diff --git a/file b/file\n@@ -1 +1 @@\n-secret\n+other\n@@ -70 +70 @@ fn check()\n-old\n+fixed\n".into())],
            ..Default::default()
        });
        let mut p = Panel {
            policy: Policy::Free,
            project: Some(Project {
                accepting: true,
                worker: Some(acp::Worker {
                    events: mpsc::channel().1,
                    answers: mpsc::channel().0,
                }),
                ..Default::default()
            }),
            question: "/review найди регрессии".into(),
            ..Default::default()
        };
        let project = p.project.as_mut().unwrap();
        assert!(!project.can_queue(&p.question));
        assert!(snapshot.attach(&mut project.attachments, 0, Some(4)));
        assert!(snapshot.attach(&mut project.attachments, 0, Some(4)));
        assert_eq!(project.attachments.files.len(), 1);
        assert!(project.can_queue(&p.question));
        assert!(p.local(None));
        let project = p.project.as_mut().unwrap();
        assert!(project.attachments.files.is_empty());
        let q = project.queue.pop_front().unwrap();
        let (question, files) = (q.text, q.files);
        let data = super::super::attachments::prompt(&question, &files);
        let text = data[1]["resource"]["text"].as_str().unwrap();
        assert!(text.contains("src/тест.rs") && text.ends_with("+fixed\n"));
        assert!(!text.contains("secret"));
        assert_eq!(p.policy, Policy::Free);
    }

    #[test]
    #[ignore = "run with tests/rook_attachments.py"]
    fn git_review_round_trip() {
        use super::super::{Panel, Policy};
        let dir = std::path::PathBuf::from(std::env::var_os("RTERM_TEST_ATTACHMENTS").unwrap());
        let mut p = Panel {
            policy: Policy::Free,
            question: "/review проверь изменение".into(),
            project: Some(Project {
                cwd: dir.to_string_lossy().into_owned(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let (_tx, cancel) = mpsc::channel();
        git(&dir, &["init", "--quiet"], &cancel).unwrap();
        let name = "review.txt";
        let path = dir.join(name);
        let base = format!("old\n{}unchanged\n", "stable\n".repeat(18));
        fs::write(&path, &base).unwrap();
        git(&dir, &["add", "--", name], &cancel).unwrap();
        fs::write(
            &path,
            base.replace("old", "review-792")
                .replace("unchanged", "unselected-123"),
        )
        .unwrap();
        let file = File {
            path: name.into(),
            code: "AM".into(),
        };
        let snap = snapshot(&dir, Some(file), &cancel).unwrap();
        let index = snap.rows[1]
            .iter()
            .position(|span| snap.patches[1].1[span.clone()].starts_with("@@ "))
            .unwrap();
        assert!(snap.attach(&mut p.project.as_mut().unwrap().attachments, 1, Some(index)));
        fs::write(&path, "changed-after-selection").unwrap();
        assert!(p.local(None));
        assert!(p.project_busy());
        let start = std::time::Instant::now();
        while p.project_busy() {
            assert!(start.elapsed() < Duration::from_secs(40));
            p.poll_project(None);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(p.answer.contains("attachments-ok"), "{}", p.answer);
        assert_eq!(p.policy, Policy::Free);
        assert_eq!(fs::read_to_string(path).unwrap(), "changed-after-selection");
        assert!(!p.sent.contains("review-792"));
    }

    #[test]
    fn click_review_adds_one_hunk_without_sending_the_draft() {
        use super::super::Panel;
        use egui::{Context, Event, Modifiers, PointerButton, RawInput, Rect, Shape};
        let view = index_rows(Snapshot {
            branch: "main".into(),
            selected: Some(File {
                path: "a".into(),
                code: " M".into(),
            }),
            files: vec![File {
                path: "a".into(),
                code: " M".into(),
            }],
            patches: vec![(
                "Рабочий каталог",
                "diff --git a/a b/a\n@@ -1 +1 @@\n-old\n+new\n@@ -25 +25 @@\n-unrelated\n+other\n"
                    .into(),
            )],
            ..Default::default()
        });
        let mut panel = Panel {
            question: "проверь границы".into(),
            project: Some(Project {
                cwd: "/test".into(),
                git: Some(Review {
                    view,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let ctx = Context::default();
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(350., 650.));
        let mut frame = |events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(panel.widgets(ctx, rect, "1", true, false), None);
                },
            )
        };
        frame(vec![]);
        let out = frame(vec![]);
        let pos = out
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "На ревью" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .nth(1)
            .expect("first hunk");
        for pressed in [true, false] {
            frame(vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: PointerButton::Primary,
                    pressed,
                    modifiers: Modifiers::NONE,
                },
            ]);
        }
        assert_eq!(panel.question, "/review проверь границы");
        assert!(!panel.project_busy());
        let files = &panel.project.as_ref().unwrap().attachments.files;
        assert_eq!(files.len(), 1);
        assert!(files[0].text().unwrap().ends_with("+new\n"));
    }

    #[test]
    fn opening_review_keeps_the_chat_draft_and_answer() {
        use super::super::Panel;
        let mut panel = Panel {
            question: "мой черновик".into(),
            answer: "ответ".into(),
            project: Some(Project {
                cwd: env!("CARGO_MANIFEST_DIR").into(),
                ..Default::default()
            }),
            ..Default::default()
        };
        let project = panel.project.as_mut().unwrap();
        project.open_git();
        let review = project.git.as_mut().unwrap();
        let start = std::time::Instant::now();
        while review.pending.is_some() {
            assert!(start.elapsed() < Duration::from_secs(10));
            review.poll();
            std::thread::sleep(Duration::from_millis(10));
        }
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(350., 560.));
        let _ = ctx.run(
            egui::RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                assert_eq!(panel.widgets(ctx, rect, "1", true, false), None);
            },
        );
        assert_eq!(panel.question, "мой черновик");
        assert_eq!(panel.answer, "ответ");
        assert!(!panel.project_busy());
    }
    #[test]
    fn staged_and_unstaged_are_separate_and_literal() {
        let path = std::env::temp_dir().join(format!(
            "rterm-review-{}-{}",
            std::process::id(),
            super::super::chats::next_id()
        ));
        fs::create_dir(&path).unwrap();
        let temp = Temp(path);
        let root = &temp.0;
        let (_tx, cancel) = mpsc::channel();
        git(root, &["init", "--quiet"], &cancel).unwrap();
        let dir = root.join("nested");
        fs::create_dir(&dir).unwrap();
        let name = "a[1].txt";
        fs::write(dir.join(name), "index\n").unwrap();
        fs::write(dir.join("a1.txt"), "wrong\n").unwrap();
        fs::write(root.join("outside"), "hidden").unwrap();
        git(root, &["add", "--", "."], &cancel).unwrap();
        fs::write(dir.join(name), "local\n").unwrap();
        fs::write(dir.join("новый файл"), "текст").unwrap();
        let view = snapshot(&dir, None, &cancel).unwrap();
        assert_eq!(view.files.len(), 3);
        let file = view.files.iter().find(|f| f.path == name).unwrap();
        assert_eq!(file.code, "AM");
        let delta = snapshot(&dir, Some(file.clone()), &cancel).unwrap();
        assert_eq!(delta.patches.len(), 2);
        assert!(delta.patches[0].1.contains("+index"));
        assert!(!delta.patches[0].1.contains("wrong"));
        assert!(delta.patches[1].1.contains("+local"));
        let new = view.files.iter().find(|f| f.code == "??").unwrap();
        assert_eq!(
            snapshot(&dir, Some(new.clone()), &cancel).unwrap().patches[0].1,
            "текст"
        );
        fs::remove_file(dir.join("новый файл")).unwrap();
        assert!(snapshot(&dir, Some(new.clone()), &cancel)
            .unwrap()
            .selected
            .is_none());
        assert_eq!(fs::read_to_string(dir.join(name)).unwrap(), "local\n");
    }
}
