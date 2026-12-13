//! Snapshots contain inert messages only. A restored pane has a new PTY, even
//! if its ordinal and cwd match. Never reconstruct an executable action.
use super::*;
use serde::{Deserialize, Serialize};
use std::{
    collections::VecDeque,
    fs, io,
    path::{Path, PathBuf},
};

const MAX_BYTES: u64 = 32 * 1024 * 1024;

#[derive(Serialize, Deserialize)]
struct Message {
    // Identify rows that a successful session/load may replace. This
    // conveys no authority to open results and stores no tool output.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    origin: Option<project_plan::Target>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    prompt_bytes: Option<usize>,
    question: String,
    answer: String,
    command: bool,
    observation: String,
    exit: Option<(i32, Option<u64>)>,
    chat: bool,
}
impl Message {
    fn restore(self, uid: u64) -> Turn {
        Turn {
            output: None,
            journal: self.origin.map(|target| transcript::Journal {
                target,
                calls: vec![],
            }),
            tmux_id: None,
            uid,
            activity: Activity::default(),
            source: self.chat.then_some(Source::Chat),
            prompt_bytes: self.prompt_bytes,
            question: self.question,
            answer: self.answer,
            command: self.command,
            exit: self.exit,
            waiting: None,
            observation: self.observation,
            status: "",
        }
    }
}
#[derive(Serialize, Deserialize)]
struct Workspace {
    #[serde(default)]
    follow_jobs: bool,
    #[serde(default)]
    plan: Option<recovery::Recovery>,
    cwd: String,
    remote: Option<project::Remote>,
    session: Option<String>,
}
#[derive(Serialize, Deserialize)]
struct Chat {
    tab: usize,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pane: Option<usize>,
    active: bool,
    title: Option<String>,
    draft: String,
    policy: String,
    budget: String,
    project: Option<Workspace>,
    messages: Vec<Message>,
    pending: VecDeque<String>,
}
#[derive(Serialize, Deserialize)]
struct Window {
    visible: bool,
    width: Option<f32>,
    height: Option<f32>,
    chats: Vec<Chat>,
}

fn task_text(goal: &str, updates: &[String]) -> String {
    std::iter::once(goal)
        .chain(updates.iter().map(String::as_str))
        .collect::<Vec<_>>()
        .join("\n\n")
}
impl Panel {
    fn snapshot(&self, tab: usize, active: bool) -> Chat {
        let mut messages: Vec<_> = self
            .history
            .iter()
            .map(|t| Message {
                origin: t.journal.as_ref().map(|j| j.target.clone()),
                prompt_bytes: t.prompt_bytes,
                question: t.question.clone(),
                answer: t.answer.clone(),
                command: t.command,
                observation: if t.observation.is_empty() {
                    t.status.into()
                } else {
                    t.observation.clone()
                },
                exit: t.exit,
                chat: matches!(t.source, Some(Source::Chat)) && !t.command,
            })
            .collect();
        let mut pending = self.interrupted.clone();
        let interrupted = self.busy()
            || self.controls.is_some()
            || self.proposal.is_some()
            || self.planned.is_some();
        if !self.sent.is_empty() || !self.answer.is_empty() {
            messages.push(Message {
                origin: self
                    .project
                    .as_ref()
                    .filter(|p| p.prompt_log && !interrupted)
                    .and_then(project::Project::plan_target),
                prompt_bytes: self.prompt_bytes,
                question: self.sent.clone(),
                answer: self.answer.clone(),
                command: self.proposal.is_some(),
                observation: if interrupted {
                    "Прервано при выходе · проверьте результат".into()
                } else {
                    String::new()
                },
                exit: None,
                chat: !interrupted && matches!(self.source, Some(Source::Chat)),
            });
        }
        let plan = self.plan_snapshot();
        let goal = if self.planned.as_ref().is_some_and(|p| p.target.is_some())
            || self
                .project
                .as_ref()
                .is_some_and(|p| p.execution.is_some() || p.checking_step || p.recording.is_some())
        {
            None
        } else if let Some(s) = self.controls.as_ref() {
            Some(task_text(&s.goal, &s.run.updates))
        } else if interrupted && !self.sent.is_empty() {
            Some(self.sent.clone())
        } else {
            self.paused.as_ref().map(|p| task_text(&p.goal, &p.updates))
        };
        if let Some(text) = goal.filter(|s| !s.trim().is_empty()) {
            pending.push_front(text);
        }
        let project = self.project.as_ref().map(|p| {
            pending.extend(p.steering.pending.clone());
            pending.extend(p.queued_drafts());
            Workspace {
                follow_jobs: p.jobs.running() > 0,
                plan,
                cwd: p.cwd.clone(),
                remote: p.remote.clone(),
                session: p.session.clone(),
            }
        });
        Chat {
            tab,
            pane: None,
            active,
            title: self.chat_title.clone(),
            draft: if self
                .project
                .as_ref()
                .is_some_and(|p| p.attachments.visible())
            {
                format!("[Прикрепите файлы заново] {}", self.question)
            } else {
                self.question.clone()
            },
            policy: self.policy.name().into(),
            budget: format!(
                "{} {} {}",
                self.budget.steps, self.budget.minutes, self.budget.tokens
            ),
            project,
            messages,
            pending,
        }
    }
    pub(super) fn review_interrupted(&mut self) {
        if let Some(text) = self.interrupted.pop_front() {
            self.question = text;
            self.focus_editor = true;
            self.suggestions = Default::default();
        }
    }
}
impl Chat {
    fn reopen(
        self,
        window: &str,
        targets: &std::collections::HashMap<String, u64>,
        default_uid: u64,
        side: Side,
    ) -> (Panel, bool) {
        let key = match self.pane {
            Some(i) => format!("{window}-{}-{i}", self.tab),
            None => format!("{window}-{}", self.tab),
        };
        let target = targets.get(&key).copied();
        let missing = self.pane.is_some() && target.is_none();
        let mut panel = self.restore(target.unwrap_or(default_uid), side);
        if missing {
            if panel.policy.auto() { panel.policy = Policy::Assist; }
            panel.missing_pane = true;
        }
        (panel, !missing)
    }

