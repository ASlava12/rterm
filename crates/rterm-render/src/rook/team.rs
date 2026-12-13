//! Named and turn-scoped team boards. Delegated tool results may arrive out of order.
use super::{agents::Agent, project::Project, tool_activity::Call};
use egui::{Color32, Ui};
use serde::Deserialize;
use std::collections::BTreeMap;

fn valid(name: &str) -> bool {
    !name.is_empty()
        && name.len() <= 48
        && name
            .chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_'))
}
struct Assignment<'a> {
    board: Option<&'a str>,
    role: Option<&'a str>,
    task: &'a str,
}
fn parse(input: &str) -> Option<Assignment<'_>> {
    let rest = input.trim_start().strip_prefix("/team")?;
    if !rest.starts_with(char::is_whitespace) {
        return None;
    }
    let rest = rest.trim();
    if let Some(named) = rest.strip_prefix('@') {
        let (name, goal) = named.split_once(char::is_whitespace)?;
        let (role, task) = match goal.trim().strip_prefix(':') {
            Some(targeted) => {
                let (role, task) = targeted.split_once(char::is_whitespace)?;
                if role.len() > 32 || !valid(role) {
                    return None;
                }
                (Some(role), task.trim())
            }
            None => (None, goal.trim()),
        };
        return (valid(name) && !task.is_empty()).then_some(Assignment {
            board: Some(name),
            role,
            task,
        });
    }
    (!rest.is_empty()).then_some(Assignment {
        board: None,
        role: None,
        task: rest,
    })
}
pub fn goal(input: &str) -> Option<&str> {
    Some(parse(input)?.task)
}
pub fn name(input: &str) -> Option<&str> {
    parse(input)?.board
}
pub fn role(input: &str) -> Option<&str> {
    parse(input)?.role
}

pub(super) fn without_role(text: &str) -> &str {
    if let Some((line, rest)) = text.split_once('\n') {
        if line
            .strip_prefix("Поручи задачу роли «")
            .and_then(|s| s.strip_suffix("»."))
            .is_some_and(valid)
        {
            return rest;
        }
    }
    text
}
pub(super) fn retarget(prefix: &str, input: &str) -> String {
    let (background, content) = input
        .strip_prefix("/background ")
        .map_or(("", input), |rest| ("/background ", rest));
    // Include an empty addressed draft when switching workers before typing.
    let placeholder = format!("{content} .");
    let draft = goal(content).unwrap_or_else(|| {
        if name(&placeholder).is_some() {
            ""
        } else {
            content
        }
    });
    if prefix.ends_with('\n') {
        return format!("{background}{prefix}{}", without_role(draft));
    }
    let board = prefix.strip_prefix("/background ").unwrap_or(prefix);
    if let Some(role) = role(&placeholder)
        .filter(|_| name(&placeholder).is_some_and(|n| board == format!("/team @{n} ")))
    {
        return format!("{prefix}:{role}\n{draft}");
    }
    format!("{prefix}{draft}")
}

pub fn directory(
    ui: &mut Ui,
    report: &serde_json::Value,
    p: &Project,
    accent: Color32,
    draft: &mut Option<String>,
) {
    let Some(rows) = report["boards"]
        .as_object()
        .filter(|_| report["sessionId"].as_str() == p.session.as_deref())
    else {
        return;
    };
    if rows.is_empty() {
        ui.weak("Создайте доску через /team @имя задача");
    }
    for (index, (name, data)) in rows.iter().enumerate() {
        if !valid(name) {
            continue;
        }
        let Some(mut board) = Board::parse(data) else {
            continue;
        };
        board.name = Some(name.clone());
        ui.push_id(("saved_team", name), |ui| {
            board.view(ui, index as u64, false, &[], p.session.as_deref(), accent);
            ui.horizontal_wrapped(|ui| {
                if ui
                    .add_enabled(p.available(), egui::Button::new("Продолжить в чате"))
                    .on_hover_text("Добавить имя доски к черновику")
                    .clicked()
                {
                    *draft = Some(format!("/team @{name} "));
                }
                if ui
                    .add_enabled(p.available(), egui::Button::new("В фоне"))
                    .on_hover_text("Подготовить черновик для запуска команды в rookd")
                    .clicked()
                {
                    *draft = Some(format!("/background /team @{name} "));
                }
                for role in board.roles.keys() {
                    if ui
                        .add_enabled(
                            p.available(),
                            egui::Button::new(format!("Поручить · {role}")).small(),
                        )
                        .on_hover_text("Подготовить прямое поручение этому исполнителю")
                        .clicked()
                    {
                        *draft = Some(format!("/team @{name} :{role}\n"));
                    }
                }
            });
        });
    }
}

