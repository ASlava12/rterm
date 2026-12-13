//! Project follow-ups. Only a successful turn or explicit resume may advance them.
use super::{
    attachments::Attachment,
    chats, checklist,
    gui::Action,
    project::{is_review, Project},
    request_policy, team, Panel, Policy,
};
use egui::{Button, Label, TextEdit, Ui};

pub(super) struct FollowUp {
    pub text: String,
    pub files: Vec<Attachment>,
    policy: Policy,
    edit: Option<String>,
    key: u64,
}

fn valid(text: &str, has_files: bool) -> bool {
    let text = text.trim();
    !text.is_empty()
        && (!text.starts_with(['/', '@'])
            || (is_review(text) && has_files)
            || team::goal(text).is_some()
            || checklist::goal(text).is_some())
}

fn restrict(a: Policy, b: Policy) -> Policy {
    Policy::ALL
        .into_iter()
        .find(|p| *p == a || *p == b)
        .unwrap_or(Policy::ReadOnly)
}

impl FollowUp {
    pub fn new(text: String, files: Vec<Attachment>, mode: Policy) -> Self {
        let policy = if is_review(&text) {
            Policy::ReadOnly
        } else {
            request_policy(
                mode,
                checklist::goal(&text)
                    .or_else(|| team::goal(&text))
                    .unwrap_or(&text),
            )
        };
        Self {
            text,
            files,
            policy,
            edit: None,
            key: chats::next_id(),
        }
    }
    fn editor(&self) -> egui::Id {
        egui::Id::new(("rook-queue", self.key))
    }
    fn policy(&self, mode: Policy) -> Policy {
        if is_review(&self.text) {
            Policy::ReadOnly
        } else {
            request_policy(
                restrict(self.policy, mode),
                checklist::goal(&self.text)
                    .or_else(|| team::goal(&self.text))
                    .unwrap_or(&self.text),
            )
        }
    }
    fn apply(&mut self) -> bool {
        if !self
            .edit
            .as_deref()
            .is_some_and(|s| valid(s, !self.files.is_empty()))
        {
            return false;
        }
        self.text = self.edit.take().unwrap();
        self.policy = self.policy(self.policy);
        true
    }
}

impl Project {
    pub fn queue_focus(&self, ui: &Ui) -> bool {
        self.queue
            .iter()
            .any(|q| q.edit.is_some() && super::gui::owns_keys(ui, q.editor()))
    }
    pub fn can_queue(&self, draft: &str) -> bool {
        ((self.accepting && self.worker.is_some()) || (self.queue_paused && !self.queue.is_empty()))
            && self.attachments.ready()
            && self.queue.len() < 8
            && valid(draft, !self.attachments.files.is_empty())
    }
    pub fn queued_drafts(&self) -> impl Iterator<Item = String> + '_ {
        self.queue.iter().map(|q| {
            let text = q
                .edit
                .as_ref()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or(&q.text);
            if q.files.is_empty() {
                text.clone()
            } else {
                format!("[Прикрепите файлы заново] {text}")
            }
        })
    }
    pub fn clear_queue(&mut self) {
        self.queue.clear();
        self.queue_paused = false;
    }
    fn editing(&self) -> bool {
        self.queue.iter().any(|q| q.edit.is_some())
    }
    fn edit_queued(&mut self, i: usize) -> Option<egui::Id> {
        if self.editing() {
            return None;
        }
        let q = self.queue.get_mut(i)?;
        self.queue_paused = true;
        q.edit = Some(q.text.clone());
        Some(q.editor())
    }
}
impl Panel {
    pub(crate) fn resume_queue(&mut self, wake: Option<crate::Waker>) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        if !p.queue_paused || p.editing() {
            return;
        }
        p.queue_paused = false;
        self.advance_queue(wake);
    }
    pub(super) fn advance_queue(&mut self, wake: Option<crate::Waker>) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        if p.worker.is_some() || p.queue_paused || p.editing() {
            return;
        }
        if let Some(q) = p.queue.pop_front() {
            let policy = q.policy(self.policy);
            let draft = std::mem::replace(&mut self.question, q.text.clone());
            self.launch(self.user_prompt(q.text, policy, q.files), wake);
            self.question = draft;
        }
    }
}

