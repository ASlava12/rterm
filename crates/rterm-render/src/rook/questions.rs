//! Per-turn ACP questions have no authority over the permission queue.
use super::{acp, chats, gui, project::Project};
use egui::{Color32, Id, RichText, Ui};
use serde::Deserialize;
use serde_json::{json, Value};

#[derive(Debug)]
pub(super) struct Form {
    pub id: u64,
    pub owner: String,
    widget: Id,
    deadline: Option<std::time::Instant>,
    rows: Vec<Row>,
    index: usize,
}

#[derive(Debug, serde::Deserialize)]
struct Row {
    question: String,
    choices: Vec<String>,
    multi: bool,
    #[serde(skip)]
    selected: Vec<usize>,
    #[serde(skip)]
    text: String,
    #[serde(skip)]
    skipped: bool,
}

impl Row {
    fn answer(&self) -> Option<Value> {
        if self.skipped {
            return Some(Value::Null);
        }
        let text = self.text.trim();
        if !text.is_empty() {
            return (text.len() <= 4096 && !text.contains('\0')).then(|| json!(text));
        }
        (!self.selected.is_empty()).then(|| json!(self.selected))
    }
    fn toggle(&mut self, n: usize) {
        self.skipped = false;
        self.text.clear();
        if self.selected.contains(&n) {
            self.selected.retain(|i| *i != n);
        } else {
            if !self.multi {
                self.selected.clear();
            }
            self.selected.push(n);
            self.selected.sort_unstable();
        }
    }
}

impl Form {
    pub fn parse(request: &Value) -> Option<Self> {
        let params = &request["params"];
        let raw = params["questions"].as_array()?;
        if !(1..=4).contains(&raw.len()) {
            return None;
        }
        let rows: Vec<Row> = raw
            .iter()
            .map(|r| Row::deserialize(r).ok())
            .collect::<Option<_>>()?;
        if rows.iter().any(|r| {
            r.question.trim().is_empty()
                || r.question.len() > 4096
                || r.choices.len() > 4
                || r.choices
                    .iter()
                    .any(|s| s.trim().is_empty() || s.len() > 512)
        }) {
            return None;
        }
        Some(Self {
            id: request["id"].as_u64()?,
            owner: params["sessionId"].as_str()?.into(),
            deadline: params["timeoutSeconds"].as_u64().and_then(|secs| {
                std::time::Instant::now().checked_add(std::time::Duration::from_secs(secs))
            }),
            widget: Id::new(("rook-form", chats::next_id())),
            rows,
            index: 0,
        })
    }
    pub fn current(&self) -> &str {
        &self.rows[self.index].question
    }
    fn editor(&self) -> Id {
        self.widget.with(self.index)
    }
    fn reply(&self, worker: &acp::Worker, answers: Vec<Value>) -> bool {
        worker
            .answers
            .send(json!({"jsonrpc":"2.0","id":self.id,"result":{"answers":answers}}))
            .is_ok()
    }
    pub fn skip(&self, worker: &acp::Worker) {
        self.reply(worker, vec![Value::Null; self.rows.len()]);
    }
    fn view(&mut self, ui: &mut Ui, active: bool, accent: Color32) -> bool {
        let count = self.rows.len();
        let editor = self.editor();
        let focused = active && gui::owns_keys(ui, editor);
        let enter = focused && gui::plain_enter(ui);
        let row = &mut self.rows[self.index];
        ui.label(RichText::new(&row.question).strong());
        if row.multi && !row.choices.is_empty() {
            ui.weak("Можно выбрать несколько вариантов");
        }
        for n in 0..row.choices.len() {
            let selected = row.selected.contains(&n);
            let mark = if selected { "✓ " } else { "" };
            if ui
                .add(
                    egui::Button::new(format!("{mark}{}", row.choices[n]))
                        .selected(selected)
                        .wrap()
                        .min_size(egui::vec2(ui.available_width(), 26.)),
                )
                .clicked()
            {
                row.toggle(n);
            }
        }
        let edit = ui.add(
            egui::TextEdit::multiline(&mut row.text)
                .id(editor)
                .desired_rows(1)
                .desired_width(f32::INFINITY)
                .char_limit(4096)
                .hint_text(if row.choices.is_empty() {
                    "Ваш ответ"
                } else {
                    "Или свой ответ"
                })
                .return_key(egui::KeyboardShortcut::new(
                    egui::Modifiers::SHIFT,
                    egui::Key::Enter,
                )),
        );
        if edit.changed() {
            row.selected.clear();
            row.skipped = false;
        }
        if row.text.len() > 4096 {
            ui.colored_label(Color32::LIGHT_RED, "До 4096 байт");
        }
        ui.weak("Ответ попадёт в историю. Не вводите пароли и ключи.");
        let mut next = enter && row.answer().is_some();
        let mut back = false;
        ui.horizontal_wrapped(|ui| {
            if self.index > 0 {
                back = ui.button("Назад").clicked();
            }
            if ui
                .button(if row.skipped {
                    "✓ Пропустить"
                } else {
                    "Пропустить"
                })
                .on_hover_text("Rook продолжит без ответа в рамках текущих прав")
                .clicked()
            {
                row.skipped = !row.skipped;
                row.text.clear();
                row.selected.clear();
                next = row.skipped && self.index + 1 < count;
            }
            next |= ui
                .add_enabled(
                    row.answer().is_some(),
                    egui::Button::new(
                        RichText::new(if self.index + 1 < count {
                            "Далее"
                        } else {
                            "Отправить"
                        })
                        .color(accent),
                    ),
                )
                .clicked();
        });
        if back || next {
            ui.memory_mut(|m| m.surrender_focus(editor));
            ui.ctx().request_repaint();
            if back {
                self.index -= 1;
            } else if self.index + 1 < count {
                self.index += 1;
            } else {
                return true;
            }
        }
        false
    }
}