#[derive(Debug, Deserialize)]
struct Task {
    id: usize,
    title: String,
    after: Vec<usize>,
    owner: Option<String>,
    done: bool,
    #[serde(default)]
    note: String,
}
#[derive(Debug, Deserialize)]
struct Note {
    id: u64,
    author: String,
    text: String,
}
#[derive(Debug, Deserialize)]
struct Exchange {
    session: String,
    status: String,
    #[serde(default)]
    task: String,
    #[serde(default)]
    reply: String,
}
impl Exchange {
    fn label(&self) -> &'static str {
        match self.status.as_str() {
            "running" => "В работе",
            "finished" => "Ответ получен",
            "incomplete" => "Не завершено",
            _ => "Нет подтверждения",
        }
    }
}
#[derive(Debug, Deserialize)]
pub(super) struct Board {
    revision: u64,
    name: Option<String>,
    tasks: Vec<Task>,
    #[serde(default)]
    notes: Vec<Note>,
    #[serde(default)]
    roles: BTreeMap<String, Vec<Exchange>>,
    #[serde(default)]
    roster: BTreeMap<String, Exchange>,
}

impl Board {
    pub fn parse(raw: &serde_json::Value) -> Option<Self> {
        let n = raw["tasks"].as_array()?.len();
        let k = raw
            .get("notes")
            .and_then(|v| v.as_array())
            .map_or(0, Vec::len);
        if n > 32 || k > 12 {
            return None;
        }
        let mut board = Self::deserialize(raw).ok()?;
        for (role, row) in std::mem::take(&mut board.roster) {
            board.roles.entry(role).or_insert_with(|| vec![row]);
        }
        if n + k + board.roles.len() == 0
            || board.roles.len() > 8
            || board.roles.iter().any(|(name, rows)| {
                !valid(name)
                    || name.len() > 32
                    || rows.is_empty()
                    || rows.len() > 4
                    || rows.iter().any(|r| {
                        r.session.len() != 26
                            || !r.session.bytes().all(|c| c.is_ascii_alphanumeric())
                            || r.task.len() > 512
                            || r.reply.len() > 1280
                    })
            })
        {
            return None;
        }
        if board.notes.iter().any(|note| {
            note.id == 0
                || note.id > board.revision
                || note.author.len() != 26
                || !note.author.bytes().all(|b| b.is_ascii_alphanumeric())
                || note.text.is_empty()
                || note.text.len() > 512
                || note.text.chars().any(char::is_control)
        }) {
            return None;
        }
        if board.name.as_deref().is_some_and(|s| !valid(s)) {
            return None;
        }
        for (i, t) in board.tasks.iter().enumerate() {
            if t.id != i + 1
                || t.title.trim().is_empty()
                || t.title.len() > 512
                || t.note.len() > 768
                || t.note.chars().any(char::is_control)
                || t.title.chars().any(char::is_control)
                || t.after.len() > 32
                || t.after.iter().any(|&v| v == 0 || v >= t.id)
                || t.owner
                    .as_ref()
                    .is_some_and(|s| s.len() != 26 || !s.bytes().all(|c| c.is_ascii_alphanumeric()))
                || t.done && t.owner.is_none()
            {
                return None;
            }
        }
        Some(board)
    }
    pub fn latest<'a>(calls: impl Iterator<Item = &'a Call>) -> Option<&'a Self> {
        calls
            .filter_map(|c| c.board.as_ref())
            .max_by_key(|b| b.revision)
    }
    pub fn project(p: &Project) -> Option<&Self> {
        Self::latest(
            p.tasks
                .iter()
                .chain(p.agents.iter().skip(p.team_start).flat_map(|a| &a.calls)),
        )
    }
    pub fn remaining(&self) -> usize {
        self.tasks.iter().filter(|t| !t.done).count()
    }
    fn role(&self, id: &str) -> Option<&str> {
        self.roles
            .iter()
            .find(|(_, h)| h.iter().any(|e| e.session == id))
            .map(|(name, _)| name.as_str())
    }
    pub fn summary(&self) -> String {
        let total = self.tasks.len();
        let label = self
            .name
            .as_ref()
            .map_or_else(|| "Команда".to_string(), |s| format!("@{s}"));
        if total == 0 {
            return format!(
                "{label} · Роли {} · Заметки {}",
                self.roles.len(),
                self.notes.len()
            );
        }
        format!("{label} · {}/{total}", total - self.remaining())
    }
    pub fn view(
        &self,
        ui: &mut Ui,
        key: u64,
        live: bool,
        agents: &[Agent],
        root: Option<&str>,
        accent: Color32,
    ) {
        egui::CollapsingHeader::new(self.summary())
            .id_salt(("team", key))
            .default_open(live)
            .show(ui, |ui| {
                if !self.roles.is_empty() {
                    ui.strong("Исполнители");
                    for (name, history) in &self.roles {
                        let last = history.last().unwrap();
                        let header = format!("{name} · {}", last.label());
                        if last.task.is_empty() {
                            ui.label(header)
                                .on_hover_text("История роли доступна через /teams");
                        } else {
                            egui::CollapsingHeader::new(header)
                                .id_salt(("role", key, name))
                                .show(ui, |ui| {
                                    for row in history.iter().rev() {
                                        ui.weak(format!(
                                            "{} · …{}",
                                            row.label(),
                                            &row.session[20..]
                                        ));
                                        ui.label(&row.task);
                                        if !row.reply.is_empty() {
                                            ui.label(&row.reply);
                                        }
                                        ui.separator();
                                    }
                                });
                        }
                    }
                    ui.separator();
                }
                if !self.notes.is_empty() {
                    ui.strong("Общие заметки");
                    for note in &self.notes {
                        let author = if root == Some(note.author.as_str()) {
                            "Rook"
                        } else {
                            self.role(&note.author).unwrap_or(&note.author[20..])
                        };
                        ui.label(&note.text)
                            .on_hover_text(format!("Заметка #{} · {author}", note.id));
                    }
                    ui.separator();
                }
                for t in &self.tasks {
                    let owner = t.owner.as_deref();
                    let child = agents
                        .iter()
                        .enumerate()
                        .find(|(_, a)| Some(a.id.as_str()) == owner);
                    let label = match (owner, child) {
                        (Some(id), _) if self.role(id).is_some() => {
                            self.role(id).unwrap().to_owned()
                        }
                        (_, Some((i, _))) => format!("агент #{}", i + 1),
                        (Some(id), _) if Some(id) == root => "Rook".into(),
                        (Some(id), _) => format!("…{}", &id[20..]),
                        _ => String::new(),
                    };
                    let deps = t
                        .after
                        .iter()
                        .filter(|id| !self.tasks[**id - 1].done)
                        .map(|id| format!("#{id}"))
                        .collect::<Vec<_>>();
                    let status = if t.done {
                        format!("Готово · {label}")
                    } else if !deps.is_empty() {
                        format!("Ждёт {}", deps.join(", "))
                    } else if !live {
                        "Не завершено".into()
                    } else if owner.is_none() || child.is_some_and(|(_, a)| !a.active()) {
                        "Свободно".into()
                    } else {
                        format!("В работе · {label}")
                    };
                    ui.label(format!("{}. {}", t.id, t.title));
                    if !t.note.is_empty() {
                        ui.label(&t.note);
                    }
                    if t.done {
                        ui.colored_label(accent, status);
                    } else {
                        ui.weak(status);
                    }
                }
                ui.weak("Статус по отчётам агентов");
            });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{project::Remote, Panel};
    use super::*;
    use std::time::{Duration, Instant};
    fn submit(p: &mut Panel, text: &str) {
        p.question = text.into();
        assert!(p.local(None));
        let start = Instant::now();
        while p.project_busy() {
            assert!(start.elapsed() < Duration::from_secs(40), "{}", p.answer);
            p.poll_project(None);
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    #[test]
    fn old_worker_results_cannot_override_a_new_board() {
        let mut p = Project::default();
        let data = serde_json::json!({"toolCallId":"c","status":"completed","_meta":{"rook":{
            "resultSeq":5,"resultObject":"0".repeat(64),"teamBoard":{"revision":12,
            "tasks":[{"id":1,"after":[],"title":"Previous","done":false}]}
        }}});
        let mut agent = Agent::default();
        agent.calls.push(Call::parse(&data).unwrap());
        p.agents.push(agent);
        assert!(Board::project(&p).is_some());
        p.team_start = 1;
        assert!(Board::project(&p).is_none());
    }
    #[test]
    #[ignore = "tests/rook_saved_teams.py"]
    fn saved_team_restart() {
        let dir = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let home = std::path::PathBuf::from(std::env::var_os("ROOK_HOME").unwrap());
        assert_eq!(home.join("project"), std::path::PathBuf::from(&dir));
        assert_eq!(
            home.join("ssh"),
            std::path::PathBuf::from(std::env::var_os("RTERM_TEST_ENDPOINT").unwrap())
        );
        let (_tx, cancel) = std::sync::mpsc::channel();
        let profiles: Vec<Remote> = serde_json::from_str(
            &super::super::call(&["acp", "--ssh-profiles"], vec![], &cancel).unwrap(),
        )
        .unwrap();
        for remote in [false, true] {
            let fresh = || {
                let mut p = Panel::default();
                if remote {
                    p.select_remote("lab", profiles.clone());
                } else {
                    p.project = Some(Project {
                        cwd: dir.clone(),
                        ..Default::default()
                    });
                }
                p
            };
            let mut p = fresh();
            submit(&mut p, "/team @релиз START_BOARD");
            assert!(p.answer.contains("paused"), "{}", p.answer);
            let session = p.project.as_ref().unwrap().session.clone().unwrap();
            drop(p);
            let stopped = std::process::Command::new(std::env::var_os("RTERM_ROOK").unwrap())
                .args(["daemon", "stop"])
                .output()
                .unwrap();
            assert!(stopped.status.success());
            std::thread::sleep(Duration::from_millis(650));
            let mut p = fresh();
            submit(&mut p, &format!("/resume {session}"));
            submit(&mut p, "/teams");
            let report = p
                .project
                .as_ref()
                .unwrap()
                .report
                .as_ref()
                .expect(&p.answer);
            assert_eq!(report["sessionId"], session);
            let board = Board::parse(&report["boards"]["релиз"]).unwrap();
            assert_eq!(board.remaining(), 2);
            assert_eq!(board.tasks[0].note, "Проверить сборку");
            assert!(board.tasks[0].owner.is_none());
            assert_eq!(board.tasks[1].after, [1]);
            submit(&mut p, "/team @релиз CONTINUE_BOARD");
            assert!(p.answer.contains("finished"), "{}", p.answer);
            submit(&mut p, "/teams");
            let report = p
                .project
                .as_ref()
                .unwrap()
                .report
                .as_ref()
                .expect(&p.answer);
            assert_eq!(
                Board::parse(&report["boards"]["релиз"])
                    .unwrap()
                    .remaining(),
                0
            );
            submit(&mut p, "PLAIN_PROMPT");
            assert!(p.answer.contains("plain"), "{}", p.answer);
        }
    }
    #[test]
    fn team_board_rejects_bad_dependencies() {
        let mut board = serde_json::json!({"revision":2,"tasks":[{"id":1,"after":[1],"title":"A","done":false}]});
        assert!(Board::parse(&board).is_none());
        board["tasks"][0]["after"] = serde_json::json!([]);
        assert_eq!(Board::parse(&board).unwrap().remaining(), 1);
        assert_eq!(name("/team @тест-1 проверь"), Some("тест-1"));
        assert_eq!(goal("/team @lab как собрать?"), Some("как собрать?"));
        assert_eq!(role("/team @lab :qa test"), Some("qa"));
        assert_eq!(goal("/team @lab :qa\nКак собрать?"), Some("Как собрать?"));
        assert!(goal("/team @lab :qa").is_none());
        assert!(goal("/team @lab :a/b test").is_none());
        assert!(goal("/team @lab ").is_none());
        assert!(goal("/team @a/b run").is_none());
        assert!(goal("/teams run").is_none());
        assert!(goal("/team ").is_none());
    }
    #[test]
    #[ignore = "tests/rook_team.py"]
    fn team_board_round_trip() {
        let dir = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let (_tx, cancel) = std::sync::mpsc::channel();
        let profiles: Vec<Remote> = serde_json::from_str(
            &super::super::call(&["acp", "--ssh-profiles"], vec![], &cancel).unwrap(),
        )
        .unwrap();
        for remote in [false, true] {
            let mut panel = Panel::default();
            if remote {
                panel.select_remote("lab", profiles.clone());
            } else {
                panel.project = Some(Project {
                    cwd: dir.clone(),
                    ..Default::default()
                });
            }
            panel.question = "/team ROOT_TASK".into();
            assert!(panel.local(None));
            let start = Instant::now();
            let mut live = false;
            while panel.project_busy() {
                assert!(
                    start.elapsed() < Duration::from_secs(40),
                    "{}",
                    panel.answer
                );
                panel.poll_project(None);
                let p = panel.project.as_ref().unwrap();
                if !live && Board::project(p).is_some_and(|b| b.revision == 4) {
                    let board = Board::project(p).unwrap();
                    assert_eq!(board.remaining(), 2);
                    assert_ne!(board.tasks[0].owner, board.tasks[1].owner);
                    assert!(board.tasks.iter().all(|t| p
                        .agents
                        .iter()
                        .any(|a| Some(&a.id) == t.owner.as_ref() && a.active())));
                    std::fs::write(format!("{dir}/observed-{}", u8::from(remote)), []).unwrap();
                    live = true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            let p = panel.project.as_ref().unwrap();
            assert!(
                live && panel.answer.contains("ROOT_TASK_DONE"),
                "{} {} {:?}",
                panel.answer,
                p.notice,
                p.tasks
            );
            assert_eq!(Board::project(p).unwrap().remaining(), 0);
            let id = p.session.clone().unwrap();
            let owner = Board::project(p).unwrap().tasks[1].owner.as_ref().unwrap();
            assert_eq!(owner == &id, remote);
            panel.question = format!("/resume {id}");
            assert!(panel.local(None));
            while panel.project_busy() {
                assert!(start.elapsed() < Duration::from_secs(55));
                panel.poll_project(None);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(
                Board::latest(panel.project.as_ref().unwrap().tasks.iter())
                    .unwrap()
                    .remaining(),
                0
            );

            let fresh = || {
                let mut p = Panel::default();
                if remote {
                    p.select_remote("lab", profiles.clone());
                } else {
                    p.project = Some(Project {
                        cwd: dir.clone(),
                        ..Default::default()
                    });
                }
                p
            };
            let mut p = fresh();
            submit(&mut p, "/background /team @сборка TEAM_DAEMON");
            let id = p
                .project
                .as_ref()
                .unwrap()
                .session
                .clone()
                .expect(&p.answer);
            drop(p);
            let mut p = fresh();
            submit(&mut p, &format!("/resume {id}"));
            let start = Instant::now();
            let mut observed = false;
            loop {
                assert!(start.elapsed() < Duration::from_secs(30), "{}", p.answer);
                p.poll_project(None);
                let r = p
                    .project
                    .as_ref()
                    .unwrap()
                    .report
                    .as_ref()
                    .expect(&p.answer);
                assert_eq!(r["team"], "сборка", "{r}");
                if let Some(b) = Board::parse(&r["board"]) {
                    if !observed && b.notes.len() == 2 {
                        assert_eq!(r["liveBoard"], true);
                        assert_ne!(b.tasks[0].owner, b.tasks[1].owner);
                        for n in &b.notes {
                            let t = if n.text == "WORK_A" { 0 } else { 1 };
                            assert_eq!(b.tasks[t].owner.as_ref(), Some(&n.author));
                            assert_eq!(
                                b.role(&n.author),
                                Some(if t == 0 { "qa" } else { "build" })
                            );
                            assert_eq!(b.roles[b.role(&n.author).unwrap()][0].status, "running");
                        }
                        std::fs::write(format!("{dir}/live-team-{}", u8::from(remote)), [])
                            .unwrap();
                        observed = true;
                    }
                    if r["status"] == "finished" {
                        assert!(observed);
                        assert_eq!(b.remaining(), 0);
                        break;
                    }
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            drop(p);
            assert!(
                std::process::Command::new(std::env::var_os("RTERM_ROOK").unwrap())
                    .args(["daemon", "stop"])
                    .status()
                    .unwrap()
                    .success()
            );
            std::thread::sleep(Duration::from_millis(650));
            let mut p = fresh();
            submit(&mut p, &format!("/resume {id}"));
            submit(&mut p, "/team @сборка TEAM_REOPEN");
            assert!(p.answer.contains("TEAM_REOPEN_DONE"), "{}", p.answer);
            submit(&mut p, "/teams");
            let r = p.project.as_ref().unwrap().report.as_ref().unwrap();
            let board = Board::parse(&r["boards"]["сборка"]).expect("saved roster");
            let qa = &board.roles["qa"];
            assert_eq!(qa.len(), 2);
            assert_ne!(qa[0].session, qa[1].session);
            assert_eq!(qa[0].reply, "WORK_A_DONE");
            assert_eq!(qa[1].reply, "FOLLOW_QA_DONE");
            assert_eq!(board.roles["build"].len(), 1);
            assert!(p
                .project
                .as_mut()
                .unwrap()
                .attachments
                .attach_review("test.txt".into(), "snapshot-731".into()));
            submit(&mut p, "/team @сборка :qa DIRECT_QA");
            assert!(
                p.answer.contains("DIRECT_QA_DONE") && p.answer.contains("qa"),
                "{}",
                p.answer
            );
            submit(&mut p, "/teams");
            let r = p.project.as_ref().unwrap().report.as_ref().unwrap();
            let board = Board::parse(&r["boards"]["сборка"]).unwrap();
            assert_eq!(board.roles["qa"][2].task, "DIRECT_QA");
            assert_eq!(board.roles["qa"][2].reply, "DIRECT_QA_DONE");
            assert_eq!(board.roles["build"].len(), 1);
            submit(&mut p, "/background /team @сборка :build DIRECT_BUILD");
            let started = Instant::now();
            loop {
                assert!(started.elapsed() < Duration::from_secs(30), "{}", p.answer);
                p.poll_project(None);
                let r = p.project.as_ref().unwrap().report.as_ref().unwrap();
                assert_eq!(r["role"], "build", "{r}");
                if r["status"] == "finished" {
                    let b = Board::parse(&r["board"]).unwrap();
                    assert_eq!(b.roles["build"][1].reply, "DIRECT_BUILD_DONE");
                    break;
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let mut first = fresh();
            submit(&mut first, "/team @new :reader DIRECT_NEW");
            assert!(first.answer.contains("DIRECT_NEW_DONE"), "{}", first.answer);
            submit(&mut first, "/teams");
            let r = first.project.as_ref().unwrap().report.as_ref().unwrap();
            let board = Board::parse(&r["boards"]["new"]).unwrap();
            assert_eq!(board.roles["reader"][0].reply, "DIRECT_NEW_DONE");
        }
    }
}
