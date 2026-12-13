//! Interactive Git checkouts for independent project chats. The terminal and
//! the original ACP session remain attached to their original directories.
use super::*;
use std::path::{Path, PathBuf};
use std::process::Stdio;

#[derive(Clone, Debug, PartialEq)]
struct Tree {
    path: String,
    head: String,
    branch: Option<String>,
    locked: bool,
    missing: bool,
}
impl Tree {
    fn label(&self) -> &str {
        self.branch.as_deref().unwrap_or("detached HEAD")
    }
    fn short(&self) -> &str {
        self.head.get(..10).unwrap_or(&self.head)
    }
}
#[derive(Debug, PartialEq)]
pub(super) struct Board {
    rows: Vec<Tree>,
    current: usize,
    branches: std::collections::BTreeMap<String, String>,
    editor: u64,
    name: String,
    selected: Option<usize>,
    changes: String,
    confirm: Option<Control>,
}
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Control {
    Create,
    Open(usize),
    Inspect(usize),
    Remove(usize),
}
type Result<T> = std::result::Result<T, String>;

pub(super) fn git(dir: &Path, args: &[&str], cancel: &mpsc::Receiver<()>) -> Result<String> {
    const LIMIT: u64 = 1024 * 1024;
    if cancel.try_recv() != Err(mpsc::TryRecvError::Empty) {
        return Err("Отменено".into());
    }
    let mut cmd = Command::new("git");
    for key in [
        "GIT_DIR",
        "GIT_WORK_TREE",
        "GIT_COMMON_DIR",
        "GIT_INDEX_FILE",
        "GIT_OBJECT_DIRECTORY",
        "GIT_PREFIX",
        "GIT_NAMESPACE",
    ] {
        cmd.env_remove(key);
    }
    let mut child = cmd
        .current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .args([
            "--no-pager",
            "--no-optional-locks",
            "-c",
            "color.ui=false",
            "-c",
            "core.fsmonitor=false",
        ])
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Git · {e}"))?;
    fn read(pipe: impl Read + Send + 'static) -> std::thread::JoinHandle<std::io::Result<Vec<u8>>> {
        std::thread::spawn(move || {
            let mut data = Vec::new();
            pipe.take(LIMIT + 1).read_to_end(&mut data)?;
            Ok(data)
        })
    }
    let out = read(child.stdout.take().unwrap());
    let err = read(child.stderr.take().unwrap());
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(status)) => {
                let bytes = if status.success() { out } else { err }
                    .join()
                    .ok()
                    .and_then(|v| v.ok())
                    .ok_or("Ошибка чтения Git")?;
                if bytes.len() as u64 > LIMIT {
                    return Err("Вывод Git больше 1 МиБ.".into());
                }
                if !status.success() {
                    return Err(format!("Git · {}", String::from_utf8_lossy(&bytes).trim()));
                }
                return String::from_utf8(bytes)
                    .map_err(|_| "Вывод Git содержит данные вне UTF-8".into());
            }
            Ok(None)
                if start.elapsed() < Duration::from_secs(120)
                    && cancel.recv_timeout(Duration::from_millis(15))
                        == Err(mpsc::RecvTimeoutError::Timeout) => {}
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Git прерван. Обновите список.".into());
            }
        }
    }
}

