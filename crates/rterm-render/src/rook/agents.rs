//! ACP child identities are scoped to a single connection and must be announced
//! by their parent before we accept progress or permission requests.
use super::{acp::Event, project::Project};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Default)]
pub(super) struct Routes(HashMap<String, String>);
impl Routes {
    pub fn owns(&self, root: Option<&str>, id: &str) -> bool {
        root.is_some_and(|r| !r.is_empty() && (r == id || self.0.contains_key(id)))
    }
    pub fn route(&mut self, root: Option<&str>, id: &str, u: &Value) -> Option<Event> {
        if !self.owns(root, id) {
            return None;
        }
        let kind = u["sessionUpdate"].as_str()?;
        let child = match kind {
            "subagent_update" => {
                let child = u["sessionId"].as_str()?;
                if child.is_empty() || child.len() > 64 || Some(child) == root {
                    return None;
                }
                if let Some(parent) = self.0.get(child) {
                    if parent != id {
                        return None;
                    }
                } else if self.0.len() < 1024 {
                    self.0.insert(child.to_owned(), id.to_owned());
                } else {
                    return None;
                }
                child
            }
            "session_message" => {
                let child = u["recipientSessionId"].as_str()?;
                if self.0.get(child)? != id || u["senderSessionId"] != id {
                    return None;
                }
                child
            }
            _ if Some(id) == root => return super::acp::update(u),
            "session_message_chunk"
                if u["senderSessionId"] == id && u["recipientSessionId"] == *self.0.get(id)? =>
            {
                id
            }
            "tool_call" | "tool_call_update" | "usage_update" => id,
            _ => return None,
        };
        Some(Event::Child(
            child.to_owned(),
            self.0.get(child)?.clone(),
            u.clone(),
        ))
    }
}

