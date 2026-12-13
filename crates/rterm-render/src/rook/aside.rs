//! Side questions use an independent ACP connection and never own the main turn.
use super::{
    acp::{self, Event, Request},
    Panel,
};
use serde_json::json;
use std::{sync::mpsc::TryRecvError, time::Instant};

pub(super) fn question(input: &str) -> Option<&str> {
    let input = input.trim();
    (input.split_whitespace().next() == Some("/btw")).then(|| input[4..].trim())
}

pub(super) struct Aside {
    session: String,
    question: String,
    started: Instant,
    worker: Option<acp::Worker>,
    result: Option<Result<String, String>>,
}

impl Aside {
    pub(super) fn new(session: String, question: String, worker: acp::Worker) -> Self {
        Self {
            worker: Some(worker),
            started: Instant::now(),
            session,
            question,
            result: None,
        }
    }

    pub fn running(&self) -> bool {
        self.worker.is_some()
    }

    pub fn poll(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            return false;
        };
        let result = match worker.events.try_recv() {
            Err(TryRecvError::Empty) => return false,
            Ok(Event::Report(report))
                if report["kind"] == "aside" && report["sessionId"] == self.session =>
            {
                let reply = &report["reply"];
                if let Some(q) = reply["question"].as_str() {
                    self.question = q.into();
                }
                match reply["status"].as_str() {
                    Some("complete") => reply["answer"]
                        .as_str()
                        .filter(|s| !s.is_empty() && s.len() <= 32768)
                        .map(String::from)
                        .ok_or_else(|| "Ответ отсутствует или слишком большой".into()),
                    Some("failed") => Err(reply["error"]
                        .as_str()
                        .unwrap_or("Не удалось получить ответ")
                        .into()),
                    _ => Err("Неизвестный ответ Rook".into()),
                }
            }
            Ok(Event::Done(Err(error))) => Err(error),
            _ => Err("Ответ на отдельный вопрос не подтверждён".into()),
        };
        self.worker = None;
        self.result = Some(result);
        true
    }

    pub fn view(&mut self, ui: &mut egui::Ui) -> bool {
        let mut close = false;
        ui.group(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Отдельный вопрос");
                if self.running() {
                    ui.spinner();
                    ui.weak(format!("{} с", self.started.elapsed().as_secs()));
                    close = ui
                        .small_button("Отменить вопрос")
                        .on_hover_text("Esc · основная задача продолжится")
                        .clicked();
                } else {
                    if let Some(Ok(text)) = &self.result {
                        if ui.small_button("Копировать").clicked() {
                            ui.ctx().copy_text(text.clone());
                        }
                    }
                    close = ui.small_button("Закрыть").clicked();
                }
            });
            ui.add(egui::Label::new(egui::RichText::new(&self.question).weak()).truncate())
                .on_hover_text(&self.question);
            if let Some(result) = &self.result {
                egui::ScrollArea::vertical()
                    .id_salt(("btw", self.started))
                    .max_height(225.)
                    .show(ui, |ui| {
                        match result {
                            Ok(text) => ui.add(egui::Label::new(text).wrap().selectable(true)),
                            Err(error) => ui.colored_label(ui.visuals().warn_fg_color, error),
                        };
                    });
            }
        });
        close
    }
}