fn list(dir: &Path, name: String, cancel: &mpsc::Receiver<()>) -> Result<Board> {
    let cwd = dir.canonicalize().map_err(|e| e.to_string())?;
    let data = git(dir, &["worktree", "list", "--porcelain", "-z"], cancel)?;
    let mut rows = Vec::new();
    for record in data.split("\0\0").filter(|s| !s.is_empty()) {
        let fields = record.split('\0').collect::<Vec<_>>();
        let get = |prefix: &str| fields.iter().find_map(|s| s.strip_prefix(prefix));
        let path = get("worktree ").ok_or("Git не вернул путь")?;
        if !Path::new(path).is_absolute()
            || path.chars().any(char::is_control)
            || fields.contains(&"bare")
        {
            return Err("Нужен обычный локальный репозиторий с однозначным путём.".into());
        }
        let head = get("HEAD ").ok_or("Нет HEAD")?;
        if !matches!(head.len(), 40 | 64) || !head.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err("Не удалось проверить HEAD".into());
        }
        rows.push(Tree {
            path: path.into(),
            head: head.into(),
            branch: get("branch refs/heads/").map(String::from),
            locked: get("locked").is_some(),
            missing: get("prunable").is_some(),
        });
    }
    let current = rows
        .iter()
        .position(|t| Path::new(&t.path).canonicalize().ok().as_ref() == Some(&cwd))
        .ok_or("Откройте корень Git-репозитория через /project.")?;
    let refs = git(
        dir,
        &[
            "for-each-ref",
            "--format=%(refname:strip=2) %(objectname)",
            "refs/heads/rterm/",
        ],
        cancel,
    )?;
    let branches = refs
        .lines()
        .filter_map(|s| s.split_once(' '))
        .map(|(name, id)| (name.to_owned(), id.to_owned()))
        .collect();
    Ok(Board {
        branches,
        editor: chats::next_id(),
        rows,
        current,
        name,
        selected: None,
        changes: String::new(),
        confirm: None,
    })
}

impl Board {
    fn destination(&self) -> Result<(String, String)> {
        let name = &self.name;
        if name.is_empty()
            || name.len() > 64
            || !name.starts_with(|c: char| c.is_ascii_alphanumeric())
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return Err(
                "Имя до 64 символов · латинские буквы, цифры, дефис и подчёркивание".into(),
            );
        }
        let branch = format!("rterm/{name}");
        let path = format!("{}.rterm-{name}", self.rows[0].path);
        Ok((branch, path))
    }
    fn removable(&self, i: usize) -> bool {
        if i == 0 || i == self.current {
            return false;
        }
        let t = &self.rows[i];
        !t.locked
            && !t.missing
            && t.label().strip_prefix("rterm/").is_some_and(|s| {
                !s.contains('/') && t.path == format!("{}.rterm-{s}", self.rows[0].path)
            })
    }
    fn run(self, dir: &Path, op: Control, cancel: &mpsc::Receiver<()>) -> Result<Self> {
        let mut current = list(dir, self.name.clone(), cancel)?;
        if self.rows != current.rows
            || self.current != current.current
            || self.branches != current.branches
        {
            return Err("Список рабочих каталогов или HEAD изменился. Обновите /worktree.".into());
        }
        match op {
            Control::Create => {
                let (branch, path) = self.destination()?;
                if Path::new(&path).symlink_metadata().is_ok() {
                    return Err("Папка уже существует".into());
                }
                let head = &self.rows[self.current].head;
                if head.bytes().all(|b| b == b'0') {
                    return Err("Сначала создайте первый коммит.".into());
                }
                let existing = self.branches.contains_key(&branch);
                if existing {
                    git(dir, &["worktree", "add", "--", &path, &branch], cancel)?;
                } else {
                    git(
                        dir,
                        &[
                            "worktree",
                            "add",
                            "--no-track",
                            "-b",
                            &branch,
                            "--",
                            &path,
                            head,
                        ],
                        cancel,
                    )?;
                }
                let mut next = list(dir, String::new(), cancel)?;
                next.selected = next.rows.iter().position(|t| t.path == path);
                next.changes = format!("Готово · {branch} · откройте её в новом чате.");
                Ok(next)
            }
            Control::Remove(i) if self.removable(i) => {
                let t = &self.rows[i];
                let path = Path::new(&t.path);
                if path.canonicalize().ok().as_deref() != Some(path)
                    || !git(
                        path,
                        &[
                            "status",
                            "--porcelain=v1",
                            "--ignored",
                            "--untracked-files=all",
                            "--ignore-submodules=none",
                        ],
                        cancel,
                    )?
                    .is_empty()
                {
                    return Err(
                        "В каталоге есть изменения или дополнительные файлы. Удаление отменено."
                            .into(),
                    );
                }
                git(dir, &["worktree", "remove", "--", &t.path], cancel)?;
                list(dir, String::new(), cancel)
            }
            Control::Inspect(i) => {
                let t = &self.rows[i];
                let path = Path::new(&t.path);
                if t.missing || path.canonicalize().ok().as_deref() != Some(path) {
                    return Err("Каталог недоступен".into());
                }
                let status = git(
                    path,
                    &["status", "--short", "--branch", "--untracked-files=normal"],
                    cancel,
                )?;
                let base = if i == self.current || t.head == self.rows[self.current].head {
                    t.head.clone()
                } else {
                    git(
                        path,
                        &["merge-base", &self.rows[self.current].head, &t.head],
                        cancel,
                    )?
                    .trim()
                    .to_owned()
                };
                if !matches!(base.len(), 40 | 64) || !base.bytes().all(|c| c.is_ascii_hexdigit()) {
                    return Err("Нет общей базы".into());
                }
                let delta = git(
                    path,
                    &[
                        "diff",
                        "--no-ext-diff",
                        "--no-textconv",
                        "--no-color",
                        "--stat",
                        "--patch",
                        &base,
                        "--",
                    ],
                    cancel,
                )?;
                current.selected = Some(i);
                current.changes = format!("{status}От общей базы {}\n{delta}", &base[..10]);
                Ok(current)
            }
            _ => Err("Действие недоступно".into()),
        }
    }
}