#[derive(Default)]
pub(super) struct Agent {
    pub key: u64,
    pub observed: Option<(std::time::Instant, Option<std::time::Instant>)>,
    pub id: String,
    pub parent: String,
    pub title: String,
    pub assignment: String,
    pub state: String,
    pub output: String,
    pub calls: Vec<super::tool_activity::Call>,
    pub can_stop: bool,
    pub can_message: bool,
    pub composing: bool,
    pub draft: String,
    pub sent: Vec<String>,
    pub queued: usize,
    pub received: usize,
    pub stopping: bool,
    pub usage: Option<(u64, u64)>,
    message: String,
}
impl Agent {
    pub fn editor_id(&self) -> egui::Id {
        egui::Id::new(("agent-message", self.key))
    }
    pub fn ready(&self) -> bool {
        self.can_message
            && self.active()
            && !self.stopping
            && self.received == self.sent.len()
            && self.sent.len() < 32
    }
    pub fn active(&self) -> bool {
        matches!(self.state.as_str(), "running" | "requires_action")
    }
    pub fn label(&self) -> &'static str {
        if self.stopping {
            return "Останавливается";
        }
        match self.state.as_str() {
            "running" => "В работе",
            "requires_action" => "Ждёт решения",
            "end_turn" => "Готово",
            "cancelled" => "Остановлен",
            "error" => "Ошибка",
            "max_turn_requests" => "Лимит шагов",
            "max_tokens" => "Лимит токенов",
            _ => "Нет данных о завершении",
        }
    }
    fn apply(&mut self, u: &Value) {
        match u["sessionUpdate"].as_str().unwrap_or_default() {
            "subagent_update" => {
                if let Some(title) = u["title"].as_str() {
                    self.title = title.chars().take(256).collect();
                }
                if let Some(task) = u["description"].as_str() {
                    self.assignment = task.chars().take(1024).collect();
                }
                let control = &u["_meta"]["rook"];
                if let Some(enabled) = control["messageChild"].as_bool() {
                    self.can_message = enabled;
                    let seq = control["queued"].as_u64().unwrap_or(0) as usize;
                    let heard = control["received"].as_u64().unwrap_or(0) as usize;
                    if seq <= self.sent.len() && heard <= seq {
                        self.queued = self.queued.max(seq);
                        self.received = self.received.max(heard);
                    }
                }
                self.can_stop |= u["_meta"]["rook"]["cancelChild"] == true;
                let state = &u["state"];
                if let Some(status) = state["state"].as_str() {
                    self.state = if status == "idle" {
                        state["stopReason"].as_str().unwrap_or("unknown")
                    } else {
                        status
                    }
                    .into();
                    if !self.active() {
                        self.stopping = false;
                        self.can_stop = false;
                    }
                }
            }
            "session_message" => {
                if let Some(text) = u["content"][0]["text"].as_str() {
                    self.assignment = text.chars().take(8192).collect();
                }
            }
            "session_message_chunk" => {
                if let Some(text) = u["content"]["text"].as_str() {
                    let msg = u["messageId"].as_str().unwrap_or_default();
                    if self.message != msg {
                        self.message = msg.into();
                        self.output.clear();
                    }
                    if self.output.len() < 32768 {
                        let mut end = text.len().min(32768 - self.output.len());
                        while !text.is_char_boundary(end) {
                            end -= 1;
                        }
                        self.output.push_str(&text[..end]);
                        if end < text.len() {
                            self.output.push('…');
                        }
                    }
                }
            }
            _ => match super::acp::update(u) {
                Some(Event::Usage(used, size)) => self.usage = Some((used, size)),
                Some(Event::Task(call)) => call.merge(&mut self.calls, 128),
                _ => {}
            },
        }
    }
}
impl Project {
    pub fn child_event(&mut self, id: String, parent: String, update: Value) {
        let agent = if let Some(a) = self.agents.iter_mut().find(|a| a.id == id) {
            a
        } else {
            self.agents.push(Agent {
                key: super::chats::next_id(),
                id,
                parent,
                ..Default::default()
            });
            self.agents.last_mut().unwrap()
        };
        let was_active = agent.active();
        agent.apply(&update);
        // Replay has no reliable wall-clock information. Measure live
        // intervals from their first actual announcement to the idle update.
        if !self.loading && !was_active && agent.active() {
            agent.observed = Some((std::time::Instant::now(), None));
        } else if was_active && !agent.active() {
            if let Some((_, end)) = agent.observed.as_mut() {
                *end = Some(std::time::Instant::now());
            }
        }
        if !agent.active() {
            self.forms.retain(|f| f.owner != agent.id);
            self.permissions
                .retain(|v| v["params"]["sessionId"] != agent.id);
        }
    }
    pub fn message_agent(&mut self, id: &str) -> bool {
        let (Some(worker), Some(root)) = (&self.worker, &self.session) else {
            return false;
        };
        let Some(agent) = self.agents.iter_mut().find(|a| a.id == id && a.ready()) else {
            return false;
        };
        let text = agent.draft.trim();
        if self.loading || text.is_empty() || text.len() > 4096 {
            return false;
        }
        let sequence = agent.sent.len() + 1;
        if worker.answers.send(json!({"jsonrpc":"2.0","method":"_rook/message_child","params":{"sessionId":root,"childId":id,"sequence":sequence,"text":text}})).is_err(){return false;}
        agent.sent.push(text.into());
        agent.draft.clear();
        agent.composing = false;
        true
    }
    pub fn stop_agent(&mut self, id: &str) {
        let (Some(worker), Some(root)) = (&self.worker, &self.session) else {
            return;
        };
        if let Some(agent) = self
            .agents
            .iter_mut()
            .find(|a| a.id == id && a.active() && a.can_stop && !a.stopping)
        {
            if worker.answers.send(json!({"jsonrpc":"2.0","method":"_rook/cancel_child","params":{"sessionId":root,"childId":id}})).is_ok(){
                agent.stopping=true;
                self.forms.retain(|f|f.owner!=id);
                self.permissions.retain(|v|v["params"]["sessionId"]!=id);
            }
        }
    }
    pub fn end_observation(&mut self) {
        for agent in self.agents.iter_mut().filter(|a| a.active()) {
            agent.state = "unknown".into();
            agent.observed = None;
            agent.stopping = false;
            agent.can_stop = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rook::{acp::Worker, Panel};
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };
    #[test]
    fn only_announced_descendants_can_report_or_prompt() {
        let mut routes = Routes::default();
        let root = Some("root");
        let announce = |id: &str| json!({"sessionUpdate":"subagent_update","sessionId":id,"state":{"state":"running"}});
        assert!(!routes.owns(root, "a"));
        assert!(routes.route(root, "unrelated", &announce("a")).is_none());
        assert!(routes.route(root, "root", &announce("a")).is_some());
        assert!(routes.owns(root, "a"));
        assert!(routes.route(root, "a", &announce("b")).is_some());
        assert!(routes.route(root, "b", &announce("a")).is_none());
        assert!(routes.route(root, "b", &announce("root")).is_none());
        assert!(routes
            .route(
                root,
                "b",
                &json!({"sessionUpdate":"agent_thought_chunk","content":{"text":"hidden"}})
            )
            .is_none());
        assert!(routes.route(root,"b",&json!({"sessionUpdate":"session_message_chunk","senderSessionId":"b","recipientSessionId":"root","content":{"text":"wrong parent"}})).is_none());
        assert!(routes.route(root,"b",&json!({"sessionUpdate":"session_message_chunk","senderSessionId":"b","recipientSessionId":"a","content":{"text":"done"}})).is_some());
    }

    #[test]
    fn stopping_one_agent_does_not_answer_another_permission() {
        let (answers, rx) = mpsc::channel();
        let mut p = Project {
            session: Some("root".into()),
            worker: Some(Worker {
                events: mpsc::channel().1,
                answers,
            }),
            ..Default::default()
        };
        for id in ["a", "b"] {
            p.child_event(id.into(),"root".into(),json!({"sessionUpdate":"subagent_update","state":{"state":"requires_action"},"_meta":{"rook":{"cancelChild":true}}}));
            p.permissions.push_back(json!({"params":{"sessionId":id}}));
        }
        p.stop_agent("a");
        p.stop_agent("a");
        assert_eq!(rx.try_recv().unwrap()["params"]["childId"], "a");
        assert!(rx.try_recv().is_err());
        assert_eq!(p.permissions.len(), 1);
        assert_eq!(p.permissions[0]["params"]["sessionId"], "b");
        p.stop();
        assert_eq!(p.agents[0].state, "unknown");
    }

    #[test]
    #[ignore = "run with tests/rook_agents.py"]
    fn delegated_project_round_trip() {
        fn read_output(panel: &mut Panel, widget: u64) -> Result<String, String> {
            panel.open_output(widget, false, None);
            let start = Instant::now();
            loop {
                panel.poll_project(None);
                let viewer = panel.project.as_ref().unwrap().viewer.as_ref().unwrap();
                if !viewer.loading() {
                    break;
                }
                assert!(start.elapsed() < Duration::from_secs(10));
                std::thread::sleep(Duration::from_millis(10));
            }
            let viewer = panel.project.as_mut().unwrap().viewer.take().unwrap();
            if let Some(e) = viewer.error {
                Err(e)
            } else {
                Ok(viewer.text)
            }
        }
        let dir = std::env::var("RTERM_TEST_AGENTS").unwrap();
        let data = format!(
            "{}СЕРЕДИНА{}",
            "строка абвгд\n".repeat(220),
            "другая строка\n".repeat(220)
        );
        std::fs::write(std::path::Path::new(&dir).join("long.txt"), data).unwrap();
        let mut panel = Panel {
            project: Some(Project {
                cwd: dir,
                ..Default::default()
            }),
            question: "ROOT_TASK".into(),
            ..Default::default()
        };
        assert!(panel.local(None));
        let start = Instant::now();
        let mut cancelled = false;
        while panel.project_busy() {
            assert!(start.elapsed() < Duration::from_secs(40));
            panel.poll_project(None);
            let project = panel.project.as_mut().unwrap();
            if let Some(v) = project.permissions.front() {
                let id = v["params"]["sessionId"].as_str().unwrap().to_string();
                if let Some(agent) = project.agents.iter_mut().find(|a| a.id == id) {
                    assert!(agent.can_stop);
                    if agent.title.contains("CHILD_ALPHA") {
                        assert!(agent.ready());
                        agent.draft = "только для первого".into();
                        assert!(project.message_agent(&id));
                        assert!(!project.message_agent(&id));
                        panel.question = "только для основного".into();
                        panel.steer_project();
                        assert!(panel.question.is_empty());
                        panel.question = "черновик сохранён".into();
                        let project = panel.project.as_mut().unwrap();
                        assert!(project.steering.pending.is_some());
                        assert_eq!(
                            project.permissions.front().unwrap()["params"]["sessionId"],
                            id
                        );
                        project.answer(Some("once"));
                        continue;
                    }
                    assert!(agent.title.contains("CHILD_BETA"));
                    // A cancelled write can pause the entire family for recovery.
                    // Let the approved sibling finish before cancelling.
                    if project
                        .agents
                        .iter()
                        .any(|a| a.title.contains("CHILD_ALPHA") && !a.active())
                    {
                        project.stop_agent(&id);
                        cancelled = true;
                    } else {
                        project.permissions.rotate_left(1);
                    }
                } else {
                    project.answer(Some("once"));
                }
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let p = panel.project.as_ref().unwrap();
        assert!(
            cancelled,
            "{} · {:?}",
            panel.answer,
            p.agents
                .iter()
                .map(|a| (&a.title, &a.state))
                .collect::<Vec<_>>()
        );
        let first = p
            .agents
            .iter()
            .find(|a| a.title.contains("CHILD_ALPHA"))
            .unwrap();
        assert!(
            first
                .calls
                .iter()
                .any(|c| c.title.contains("alpha.txt") && c.output.is_some()),
            "{:?}",
            first.calls
        );
        assert!(
            p.tasks
                .iter()
                .any(|c| c.title == "delegate" && c.output.is_some()),
            "{:?}",
            p.tasks
        );
        let error = p
            .tasks
            .iter()
            .find(|c| c.status == "failed" && c.title.contains("missing-for-preview"))
            .expect("missing file must be a failed tool");
        let preview = error
            .output
            .clone()
            .filter(|s| !s.is_empty())
            .expect("diagnostic");
        assert_eq!((first.queued, first.received), (1, 1), "{}", panel.answer);
        assert_eq!(panel.question, "черновик сохранён");
        assert!(
            panel.sent.contains("только для основного"),
            "{}",
            panel.sent
        );
        assert!(panel.interrupted.is_empty());
        assert!(panel.answer.contains("ROOT_TASK_DONE"), "{}", panel.answer);
        assert!(!panel.answer.contains("CHILD_ALPHA_DONE"));
        assert!(p
            .agents
            .iter()
            .any(|a| a.state == "cancelled" && a.title.contains("CHILD_BETA")));
        assert_eq!(first.state, "end_turn", "{}", first.output);
        assert!(
            first.output.contains("CHILD_ALPHA_DONE"),
            "{:?}",
            first.output
        );
        assert!(p
            .agents
            .iter()
            .any(|a| matches!(a.observed, Some((_, Some(_))))));
        let id = p.session.clone().unwrap();
        let child = first
            .calls
            .iter()
            .find(|c| c.title.contains("alpha.txt"))
            .unwrap();
        let (key, saved) = (child.widget, child.output.clone().unwrap());
        let long = p
            .tasks
            .iter()
            .find(|c| c.title.contains("long.txt"))
            .unwrap();
        assert!(!long.output.as_ref().unwrap().contains("СЕРЕДИНА"));
        let long_key = long.widget;
        assert_eq!(read_output(&mut panel, key).unwrap(), saved);
        let full = read_output(&mut panel, long_key).unwrap();
        assert!(full.contains("СЕРЕДИНА"), "{} bytes", full.len());
        assert_eq!(panel.question, "черновик сохранён");
        let p = panel.project.as_mut().unwrap();
        let source = p
            .tasks
            .iter_mut()
            .find(|c| c.widget == long_key)
            .unwrap()
            .source
            .as_mut()
            .unwrap();
        source.1 = "0".repeat(64);
        assert!(read_output(&mut panel, long_key).is_err());
        panel.question = format!("/resume {id}");
        panel.local(None);
        while panel.project_busy() {
            assert!(start.elapsed() < Duration::from_secs(50));
            panel.poll_project(None);
            std::thread::sleep(Duration::from_millis(10));
        }
        let restored = panel
            .project
            .as_ref()
            .unwrap()
            .tasks
            .iter()
            .find(|c| c.output.as_ref().is_some_and(|s| s.contains("[…]")))
            .unwrap()
            .widget;
        assert_eq!(read_output(&mut panel, restored).unwrap(), full);
        assert_eq!(
            panel
                .project
                .as_ref()
                .unwrap()
                .tasks
                .iter()
                .find(|c| c.widget == restored)
                .unwrap()
                .title,
            "read long.txt"
        );
        panel.question = "FOLLOW_UP".into();
        assert!(panel.local(None));
        assert_eq!(read_output(&mut panel, restored).unwrap(), full);
        while panel.project_busy() {
            assert!(start.elapsed() < Duration::from_secs(60));
            panel.poll_project(None);
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(panel.answer.contains("FOLLOW_UP_DONE"), "{}", panel.answer);
        for _ in 0..2 {
            panel.question = format!("/resume {id}");
            panel.local(None);
            while panel.project_busy() {
                assert!(start.elapsed() < Duration::from_secs(70));
                panel.poll_project(None);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(panel.sent, "FOLLOW_UP");
            assert!(panel.answer.contains("FOLLOW_UP_DONE"));
            let previous: Vec<_> = panel
                .history
                .iter()
                .filter_map(|t| t.journal.as_ref())
                .flat_map(|j| j.calls.iter())
                .filter(|c| c.title == "read long.txt")
                .collect();
            assert_eq!(previous.len(), 1);
            let key = previous[0].widget;
            assert_eq!(read_output(&mut panel, key).unwrap(), full);
        }
        let costs = crate::rook::cost::snapshot(&mut panel);
        assert!(costs.contains("Подзадачи · нет оценки"), "{costs}");
        assert!(costs.contains("Запущено 2"), "{costs}");
        let p = panel.project.unwrap();
        assert!(p.tasks.is_empty());
        assert!(
            panel
                .history
                .iter()
                .filter_map(|t| t.journal.as_ref())
                .flat_map(|j| j.calls.iter())
                .any(|c| c.status == "failed" && c.output.as_ref() == Some(&preview)),
            "{:?}",
            p.tasks
        );
        assert!(p.agents.iter().all(|a| a.observed.is_none()));
        assert!(
            p.agents
                .iter()
                .any(|a| a.state == "cancelled" && a.title.contains("CHILD_BETA")),
            "{:?}",
            p.agents
                .iter()
                .map(|a| (&a.title, &a.state))
                .collect::<Vec<_>>()
        );
        assert!(p
            .agents
            .iter()
            .any(|a| a.output.contains("CHILD_ALPHA_DONE")));
        assert!(
            p.agents
                .iter()
                .any(|a| a.state == "end_turn" && a.title.contains("CHILD_ALPHA")),
            "{}",
            panel.answer
        );
    }
}