impl Project {
    pub fn form_focus(&self, ui: &Ui) -> bool {
        self.forms
            .front()
            .is_some_and(|f| gui::owns_keys(ui, f.editor()))
    }
    fn submit_form(&mut self) -> bool {
        let Some(form) = self.forms.front() else {
            return false;
        };
        let Some(answers) = form
            .rows
            .iter()
            .map(Row::answer)
            .collect::<Option<Vec<_>>>()
        else {
            return false;
        };
        if !self.worker.as_ref().is_some_and(|w| form.reply(w, answers)) {
            self.notice = "Не удалось передать ответ".into();
        }
        self.forms.pop_front();
        true
    }
    pub fn form_view(&mut self, ui: &mut Ui, active: bool, accent: Color32) -> bool {
        let Some(form) = self.forms.front_mut() else {
            return false;
        };
        let agent = self
            .agents
            .iter()
            .position(|a| a.id == form.owner)
            .map(|i| format!("Агент #{}", i + 1))
            .unwrap_or_else(|| "Rook".into());
        ui.separator();
        ui.colored_label(
            accent,
            format!("{agent} · вопрос {} из {}", form.index + 1, form.rows.len()),
        );
        if let Some(deadline) = form.deadline {
            let left = deadline.saturating_duration_since(std::time::Instant::now());
            if left.is_zero() {
                ui.weak("Время ответа истекло");
                return false;
            }
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_secs(1));
            let seconds = left.as_secs() + u64::from(left.subsec_nanos() != 0);
            ui.weak(format!(
                "До продолжения без ответа · {}:{:02}",
                seconds / 60,
                seconds % 60
            ));
        }
        if !ui
            .push_id(form.widget, |ui| form.view(ui, active, accent))
            .inner
        {
            return false;
        }
        self.submit_form()
    }
}

// Show the saved user interaction separately from the tool's internal skip instructions.
pub fn summary(text: &str) -> Option<String> {
    #[derive(Deserialize)]
    struct Saved {
        question: String,
        chosen: Vec<String>,
    }
    #[derive(Deserialize)]
    struct Batch {
        answers: Vec<Saved>,
    }
    let batch: Batch = serde_json::from_str(text).ok()?;
    if !(1..=4).contains(&batch.answers.len()) {
        return None;
    }
    Some(
        batch
            .answers
            .into_iter()
            .map(|row| {
                let answer = if row.chosen.is_empty() {
                    "Без ответа".into()
                } else {
                    row.chosen.join(", ")
                };
                format!("{}\n→ {answer}", row.question)
            })
            .collect::<Vec<_>>()
            .join("\n\n"),
    )
}

#[cfg(test)]
mod tests {
    use super::super::{project::Remote, Panel, Policy};
    use super::*;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    fn request(id: u64) -> Form {
        Form::parse(&json!({"id":id,"params":{"sessionId":"root","questions":[{"question":"Какой вариант?","choices":["one","two"],"multi":false}]}})).unwrap()
    }