impl Panel {
    pub(super) fn worktree_list(&mut self, name: String, wake: Option<crate::Waker>) {
        self.begin_turn();
        let Some(p) = self.project.as_ref().filter(|p| p.remote.is_none()) else {
            self.answer = "Откройте локальный репозиторий через /project.".into();
            return;
        };
        let dir = PathBuf::from(&p.cwd);
        self.start_job(wake, move |cancel| {
            list(&dir, name, &cancel).map(Reply::Trees)
        });
    }
    fn worktree_action(&mut self, op: Control, wake: Option<crate::Waker>) {
        if self.busy() {
            return;
        }
        let Some(p) = self.project.as_mut().filter(|p| p.remote.is_none()) else {
            return;
        };
        let Some(b) = p.trees.as_ref() else { return };
        if !matches!(op, Control::Inspect(_))
            && (self.policy == Policy::ReadOnly || b.confirm != Some(op))
        {
            return;
        }
        let dir = PathBuf::from(&p.cwd);
        let b = p.trees.take().unwrap();
        self.start_job(wake, move |cancel| {
            b.run(&dir, op, &cancel).map(Reply::Trees)
        });
    }
    fn independent_chat(&self, i: usize) -> Option<Panel> {
        let row = self.project.as_ref()?.trees.as_ref()?.rows.get(i)?;
        if row.missing || !Path::new(&row.path).is_dir() {
            return None;
        }
        let mut next = Panel {
            uid: self.uid,
            policy: if self.policy == Policy::ReadOnly {
                Policy::ReadOnly
            } else {
                Policy::Assist
            },
            chat_title: Some(row.label().to_string()),
            project: Some(project::Project {
                cwd: row.path.clone(),
                ..Default::default()
            }),
            answer: format!("Рабочий каталог Git · {}\n\n{}", row.label(), row.path),
            ..Default::default()
        };
        next.ensure_chat();
        next.inherit_layout(self);
        Some(next)
    }
}

impl App {
    pub(crate) fn worktree(&mut self, op: Control) {
        let Some(active) = self.rook.as_mut() else {
            return;
        };
        if let Control::Open(i) = op {
            let Some(chat) = active.independent_chat(i) else {
                active.chat_notice = Some("Обновите список через /worktree".into());
                return;
            };
            let id = chat.chat_id;
            self.rook_background.push(chat);
            self.select_chat(id);
            return;
        }
        if let Control::Remove(i) = op {
            let Some(row) = active
                .project
                .as_ref()
                .and_then(|p| p.trees.as_ref())
                .and_then(|b| b.rows.get(i))
            else {
                return;
            };
            if self
                .rook_background
                .iter()
                .filter_map(|p| p.project.as_ref())
                .any(|p| p.remote.is_none() && Path::new(&p.cwd).starts_with(&row.path))
            {
                active.chat_notice = Some("Сначала закройте чаты этого каталога.".into());
                return;
            }
        }
        active.worktree_action(op, self.waker.clone());
    }
}

