//! A correction belongs to one active prompt. Never resubmit it as a new task.
use super::{project::Project, Panel};
use serde_json::json;

#[derive(Default)]
pub(super) struct Steering {
    token: Option<String>,
    received: u64,
    pub pending: Option<String>,
    pub queued: bool,
}
impl Steering {
    pub fn status(&mut self, token: String, queued: u64, received: u64) -> Option<String> {
        if self.token.is_none() && queued == 0 && received == 0 {
            self.token = Some(token);
            return None;
        }
        if self.token.as_ref() != Some(&token)
            || self.pending.is_none()
            || queued != self.received + 1
        {
            return None;
        }
        if received == self.received {
            self.queued = true;
            return None;
        }
        if received != queued {
            return None;
        }
        self.received = received;
        self.queued = false;
        self.pending.take()
    }
}
impl Project {
    pub fn can_steer(&self, text: &str) -> bool {
        let text = text.trim();
        self.accepting
            && self.worker.is_some()
            && self.session.is_some()
            && self.steering.token.is_some()
            && self.steering.pending.is_none()
            && self.steering.received < 32
            && !self.attachments.visible()
            && !text.is_empty()
            && text.len() <= 4096
            && !text.starts_with(['/', '@'])
    }
}
impl Panel {
    pub(crate) fn steer_project(&mut self) {
        let Some(p) = self
            .project
            .as_mut()
            .filter(|p| p.can_steer(&self.question))
        else {
            return;
        };
        let s = &mut p.steering;
        let msg = json!({"jsonrpc":"2.0","method":"_rook/steer","params":{
            "sessionId":p.session,"turn":s.token,"sequence":s.received+1,"text":self.question.trim()
        }});
        if p.worker.as_ref().unwrap().answers.send(msg).is_err() {
            self.chat_notice = Some("Задача завершилась. Уточнение осталось в поле ввода.".into());
            return;
        }
        s.pending = Some(std::mem::take(&mut self.question));
        self.focus_editor = true;
        self.suggestions = Default::default();
    }
    pub(super) fn finish_steering(&mut self) {
        if let Some(project) = &mut self.project {
            if let Some(text) = std::mem::take(&mut project.steering).pending {
                self.interrupted.push_back(text);
                self.chat_notice = Some(
                    "Получение уточнения не подтверждено. Оно сохранено в незавершённых запросах."
                        .into(),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rook::acp::{Event, Worker};
    use std::sync::mpsc;

    fn running() -> (
        Panel,
        mpsc::Sender<Event>,
        mpsc::Receiver<serde_json::Value>,
    ) {
        let (tx, events) = mpsc::channel();
        let (answers, rx) = mpsc::channel();
        let mut panel = Panel {
            project: Some(Project {
                session: Some("root".into()),
                accepting: true,
                worker: Some(Worker { events, answers }),
                ..Default::default()
            }),
            sent: "начало".into(),
            question: "уточнение".into(),
            ..Default::default()
        };
        assert!(!panel.project.as_ref().unwrap().can_steer("текст"));
        tx.send(Event::Steering("turn".into(), 0, 0)).unwrap();
        panel.poll_project(None);
        (panel, tx, rx)
    }

    #[test]
    fn late_or_lost_receipt_never_causes_an_automatic_followup() {
        for cancelled in [false, true] {
            let (mut panel, tx, rx) = running();
            panel.steer_project();
            let msg = rx.try_recv().unwrap();
            assert_eq!(msg["params"]["turn"], "turn");
            assert_eq!(msg["params"]["sequence"], 1);
            assert_eq!(msg["params"]["sessionId"], "root");
            assert_eq!(msg["params"]["text"], "уточнение");
            panel.question = "черновик".into();
            panel.steer_project();
            assert!(rx.try_recv().is_err());
            tx.send(Event::Steering("turn".into(), 1, 0)).unwrap();
            tx.send(Event::Steering("old".into(), 1, 1)).unwrap();
            panel.poll_project(None);
            assert!(panel.project.as_ref().unwrap().steering.queued);
            if cancelled {
                panel.cancel_request()
            } else {
                tx.send(Event::Done(Ok(()))).unwrap();
                panel.poll_project(None);
            }
            assert_eq!(panel.question, "черновик");
            assert_eq!(panel.interrupted, ["уточнение"]);
            assert!(!panel.project_busy());
            assert!(panel.project.as_ref().unwrap().queue.is_empty());
        }
    }

    #[test]
    fn receipts_do_not_consume_new_drafts_or_attachments() {
        let (mut panel, tx, rx) = running();
        let p = panel.project.as_mut().unwrap();
        assert!(!p.can_steer("/review"));
        assert!(!p.can_steer("@file notes"));
        assert!(!p.can_steer(&"я".repeat(2049)));
        p.attachments.attach_review("a".into(), "data".into());
        assert!(!p.can_steer("текст"));
        p.attachments.files.clear();
        panel.steer_project();
        assert!(rx.try_recv().is_ok());
        panel.question = "следующее".into();
        for _ in 0..2 {
            tx.send(Event::Steering("turn".into(), 1, 1)).unwrap();
        }
        panel.poll_project(None);
        assert_eq!(panel.sent.matches("уточнение").count(), 1);
        assert_eq!(panel.question, "следующее");
        panel.steer_project();
        assert_eq!(rx.try_recv().unwrap()["params"]["sequence"], 2);
    }
}