impl Panel {
    pub(super) fn ask_aside(&mut self, text: &str, wake: Option<crate::Waker>) {
        let Some(p) = self
            .project
            .as_mut()
            .filter(|p| p.session.is_some() && !p.loading)
        else {
            self.chat_notice = Some("Для /btw откройте сессию проекта или начните диалог.".into());
            return;
        };
        if text.is_empty() || text.len() > 8192 {
            self.chat_notice = Some("Введите /btw и вопрос длиной до 8192 байт.".into());
            return;
        }
        if p.aside.as_ref().is_some_and(Aside::running) {
            self.chat_notice =
                Some("Дождитесь ответа или отмените предыдущий отдельный вопрос.".into());
            return;
        }
        let session = p.session.clone().unwrap();
        let request =
            Request::Report(json!({"action":"aside","sessionId":session,"question":text}));
        let worker = acp::start(
            p.cwd.clone(),
            p.remote.clone(),
            Some(session.clone()),
            request,
            wake,
        );
        p.aside = Some(Aside::new(session, text.into(), worker));
        self.question.clear();
        self.suggestions = Default::default();
        self.focus_editor = true;
        self.chat_notice = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rook::{
        call,
        project::{Project, Remote},
    };
    use std::{path::PathBuf, sync::mpsc, time::Duration};

    #[test]
    fn separate_input_and_stop_leave_the_root_worker_alone() {
        let mut p = Panel {
            question: "/btw почему?".into(),
            ..Default::default()
        };
        assert!(p.local(None));
        assert_eq!(p.question, "/btw почему?");
        assert!(question("/btwhatever").is_none());
        let (_tx, events) = mpsc::channel();
        let (answers, rx) = mpsc::channel();
        let (_side_tx, events2) = mpsc::channel();
        let (answers2, rx2) = mpsc::channel();
        p.project = Some(Project {
            session: Some("root".into()),
            worker: Some(acp::Worker { events, answers }),
            accepting: true,
            aside: Some(Aside {
                worker: Some(acp::Worker {
                    events: events2,
                    answers: answers2,
                }),
                session: "root".into(),
                started: Instant::now(),
                question: "pending".into(),
                result: None,
            }),
            ..Default::default()
        });
        assert!(p.local(None));
        assert_eq!(p.question, "/btw почему?");
        let project = p.project.as_mut().unwrap();
        assert!(project.queue.is_empty());
        project.aside = None;
        assert_eq!(rx2.try_recv(), Err(TryRecvError::Disconnected));
        assert_eq!(rx.try_recv(), Err(TryRecvError::Empty));
    }

    #[test]
    #[ignore = "tests/rook_aside.py"]
    fn side_question_parallel_round_trip() {
        let root = PathBuf::from(std::env::var("RTERM_TEST_PROJECT").unwrap());
        let (_tx, cancel) = mpsc::channel();
        let profiles: Vec<Remote> =
            serde_json::from_str(&call(&["acp", "--ssh-profiles"], vec![], &cancel).unwrap())
                .unwrap();
        fn wait(panel: &mut Panel, ready: impl Fn(&Panel) -> bool) {
            let start = Instant::now();
            while !ready(panel) {
                panel.poll_project(None);
                assert!(
                    start.elapsed() < Duration::from_secs(30),
                    "{}",
                    panel.answer
                );
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        for kind in ["local", "remote"] {
            let mut p = Panel::default();
            if kind == "remote" {
                p.select_remote("lab", profiles.clone());
            } else {
                p.project = Some(Project {
                    cwd: root.to_string_lossy().into_owned(),
                    ..Default::default()
                });
            }
            p.question = "/model second".into();
            assert!(p.local(None));
            wait(&mut p, |p| !p.project_busy());
            assert_eq!(
                p.project.as_ref().unwrap().model.as_ref().unwrap().0,
                "second"
            );
            p.question = format!("/btw BEFORE_{kind}");
            assert!(p.local(None));
            wait(&mut p, |p| {
                !p.project
                    .as_ref()
                    .unwrap()
                    .aside
                    .as_ref()
                    .unwrap()
                    .running()
            });
            assert_eq!(
                p.project
                    .as_ref()
                    .unwrap()
                    .aside
                    .as_ref()
                    .unwrap()
                    .result
                    .as_ref()
                    .unwrap()
                    .as_deref(),
                Ok("EARLY_REPLY")
            );
            p.question = format!("FOREGROUND_{kind}");
            assert!(p.local(None));
            wait(&mut p, |p| {
                root.join(format!("{kind}-started")).exists()
                    && p.project.as_ref().unwrap().session.is_some()
            });
            p.question = "/btw SIDE_ONLY".into();
            assert!(p.local(None));
            p.question = "DRAFT_ONLY".into();
            wait(&mut p, |p| {
                !p.project
                    .as_ref()
                    .unwrap()
                    .aside
                    .as_ref()
                    .unwrap()
                    .running()
            });
            let project = p.project.as_ref().unwrap();
            assert_eq!(
                project
                    .aside
                    .as_ref()
                    .unwrap()
                    .result
                    .as_ref()
                    .unwrap()
                    .as_deref(),
                Ok("SIDE_REPLY")
            );
            assert!(project.queue.is_empty() && p.project_busy());
            assert_eq!(p.sent, format!("FOREGROUND_{kind}"));
            let costs = crate::rook::cost::snapshot(&mut p);
            assert_eq!(p.question, "DRAFT_ONLY");
            assert!(costs.contains("Отдельные вопросы · $0.000288"), "{costs}");
            assert!(p.project_busy());
            assert!(p.project.as_ref().unwrap().queue.is_empty());
            std::fs::write(root.join(format!("{kind}-release")), "").unwrap();
            wait(&mut p, |p| !p.project_busy());
            assert!(p.answer.contains("MAIN_REPLY"), "{}", p.answer);
            assert_eq!(p.question, "DRAFT_ONLY");
            p.question = "FOLLOW_UP".into();
            assert!(p.local(None));
            wait(&mut p, |p| !p.project_busy());
            assert!(p.answer.contains("CLEAN_CONTEXT"), "{}", p.answer);
            let costs = crate::rook::cost::snapshot(&mut p);
            assert!(costs.contains("Диалог · $0.000288"), "{costs}");
            assert!(costs.contains("Отдельные вопросы · $0.000288"), "{costs}");
            assert!(costs.starts_with("$0.000576"), "{costs}");
        }
    }
}