    #[test]
    fn scoped_cleanup_keeps_permission_and_next_form() {
        let (events, rx) = mpsc::channel();
        let (tx, answers) = mpsc::channel();
        let mut p = Panel {
            project: Some(Project {
                worker: Some(acp::Worker {
                    events: rx,
                    answers: tx,
                }),
                session: Some("root".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        events.send(acp::Event::Ask(request(1))).unwrap();
        events.send(acp::Event::Ask(request(2))).unwrap();
        events
            .send(acp::Event::Permission(json!({"id":3})))
            .unwrap();
        events
            .send(acp::Event::ClosedForm(2, "other".into()))
            .unwrap();
        events
            .send(acp::Event::ClosedForm(1, "root".into()))
            .unwrap();
        p.poll_project(None);
        let state = p.project.as_mut().unwrap();
        assert_eq!(state.forms.len(), 1);
        assert!(!state.submit_form());
        state.forms[0].rows[0].toggle(0);
        state.forms[0].rows[0].toggle(1);
        assert!(state.submit_form());
        let reply = answers.try_recv().unwrap();
        assert_eq!(reply["id"], 2);
        assert_eq!(reply["result"], json!({"answers":[[1]]}));
        assert_eq!(state.permissions[0]["id"], 3);
        assert!(answers.try_recv().is_err());
    }

    #[test]
    fn focused_answer_does_not_queue_or_cancel_the_turn() {
        let (_events, rx) = mpsc::channel();
        let (tx, answers) = mpsc::channel();
        let form = request(7);
        let field = form.editor();
        let mut p = Panel {
            question: "следующий запрос".into(),
            project: Some(Project {
                worker: Some(acp::Worker {
                    events: rx,
                    answers: tx,
                }),
                forms: [form].into(),
                accepting: true,
                session: Some("root".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(350., 560.));
        let frame = |p: &mut Panel, events| {
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    screen_rect: Some(rect),
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(p.widgets(ctx, rect, "pane", true, false), None);
                },
            );
        };
        let key = |key| egui::Event::Key {
            key,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(&mut p, vec![]);
        ctx.memory_mut(|m| m.request_focus(field));
        frame(&mut p, vec![egui::Event::Text("свой ответ".into())]);
        frame(&mut p, vec![key(egui::Key::Escape)]);
        assert!(answers.try_recv().is_err());
        assert!(p.pending_decision());
        ctx.memory_mut(|m| m.request_focus(field));
        frame(&mut p, vec![key(egui::Key::Enter)]);
        assert_eq!(
            answers.try_recv().unwrap()["result"],
            json!({"answers":["свой ответ"]})
        );
        assert_eq!(p.question, "следующий запрос");
        assert!(p.project_busy() && !p.pending_decision());
    }

    #[test]
    #[ignore = "tests/rook_questions.py"]
    fn question_form_round_trip() {
        let root = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let (_tx, cancel) = mpsc::channel();
        let profiles: Vec<Remote> = serde_json::from_str(
            &super::super::call(&["acp", "--ssh-profiles"], vec![], &cancel).unwrap(),
        )
        .unwrap();
        for remote in [false, true] {
            let mut p = Panel::default();
            if remote {
                p.select_remote("lab", profiles.clone());
            } else {
                p.project = Some(Project {
                    cwd: root.clone(),
                    ..Default::default()
                });
            }
            p.set_policy(if remote { Policy::Free } else { Policy::Assist });
            p.question = "ask me first".into();
            assert!(p.local(None));
            p.question = "DRAFT_ONLY".into();
            let start = Instant::now();
            let mut answered = false;
            while p.project_busy() {
                assert!(start.elapsed() < Duration::from_secs(30), "{}", p.answer);
                p.poll_project(None);
                let state = p.project.as_mut().unwrap();
                assert!(state.permissions.is_empty());
                if let Some(form) = state.forms.front_mut() {
                    assert!(!answered);
                    assert_eq!(form.rows.len(), 4);
                    form.rows[0].toggle(1);
                    form.rows[1].toggle(2);
                    form.rows[1].toggle(0);
                    form.rows[2].text = "План Б".into();
                    form.rows[3].skipped = true;
                    assert!(state.submit_form());
                    answered = true;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(answered && p.answer.contains("confirmed"), "{}", p.answer);
            let call = p
                .project
                .as_ref()
                .unwrap()
                .tasks
                .iter()
                .find(|c| c.output.is_some())
                .unwrap();
            let text = summary(call.output.as_deref().unwrap()).unwrap();
            assert!(
                text.contains("→ pdf, html")
                    && text.contains("→ План Б")
                    && text.contains("→ Без ответа"),
                "{text}"
            );
            assert_eq!(p.question, "DRAFT_ONLY");
            assert!(!p.pending_decision());
        }
    }
}