impl Board {
    pub fn name_id(&self) -> egui::Id {
        egui::Id::new(("rook-worktree-name", self.editor))
    }
}
pub(super) fn view(
    ui: &mut egui::Ui,
    b: &mut Board,
    policy: Policy,
    quick: &mut Option<String>,
    action: &mut Option<gui::Action>,
) {
    let can_write = policy != Policy::ReadOnly;
    if ui.small_button("Обновить список").clicked() {
        *quick = Some("/worktree".into());
    }
    for (i, t) in b.rows.iter().enumerate() {
        let removable = b.removable(i);
        ui.push_id(i, |ui| {
            ui.separator();
            ui.horizontal_wrapped(|ui| {
                if i == b.current {
                    ui.strong("Здесь");
                }
                ui.label(t.label());
                ui.weak(t.short());
                if t.locked {
                    ui.weak("Заблокирован");
                }
            });
            ui.weak(&t.path);
            if t.missing {
                ui.weak("Недоступен");
                return;
            }
            ui.horizontal_wrapped(|ui| {
                if i != b.current && ui.button("Новый чат").clicked() {
                    *action = Some(gui::Action::Worktree(Control::Open(i)));
                }
                if ui.button("Изменения").clicked() {
                    *action = Some(gui::Action::Worktree(Control::Inspect(i)));
                }
                if can_write && removable && ui.small_button("Убрать…").clicked() {
                    b.confirm = Some(Control::Remove(i));
                }
            });
            if b.selected == Some(i) {
                egui::ScrollArea::vertical()
                    .id_salt("changes")
                    .max_height(240.)
                    .show(ui, |ui| {
                        ui.monospace(&b.changes);
                    });
            }
            if can_write && b.confirm == Some(Control::Remove(i)) {
                ui.label("Удалить чистый рабочий каталог? Ветка сохранится.");
                ui.weak("Сначала закройте другие программы в этой папке.");
                confirm(ui, Control::Remove(i), action, &mut b.confirm);
            }
        });
    }
    if !can_write {
        return;
    }
    ui.separator();
    ui.strong("Открыть ветку");
    let id = b.name_id();
    let available = b
        .branches
        .keys()
        .filter(|name| !b.rows.iter().any(|r| r.branch.as_ref() == Some(name)))
        .collect::<Vec<_>>();
    if !available.is_empty() {
        ui.menu_button("Сохранённые ветки", |ui| {
            egui::ScrollArea::vertical()
                .max_height(180.)
                .show(ui, |ui| {
                    for name in available {
                        if ui.button(name).clicked() {
                            b.name = name.trim_start_matches("rterm/").to_owned();
                            b.confirm = None;
                            ui.close_menu();
                        }
                    }
                });
        });
    }
    let base = &b.rows[b.current];

    if ui
        .add(
            egui::TextEdit::singleline(&mut b.name)
                .id(id)
                .hint_text("Имя, например fix-logs")
                .char_limit(64)
                .desired_width(f32::INFINITY),
        )
        .changed()
    {
        b.confirm = None;
    }
    match b.destination() {
        Ok((branch, path)) => {
            if b.rows.iter().any(|t| t.branch.as_ref() == Some(&branch)) {
                ui.weak("Ветка уже открыта. Выберите её в списке выше.");
                return;
            }
            if let Some(head) = b.branches.get(&branch) {
                ui.weak(format!("Существующая ветка · {}", clip(head, 10)));
            } else {
                ui.weak(format!(
                    "Новая ветка от {} · {}",
                    base.label(),
                    base.short()
                ));
            }
            ui.label(branch);
            ui.weak(path);
            if b.confirm == Some(Control::Create) {
                ui.label("Git создаст папку из коммита. Незакоммиченные правки останутся здесь.");
                confirm(ui, Control::Create, action, &mut b.confirm);
            } else if ui.button("Создать каталог…").clicked() {
                b.confirm = Some(Control::Create);
            }
        }
        Err(msg) => {
            ui.weak(msg);
        }
    }
}

