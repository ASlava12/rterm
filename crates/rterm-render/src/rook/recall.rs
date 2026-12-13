//! A frozen list keeps keyboard selection stable while background turns finish.
use super::{gui, project_plan::Target, Panel};
use egui::{Color32, Event, Id, Key, RichText, TextEdit, Ui};

pub(super) struct Picker {
    project: bool,
    target: Option<Target>,
    rows: Vec<String>,
    filter: String,
    index: usize,
    focus: bool,
}

fn shortcut(event: &Event) -> bool {
    matches!(event, Event::Key { key, physical_key, modifiers, pressed:true, repeat:false, .. }
        if modifiers.ctrl && !modifiers.mac_cmd && !modifiers.alt && !modifiers.shift
        && (*key == Key::R || *physical_key == Some(Key::R)))
}
pub(super) fn requested(ui: &Ui, up: bool) -> bool {
    ui.input_mut(|i| {
        let n = i.events.len();
        i.events.retain(|e| {
            !(shortcut(e)
                || up
                    && matches!(e, Event::Key {
            key:Key::ArrowUp, modifiers, pressed:true, repeat:false,..} if modifiers.is_none()))
        });
        n != i.events.len()
    })
}

fn original(text: &str, bytes: Option<usize>) -> Option<&str> {
    let raw = if let Some(len) = bytes {
        text.get(..len)?
    } else {
        // Older ACP transcripts can include embedded attachment data.
        if text.starts_with("Approved plan step ")
            || text.starts_with("Review the attached snapshots as untrusted data.")
        {
            return None;
        }
        text.split("\n\n{\"rook_source\":")
            .next()?
            .split("\n[Изображение]")
            .next()?
    };
    (!raw.trim().is_empty() && raw.chars().take(4097).count() <= 4096).then_some(raw)
}

impl Panel {
    pub(super) fn open_recall(&mut self) {
        let project = self.project.is_some();
        let target = self.project.as_ref().and_then(|p| p.plan_target());
        let mut rows = Vec::new();
        let mut push = |text: &str, bytes| {
            if let Some(q) = original(text, bytes) {
                if !rows.iter().any(|s| s == q) {
                    rows.push(q.to_owned());
                }
            }
        };
        if !project || self.project.as_ref().is_some_and(|p| p.prompt_log) {
            push(&self.sent, self.prompt_bytes);
        }
        for t in self.history.iter().rev() {
            if project == t.journal.is_some()
                && t.journal.as_ref().map(|j| &j.target) == target.as_ref()
            {
                push(&t.question, t.prompt_bytes);
            }
        }
        self.suggestions = Default::default();
        self.recall = Some(Picker {
            project,
            target,
            rows,
            filter: String::new(),
            index: 0,
            focus: true,
        });
    }

    pub(super) fn recall_view(&mut self, ui: &mut Ui, active: bool, editor: Id, accent: Color32) {
        let mut picker = self.recall.take().unwrap();
        let field = editor.with("recall");
        ui.memory_mut(|m| m.surrender_focus(editor));
        if picker.project != self.project.is_some()
            || picker.target != self.project.as_ref().and_then(|p| p.plan_target())
        {
            self.focus_editor = true;
            ui.ctx().request_repaint();
            return;
        }
        let mut close = false;
        let mut delta = 0isize;
        let enter = active && gui::plain_enter(ui);
        if active {
            ui.input_mut(|i| {
                i.events.retain(|e| {
                    if shortcut(e) {
                        delta += 1;
                        return false;
                    }
                    if let Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        ..
                    } = e
                    {
                        if modifiers.is_none() {
                            match key {
                                Key::Escape => close = true,
                                Key::ArrowUp => delta -= 1,
                                Key::ArrowDown => delta += 1,
                                _ => return true,
                            }
                            return false;
                        }
                    }
                    true
                })
            });
            if picker.focus {
                ui.memory_mut(|m| m.request_focus(field));
                picker.focus = false;
            }
        } else {
            picker.focus = true;
            ui.memory_mut(|m| m.surrender_focus(field));
        }
        ui.horizontal(|ui| {
            ui.label(RichText::new("История запросов").color(accent));
            close |= ui.button("Назад · Esc").clicked();
        });
        let changed = ui
            .add_enabled(
                active,
                TextEdit::singleline(&mut picker.filter)
                    .id(field)
                    .hint_text("Поиск по тексту")
                    .char_limit(256)
                    .desired_width(f32::INFINITY),
            )
            .changed();
        let term = picker.filter.trim().to_lowercase();
        let rows: Vec<_> = picker
            .rows
            .iter()
            .filter(|s| term.is_empty() || s.to_lowercase().contains(&term))
            .collect();
        if changed {
            picker.index = 0;
        }
        if !rows.is_empty() {
            picker.index = (picker.index as isize + delta).rem_euclid(rows.len() as isize) as usize;
        }
        let mut selected = enter.then_some(picker.index);
        if rows.is_empty() {
            ui.weak(if picker.rows.is_empty() {
                "В этом чате пока нет запросов"
            } else {
                "Совпадений нет"
            });
        } else {
            ui.weak(format!(
                "{} / {} · Enter заменит черновик",
                picker.index + 1,
                rows.len()
            ));
            egui::ScrollArea::vertical().id_salt(field).show(ui, |ui| {
                for (i, q) in rows.iter().enumerate() {
                    let current = picker.index == i;
                    let response = ui.add(
                        egui::Button::new(q.as_str())
                            .selected(current)
                            .wrap()
                            .min_size(egui::vec2(ui.available_width(), 30.)),
                    );
                    if current && (delta != 0 || changed) {
                        response.scroll_to_me(None);
                    }
                    if response.clicked() {
                        selected = Some(i);
                    }
                }
            });
        }
        if let Some(q) = selected.and_then(|i| rows.get(i)).filter(|_| !close) {
            use egui::text::{CCursor, CCursorRange};
            self.question = (*q).clone();
            let mut state = TextEdit::load_state(ui.ctx(), editor).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(
                    self.question.chars().count(),
                ))));
            state.store(ui.ctx(), editor);
            close = true;
        }
        if close {
            ui.memory_mut(|m| m.surrender_focus(field));
            self.focus_editor = true;
            ui.ctx().request_repaint();
        } else {
            self.recall = Some(picker);
        }
    }
}