enum Change {
    Move(usize, usize),
    Remove(usize),
    Edit(usize),
}
pub(super) fn view(ui: &mut Ui, p: &mut Project, policy: Policy, action: &mut Option<Action>) {
    let n = p.queue.len();
    if n == 0 {
        return;
    }
    let editing = p.editing();
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        if p.queue_paused {
            ui.strong(format!("Пауза · {n}"));
            if ui
                .add_enabled(!editing, Button::new("Продолжить").small())
                .clicked()
            {
                *action = Some(Action::ResumeQueue)
            }
        } else {
            ui.strong(format!("Очередь · {n}"));
            if ui
                .small_button("Пауза")
                .on_hover_text("Текущая задача продолжит работу")
                .clicked()
            {
                p.queue_paused = true
            }
        }
    });
    let mut change = None;
    for (i, q) in p.queue.iter_mut().enumerate() {
        let id = q.editor();
        ui.push_id(id, |ui| {
            if let Some(draft) = &mut q.edit {
                let focused = super::gui::owns_keys(ui, id);
                let cancel = focused
                    && ui.input_mut(|input| {
                        input.consume_key(egui::Modifiers::NONE, egui::Key::Escape)
                    });
                let save = focused && super::gui::plain_enter(ui);
                ui.add(
                    TextEdit::multiline(draft)
                        .id(id)
                        .char_limit(4096)
                        .desired_rows(2)
                        .desired_width(f32::INFINITY)
                        .return_key(egui::KeyboardShortcut::new(
                            egui::Modifiers::SHIFT,
                            egui::Key::Enter,
                        )),
                );
                let ok = valid(draft, !q.files.is_empty());
                if !ok {
                    ui.weak("Введите текст или /review с вложением.");
                }
                ui.horizontal_wrapped(|ui| {
                    if ui
                        .add_enabled(ok, Button::new("Сохранить").small())
                        .clicked()
                        || (save && ok)
                    {
                        q.apply();
                    }
                    if ui.small_button("Отмена").clicked() || cancel {
                        q.edit = None;
                    }
                    if !q.files.is_empty() {
                        ui.weak(format!("Вложений · {}", q.files.len()));
                    }
                });
                return;
            }
            ui.horizontal(|ui| {
                ui.weak(format!("{}.", i + 1));
                if ui
                    .add_enabled(!editing, Button::new("Править").small())
                    .clicked()
                {
                    change = Some(Change::Edit(i))
                }
                if n > 1 {
                    if ui
                        .add_enabled(!editing && i > 0, Button::new("↑").small())
                        .on_hover_text("Выше")
                        .clicked()
                    {
                        change = Some(Change::Move(i, i - 1))
                    }
                    if ui
                        .add_enabled(!editing && i + 1 < n, Button::new("↓").small())
                        .on_hover_text("Ниже")
                        .clicked()
                    {
                        change = Some(Change::Move(i, i + 1))
                    }
                }
                if ui
                    .add_enabled(!editing, Button::new("×").small())
                    .on_hover_text("Убрать из очереди")
                    .clicked()
                {
                    change = Some(Change::Remove(i))
                }
                let title = if q.files.is_empty() {
                    q.text.clone()
                } else {
                    format!("+{} · {}", q.files.len(), q.text)
                };
                ui.add(Label::new(title).truncate()).on_hover_ui(|ui| {
                    ui.strong(q.policy(policy).title());
                    ui.label(&q.text);
                    for file in &q.files {
                        ui.weak(&file.name);
                    }
                });
            });
        });
    }
    match change {
        Some(Change::Move(i, j)) => p.queue.swap(i, j),
        Some(Change::Remove(i)) => {
            p.queue.remove(i);
            if p.queue.is_empty() {
                p.queue_paused = false;
            }
        }
        Some(Change::Edit(i)) => {
            if let Some(id) = p.edit_queued(i) {
                ui.memory_mut(|m| m.request_focus(id));
            }
        }
        None => {}
    }
    ui.separator();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rook::acp::{Event, Worker};
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn checklist_queue_preserves_explanation_policy() {
        assert!(!valid("/team ", false));
        assert!(valid("/team как собрать проект?", false));
        let team = FollowUp::new("/team как собрать проект?".into(), vec![], Policy::Free);
        assert_eq!(team.policy(Policy::Free), Policy::ReadOnly);
        assert!(!valid("/todo ", false));
        assert!(!valid("/todos hello", false));
        let text = "/todo как запустить сборку?";
        assert!(valid(text, false));
        let task = FollowUp::new(text.into(), vec![], Policy::Free);
        assert_eq!(task.policy(Policy::Free), Policy::ReadOnly);
    }

    fn active() -> (Panel, mpsc::Sender<Event>) {
        let (tx, events) = mpsc::channel();
        let panel = Panel {
            sent: "текущая".into(),
            project: Some(Project {
                worker: Some(Worker {
                    events,
                    answers: mpsc::channel().0,
                }),
                accepting: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        (panel, tx)
    }

    #[test]
    fn completion_during_edit_is_held_without_losing_the_draft() {
        let (mut panel, tx) = active();
        panel.question = "первый".into();
        assert!(panel.local(None));
        panel.question = "ещё один".into();
        assert!(panel.local(None));
        let p = panel.project.as_mut().unwrap();
        p.edit_queued(0).unwrap();
        p.queue[0].edit = Some("изменено".into());
        panel.question = "мой черновик".into();
        tx.send(Event::Done(Ok(()))).unwrap();
        panel.poll_project(None);
        assert!(!panel.busy());
        panel.resume_queue(None);
        assert!(!panel.busy());
        assert_eq!(panel.question, "мой черновик");
        let p = panel.project.as_mut().unwrap();
        assert_eq!(p.queue.len(), 2);
        assert!(p.queue_paused);
        assert_eq!(p.queued_drafts().next().unwrap(), "изменено");
        assert!(p.queue[0].apply());
        assert_eq!(p.queue[0].text, "изменено");
        panel.question = "/new".into();
        assert!(panel.local(None));
        assert_eq!(panel.project.as_ref().unwrap().queue.len(), 2);
        assert_eq!(panel.question, "/new");
    }

    #[test]
    fn cannot_turn_queued_text_into_a_command_or_broaden_its_permissions() {
        let mut q = FollowUp::new("как узнать размер".into(), vec![], Policy::Free);
        for bad in ["", " /undo 1", "@screen", "/review", "/terminal"] {
            q.edit = Some(bad.into());
            assert!(!q.apply());
        }
        q.edit = Some("проверь размер".into());
        assert!(q.apply());
        assert_eq!(q.policy(Policy::Free), Policy::ReadOnly);
        let q = FollowUp::new("сделай".into(), vec![], Policy::Assist);
        assert_eq!(q.policy(Policy::Free), Policy::Assist);
        assert_eq!(q.policy(Policy::ReadOnly), Policy::ReadOnly);
    }

    #[test]
    fn editor_handles_shift_enter_and_escape_without_cancelling_work() {
        use egui::{Context, Event as Input, Key, Modifiers, PointerButton, RawInput, Rect, Shape};
        let (mut panel, _tx) = active();
        panel.question = "первый".into();
        panel.local(None);
        panel.question = "основной черновик".into();
        let ctx = Context::default();
        let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(350., 560.));
        let frame = |p: &mut Panel, events| {
            ctx.run(
                RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert_eq!(p.widgets(ctx, rect, "1", true, false), None);
                },
            )
        };
        frame(&mut panel, vec![]);
        let out = frame(&mut panel, vec![]);
        let pos = out
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                Shape::Text(t) if t.galley.text() == "Править" => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .unwrap();
        for pressed in [true, false] {
            frame(
                &mut panel,
                vec![
                    Input::PointerMoved(pos),
                    Input::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        frame(&mut panel, vec![]);
        let key = |key, modifiers| Input::Key {
            key,
            modifiers,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
        };
        frame(
            &mut panel,
            vec![
                key(Key::Enter, Modifiers::SHIFT),
                Input::Text("тест".into()),
            ],
        );
        let p = panel.project.as_ref().unwrap();
        assert!(p.queue[0].edit.as_ref().unwrap().contains('\n'));
        assert!(p.queue[0].edit.as_ref().unwrap().contains("тест"));
        frame(&mut panel, vec![key(Key::Escape, Modifiers::NONE)]);
        assert!(panel.project_busy());
        let p = panel.project.as_ref().unwrap();
        assert!(!p.editing() && p.queue_paused);
        assert_eq!(p.queue[0].text, "первый");
        assert_eq!(panel.question, "основной черновик");
    }

    #[test]
    #[ignore = "run with tests/rook_queue.py"]
    fn edited_queue_round_trip() {
        let mut panel = Panel {
            question: "QUEUE_FIRST".into(),
            project: Some(Project {
                cwd: std::env::var("RTERM_TEST_PROJECT").unwrap(),
                ..Default::default()
            }),
            ..Default::default()
        };
        assert!(panel.local(None));
        panel.question = "QUEUE_LAST".into();
        assert!(panel.local(None));
        panel.question = "QUEUE_ORIGINAL".into();
        panel
            .project
            .as_mut()
            .unwrap()
            .attachments
            .attach_review("snapshot".into(), "SNAPSHOT_97".into());
        assert!(panel.local(None));
        panel.question = "DRAFT_ONLY".into();
        let p = panel.project.as_mut().unwrap();
        p.queue.swap(0, 1);
        p.edit_queued(0).unwrap();
        p.queue[0].edit = Some("QUEUE_EDITED".into());
        let wait = |panel: &mut Panel| {
            let start = Instant::now();
            while panel.project_busy() {
                assert!(start.elapsed() < Duration::from_secs(30));
                panel.poll_project(None);
                std::thread::sleep(Duration::from_millis(10));
            }
        };
        wait(&mut panel);
        assert!(panel.answer.contains("reply-1"), "{}", panel.answer);
        let p = panel.project.as_mut().unwrap();
        assert!(p.queue_paused && p.queue[0].apply());
        assert_eq!(p.queue[0].files.len(), 1);
        panel.resume_queue(None);
        wait(&mut panel);
        assert!(panel.answer.contains("reply-3"), "{}", panel.answer);
        assert_eq!(panel.question, "DRAFT_ONLY");
        assert!(panel.project.as_ref().unwrap().queue.is_empty());
    }
}