    fn restore(self, uid: u64, side: Side) -> Panel {
        let mut panel = Panel {
            uid,
            side,
            chat_title: self.title,
            question: self.draft,
            policy: Policy::parse(&self.policy),
            budget: task::Budget::parse(&self.budget).unwrap_or_default(),
            interrupted: self.pending,
            history: self
                .messages
                .into_iter()
                .rev()
                .take(50)
                .map(|t| t.restore(uid))
                .collect(),
            ..Default::default()
        };
        panel.history.make_contiguous().reverse();
        panel.ensure_chat();
        if let Some(w) = self.project {
            let mut jobs = jobs::Monitor::default();
            jobs.reconnect = w.follow_jobs;
            let mut project = project::Project {
                jobs,
                cwd: w.cwd,
                remote: w.remote,
                session: w.session,
                ..Default::default()
            };
            project.recovery = w.plan.filter(|r| r.matches(&project));
            panel.project = Some(project);
        }
        panel.restored = true;
        panel
    }
}
fn store(dir: &Path, window: &Window) -> io::Result<String> {
    write_snapshot(dir, None, window)
}
pub(super) fn write_snapshot(
    dir: &Path,
    destination: Option<&Path>,
    window: &impl Serialize,
) -> io::Result<String> {
    use io::Write;
    let data = serde_json::to_vec(window)?;
    if data.len() as u64 > MAX_BYTES {
        return Err(io::Error::other("Rook history exceeds 32 MiB"));
    }
    fs::create_dir_all(dir)?;
    let timestamp = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    let tmp = dir.join(format!("window-{timestamp}-{}.tmp", std::process::id()));
    let mut options = fs::OpenOptions::new();
    options.create_new(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&tmp)?;
    let result = (|| {
        f.write_all(&data)?;
        f.sync_all()?;
        drop(f);
        fs::rename(
            &tmp,
            destination
                .map(Path::to_owned)
                .unwrap_or_else(|| tmp.with_extension("json")),
        )
    })();
    if result.is_err() {
        let _ = fs::remove_file(&tmp);
    }
    result.map(|_| tmp.file_stem().unwrap().to_string_lossy().into_owned())
}
pub(super) fn read_snapshot<T: serde::de::DeserializeOwned>(path: &Path) -> io::Result<T> {
    let meta = fs::symlink_metadata(path)?;
    if !meta.is_file() || meta.len() > MAX_BYTES {
        return Err(io::Error::other("invalid Rook history file"));
    }
    let mut bytes = Vec::new();
    fs::File::open(path)?
        .take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)?;
    Ok(serde_json::from_slice(&bytes)?)
}
fn consume(path: &Path) -> io::Result<Window> {
    let window = read_snapshot(path)?;
    // Only the launch winning the unlink may restore this window.
    fs::remove_file(path)?;
    Ok(window)
}
impl App {
    pub(super) fn chat_dir(&self) -> Option<PathBuf> {
        if !enabled() || !self.restore_rook_chats || self.render_test_only {
            return None;
        }
        Some(self.session_path.as_ref()?.with_file_name("rook-chats-v1"))
    }
    pub(crate) fn save_chats(&self) -> Option<String> {
        let dir = self.chat_dir()?;
        let active = self.rook.as_ref()?;
        let mut chats: Vec<_> = self
            .rook_background
            .iter()
            .chain([active])
            .filter(|p| p.chat_id != 0 || !p.question.is_empty())
            .map(|p| {
                let location = self.find_pane_indices_by_uid(p.uid);
                let mut chat = p.snapshot(location.map_or(0, |(i, _)| i), std::ptr::eq(p, active));
                if self.session_save {
                    chat.pane = location.map(|(_, pane)| pane);
                }
                (p.chat_id, chat)
            })
            .collect();
        if chats.is_empty() {
            return None;
        }
        chats.sort_by_key(|(id, _)| *id);
        let window = Window {
            visible: active.visible,
            width: active.width_cells,
            height: active.height_cells,
            chats: chats.into_iter().map(|(_, c)| c).collect(),
        };
        store(&dir, &window)
            .map_err(|e| tracing::warn!("saving Rook chats failed: {e}"))
            .ok()
    }
    pub(crate) fn load_chats(&mut self, targets: &std::collections::HashMap<String, u64>) {
        let Some(dir) = self.chat_dir() else { return };
        let Some(uid) = self.focused_pane().map(|p| p.uid) else {
            return;
        };
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .and_then(|f| f.to_str())
                    .is_some_and(|s| s.starts_with("window-") && s.ends_with(".json"))
            })
            .collect();
        paths.sort();
        let mut visible = false;
        let mut layout = (None, None);
        let mut selected = None;

        for path in paths {
            let w = match consume(&path) {
                Ok(w) => w,
                Err(e) => {
                    tracing::warn!("loading Rook chats failed: {e}");
                    continue;
                }
            };
            visible |= w.visible;
            layout = (w.width, w.height);
            for c in w.chats {
                let active = c.active;
                let window = path.file_stem().unwrap().to_string_lossy();
                let (panel, matched) = c.reopen(&window, targets, uid, self.rook_side);
                if active && matched && panel.uid == uid {
                    selected = Some(self.rook_background.len());
                }
                self.rook_background.push(panel);
            }
        }
        if self.rook_background.is_empty() {
            return;
        }
        let index = selected.or_else(|| self.rook_background.iter().position(|p| p.uid == uid));
        let mut active = index
            .map(|i| self.rook_background.remove(i))
            .unwrap_or_else(|| Panel {
                uid,
                side: self.rook_side,
                policy: Policy::parse(&self.rook_policy),
                ..Default::default()
            });
        active.visible = visible;
        (active.width_cells, active.height_cells) = layout;
        self.rook = Some(active);
        self.sync_terminal_size();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn terminal_results_are_not_written_to_chat_snapshots() {
        let mut p = Panel::default();
        p.history.push_back(Turn {
            question:"diagnose".into(), answer:"make".into(),
            output:terminal_output::Output::from_result(&serde_json::json!({"visibleOutput":"PRIVATE_LOG"})),
            ..Default::default()
        });
        let id = p.history[0].output.as_ref().unwrap().id;
        p.inspect_output(id);
        let saved=serde_json::to_string(&p.snapshot(1,true)).unwrap();
        assert!(saved.contains("diagnose") && !saved.contains("PRIVATE_LOG"));
    }

    #[test]
    fn restored_chat_is_bound_to_original_split_or_loses_auto() {
        let p = Panel {
            policy: Policy::Free,
            question: "draft".into(),
            ..Default::default()
        };
        let targets = std::collections::HashMap::from([
            ("w-1".into(), 18),
            ("w-1-2".into(), 19),
        ]);
        for (pane, expected) in [(None,18),(Some(2),19),(Some(1),5)] {
            let mut c = p.snapshot(1, true);
            c.pane = pane;
            let c: Chat = serde_json::from_slice(&serde_json::to_vec(&c).unwrap()).unwrap();
            let (panel,matched) = c.reopen("w",&targets,5,Side::Left);
            assert_eq!(panel.uid,expected);
            assert_eq!(panel.question,"draft");
            assert_eq!(matched,expected!=5);
            assert_eq!(panel.policy,if matched { Policy::Free } else { Policy::Assist });
        }
    }
    #[test]
    fn only_restores_a_monitor_hint_without_job_commands_output_or_stop_intent() {
        let mut p = Panel::default();
        let mut project = project::Project::default();
        project.jobs.report = serde_json::json!({"jobs":[{"id":"job-a","label":"PRIVATE_CMD","exit_code":null}],"detail":{"output":"PRIVATE_LOG"}});
        project.jobs.stopping = Some("job-a".into());
        p.project = Some(project);
        let text = serde_json::to_string(&p.snapshot(0, true)).unwrap();
        assert!(!text.contains("PRIVATE") && !text.contains("job-a"));
        let restored = serde_json::from_str::<Chat>(&text)
            .unwrap()
            .restore(9, Side::Left)
            .project
            .unwrap();
        assert!(restored.jobs.reconnect);
        assert!(restored.jobs.stopping.is_none());
    }
    #[test]
    fn only_messages_and_drafts_cross_a_restart() {
        let mut p = Panel {
            uid: 7,
            chat_id: 100,
            chat_title: Some("Сервер".into()),
            share_screen: true,
            policy: Policy::Free,
            ..Default::default()
        };
        p.sent = "Обычный вопрос".into();
        p.answer = "Обычный ответ".into();
        p.source = Some(Source::Chat);
        p.finish_turn("");
        p.sent = "Что на экране?".into();
        p.answer = "ответ по логам".into();
        p.source = Some(Source::Once);
        p.finish_turn("");
        p.sent = "Открой файл".into();
        p.question = "Мой черновик".into();
        p.proposal = Some("never_sent".into());
        p.auto_pending = true;
        let mut task = controls::Session::default();
        task.goal = p.sent.clone();
        task.run.updates.push("Только чтение".into());
        task.last_result = Some(serde_json::json!({"screen":"PRIVATE_SCREEN"}));
        p.controls = Some(task);
        let text = serde_json::to_string(&p.snapshot(0, true)).unwrap();
        assert!(!text.contains("never_sent") && !text.contains("PRIVATE_SCREEN"));
        let mut next = serde_json::from_str::<Chat>(&text)
            .unwrap()
            .restore(9, Side::Left);
        assert_eq!(next.uid, 9);
        assert_eq!(next.policy, Policy::Free);
        assert!(
            !next.busy()
                && !next.share_screen
                && next.controls.is_none()
                && next.proposal.is_none()
        );
        assert_eq!(next.history.len(), 3);
        assert_eq!(next.question, "Мой черновик");
        let body = request_body(&next, None);
        assert_eq!(body["history"].as_array().unwrap().len(), 1);
        assert_eq!(body["history"][0]["question"], "Обычный вопрос");
        next.question = "/continue".into();
        next.review_interrupted();
        assert_eq!(next.question, "Открой файл\n\nТолько чтение");
        assert!(!next.busy());
        assert_eq!(next.snapshot(0, true).messages.len(), 3);
    }

    #[test]
    fn unfinished_request_survives_clean_exit_once_and_keeps_followups_inert() {
        let dir = std::env::temp_dir().join(format!(
            "rterm-ordinary-{}-{}",
            std::process::id(),
            chats::next_id()
        ));
        let mut project = project::Project {
            cwd: "/a".into(),
            session: Some("A".repeat(26)),
            ..Default::default()
        };
        project.recording = Some(
            recovery::Recovery::record_request(
                &dir,
                project.plan_target().unwrap(),
                "one",
                Policy::Free,
                0,
            )
            .unwrap(),
        );
        project.queue.push_back(super::super::queue::FollowUp::new(
            "two".into(),
            vec![],
            Policy::Assist,
        ));
        let (tx, events) = mpsc::sync_channel(2);
        let (answers, _rx) = mpsc::channel();
        project.worker = Some(acp::Worker { events, answers });
        let mut p = Panel {
            sent: "one".into(),
            question: "draft".into(),
            project: Some(project),
            plan_dir: Some(dir.clone()),
            ..Default::default()
        };
        let next = p.snapshot(0, true).restore(3, Side::Left);
        assert!(!next.busy() && next.question == "draft");
        assert_eq!(next.interrupted, ["two"]);
        let restored = next.project.unwrap();
        assert_eq!(restored.recovery.unwrap().goal, "one");
        assert!(restored.recording.is_none());
        tx.send(acp::Event::Done(Err("offline".into()))).unwrap();
        p.poll_project(None);
        assert_eq!(p.interrupted, ["two"]);
        assert!(p.project.as_ref().unwrap().queue.is_empty());
        assert_eq!(p.question, "draft");
        p.discard_checkpoint();
        fs::remove_dir(dir).unwrap();
    }
    #[test]
    fn project_session_restored_with_queue_detached() {
        let remote:project::Remote=serde_json::from_value(serde_json::json!({"name":"lab","id":"pinned","cwd":"/cache","host":"test","root":"/srv"})).unwrap();
        let mut p = Panel::default();
        p.select_remote("lab", vec![remote.clone()]);
        let project = p.project.as_mut().unwrap();
        project.session = Some("S1".into());
        project.queue.push_back(super::super::queue::FollowUp::new(
            "следом".into(),
            vec![],
            Policy::Assist,
        ));
        project.permissions.push_back(serde_json::json!({"id":1}));
        let next = p.snapshot(1, false).restore(3, Side::Left);
        let project = next.project.as_ref().unwrap();
        assert_eq!(project.session.as_deref(), Some("S1"));
        assert_eq!(project.remote.as_ref(), Some(&remote));
        assert!(
            project.queue.is_empty() && project.worker.is_none() && project.permissions.is_empty()
        );
        assert_eq!(next.interrupted.back().unwrap(), "следом");
    }
    #[test]
    fn project_plan_restores_only_for_its_original_target_without_authority() {
        let mut p = Panel {
            project: Some(project::Project {
                cwd: "/a".into(),
                session: Some("S1".into()),
                ..Default::default()
            }),
            question: "draft".into(),
            answer: r#"["inspect","edit","verify"]"#.into(),
            ..Default::default()
        };
        p.receive_project_plan("test goal".into());
        let draft = p.planned.take().unwrap();
        p.checkpoint(recovery::Recovery::from_draft(&draft, 1, true).unwrap());
        let value = serde_json::to_value(p.snapshot(1, false)).unwrap();
        let restore = |v| {
            serde_json::from_value::<Chat>(v)
                .unwrap()
                .restore(2, Side::Left)
        };
        let mut next = restore(value.clone());
        assert_eq!(next.question, "draft");
        assert!(next.interrupted.is_empty() && next.planned.is_none() && !next.busy());
        let saved = next.project.as_ref().unwrap().recovery.as_ref().unwrap();
        assert_eq!(saved.done, ["inspect"]);
        assert_eq!(saved.remaining, ["edit", "verify"]);
        assert!(saved.uncertain);
        next.review_remaining(true);
        let mut again = next.snapshot(1, false).restore(3, Side::Left);
        again.check_step(None);
        assert!(!again.busy());
        let draft = again.planned.unwrap();
        assert_eq!(draft.done, ["inspect", "edit"]);
        assert_eq!(draft.items, ["verify"]);
        for key in ["cwd", "session"] {
            let mut other = value.clone();
            other["project"][key] = "changed".into();
            assert!(restore(other).project.unwrap().recovery.is_none());
        }
        let mut old = value;
        old["project"].as_object_mut().unwrap().remove("plan");
        assert!(restore(old).project.unwrap().recovery.is_none());
    }
    #[test]
    fn window_snapshots_are_private_independent_and_consumed_once() {
        let dir = std::env::temp_dir().join(format!(
            "rterm-snapshot-{}-{}",
            std::process::id(),
            chats::next_id()
        ));
        fs::create_dir(&dir).unwrap();
        let w = Window {
            visible: true,
            width: Some(40.),
            height: None,
            chats: vec![Panel::default().snapshot(2, true)],
        };
        let a = store(&dir, &w).unwrap();
        let b = store(&dir, &w).unwrap();
        assert_ne!(a, b);
        let path = dir.join(format!("{a}.json"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        }
        assert_eq!(consume(&path).unwrap().chats[0].tab, 2);
        assert!(consume(&path).is_err());
        assert!(consume(&dir.join(format!("{b}.json"))).unwrap().visible);
        fs::write(&path, "{").unwrap();
        assert!(consume(&path).is_err() && path.exists());
        fs::remove_file(path).unwrap();
        fs::remove_dir(dir).unwrap();
    }
}