fn confirm(
    ui: &mut egui::Ui,
    op: Control,
    action: &mut Option<gui::Action>,
    selection: &mut Option<Control>,
) {
    ui.horizontal_wrapped(|ui| {
        if ui.button("Отмена").clicked() {
            *selection = None;
        }
        if ui.button("Подтвердить").clicked() {
            *action = Some(gui::Action::Worktree(op));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    fn sample() -> Board {
        Board {
            rows: vec![Tree {
                path: "/tmp/test repo".into(),
                head: "0".repeat(40),
                branch: Some("main".into()),
                locked: false,
                missing: false,
            }],
            current: 0,
            name: String::new(),
            branches: Default::default(),
            editor: chats::next_id(),
            changes: String::new(),
            confirm: None,
            selected: None,
        }
    }

    #[test]
    fn only_a_single_branch_component_can_choose_a_sibling() {
        let mut b = sample();
        for bad in [
            "",
            "../oops",
            "/tmp/x",
            "-a",
            "a/b",
            "a.b",
            "two words",
            r"a\b",
            "$(pwd)",
        ] {
            b.name = bad.into();
            assert!(b.destination().is_err(), "{bad}");
        }
        b.name = "test-ui_1".into();
        assert_eq!(
            b.destination().unwrap(),
            (
                "rterm/test-ui_1".into(),
                "/tmp/test repo.rterm-test-ui_1".into()
            )
        );
        assert!(!b.removable(0));
    }

    #[test]
    fn name_editor_does_not_send_or_replace_chat_draft() {
        let b = sample();
        let id = b.name_id();
        let mut panel = Panel {
            question: "Черновик".into(),
            answer: "Git".into(),
            policy: Policy::Assist,
            project: Some(project::Project {
                trees: Some(b),
                ..Default::default()
            }),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(350., 560.));
        let mut frame = |events| {
            let _ = ctx.run(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(panel.widgets(ctx, rect, "1", true, false), None);
                },
            );
        };
        frame(vec![]);
        assert!(ctx.read_response(id).is_some());
        ctx.memory_mut(|m| m.request_focus(id));
        frame(vec![
            egui::Event::Text("feature".into()),
            egui::Event::Key {
                key: egui::Key::Enter,
                physical_key: Some(egui::Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            },
        ]);
        assert_eq!(panel.question, "Черновик");
        assert_eq!(board(&mut panel).name, "feature");
    }
    fn wait(panel: &mut Panel) {
        let start = Instant::now();
        while panel.busy() {
            panel.poll();
            panel.poll_project(None);
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{}",
                panel.answer
            );
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn board(panel: &mut Panel) -> &mut Board {
        let answer = &panel.answer;
        panel
            .project
            .as_mut()
            .unwrap()
            .trees
            .as_mut()
            .unwrap_or_else(|| panic!("{answer}"))
    }
    fn create(panel: &mut Panel, name: &str) -> Panel {
        panel.question = format!("/worktree {name}");
        assert!(panel.local(None));
        wait(panel);
        panel.worktree_action(Control::Create, None);
        assert!(!panel.busy());
        board(panel).confirm = Some(Control::Create);
        panel.policy = Policy::ReadOnly;
        panel.worktree_action(Control::Create, None);
        assert!(!panel.busy());
        panel.policy = Policy::Free;
        panel.question = "original draft".into();
        panel.worktree_action(Control::Create, None);
        wait(panel);
        let i = board(panel).selected.unwrap();
        let chat = panel.independent_chat(i).unwrap();
        assert_eq!(chat.policy, Policy::Assist);
        assert!(chat.project.as_ref().unwrap().session.is_none() && chat.question.is_empty());
        chat
    }
    #[test]
    #[ignore = "run with tests/rook_worktrees.py"]
    fn parallel_worktree_round_trip() {
        let root = PathBuf::from(std::env::var_os("RTERM_TEST_PROJECT").unwrap());
        let (_tx, cancel) = mpsc::channel();
        git(&root, &["init", "-b", "main"], &cancel).unwrap();
        fs::write(root.join("base"), "baseline").unwrap();
        git(&root, &["add", "base"], &cancel).unwrap();
        git(
            &root,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "init",
            ],
            &cancel,
        )
        .unwrap();
        fs::write(root.join("base"), "uncommitted").unwrap();
        let mut original = Panel {
            uid: 7,
            project: Some(project::Project {
                cwd: root.display().to_string(),
                session: Some("original".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let mut a = create(&mut original, "alpha");
        let mut b = create(&mut original, "beta");
        assert_ne!(a.chat_id, b.chat_id);
        for (chat, key) in [(&mut a, "ALPHA"), (&mut b, "BETA")] {
            let path = Path::new(&chat.project.as_ref().unwrap().cwd);
            assert_eq!(fs::read_to_string(path.join("base")).unwrap(), "baseline");
            chat.policy = Policy::Free;
            chat.question = format!("WORK_{key}");
            assert!(chat.local(None));
        }
        let start = Instant::now();
        while a.busy() || b.busy() {
            a.poll_project(None);
            b.poll_project(None);
            assert!(
                start.elapsed() < Duration::from_secs(30),
                "{} / {}",
                a.answer,
                b.answer
            );
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_ne!(
            a.project.as_ref().unwrap().session,
            b.project.as_ref().unwrap().session,
            "{} / {}",
            a.answer,
            b.answer
        );
        for (chat, key) in [(&a, "ALPHA"), (&b, "BETA")] {
            let path = Path::new(&chat.project.as_ref().unwrap().cwd);
            assert_eq!(fs::read_to_string(path.join("note.txt")).unwrap(), key);
        }
        assert_eq!(original.question, "original draft");
        assert_eq!(
            original.project.as_ref().unwrap().session.as_deref(),
            Some("original")
        );
        assert!(!root.join("note.txt").exists());
        assert_eq!(
            fs::read_to_string(root.join("base")).unwrap(),
            "uncommitted"
        );
        let i = board(&mut original).selected.unwrap();
        original.worktree_action(Control::Inspect(i), None);
        wait(&mut original);
        assert!(board(&mut original).changes.contains("note.txt"));
        let path = PathBuf::from(&board(&mut original).rows[i].path);
        drop(b);
        board(&mut original).confirm = Some(Control::Remove(i));
        original.worktree_action(Control::Remove(i), None);
        wait(&mut original);
        assert!(path.join("note.txt").exists());
        assert!(
            original.answer.contains("Удаление отменено"),
            "{}",
            original.answer
        );
        git(&path, &["add", "note.txt"], &cancel).unwrap();
        git(
            &path,
            &[
                "-c",
                "user.name=test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "commit",
                "-m",
                "note",
            ],
            &cancel,
        )
        .unwrap();
        original.question = "/worktree".into();
        assert!(original.local(None));
        wait(&mut original);
        original.worktree_action(Control::Inspect(i), None);
        wait(&mut original);
        assert!(board(&mut original).changes.contains("+BETA"));
        original.question = "/worktree".into();
        assert!(original.local(None));
        wait(&mut original);
        board(&mut original).confirm = Some(Control::Remove(i));
        original.worktree_action(Control::Remove(i), None);
        wait(&mut original);
        assert!(!path.exists(), "{}", original.answer);
        assert_eq!(board(&mut original).rows.len(), 2);
        let reopened = create(&mut original, "beta");
        assert_eq!(reopened.project.unwrap().cwd, path.display().to_string());
        assert!(path.join("base").is_file());
        assert_eq!(fs::read_to_string(path.join("note.txt")).unwrap(), "BETA");
        git(
            &root,
            &["show-ref", "--verify", "refs/heads/rterm/beta"],
            &cancel,
        )
        .unwrap();
    }
}
