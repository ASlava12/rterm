//! Shared widget input and modal windows. PTY events stay on the winit path.
use crate::rook::gui::Action;
use crate::{palette, App, RenameTabState, RenameTarget, SettingsHit};
use egui::{pos2, vec2, Context, Id, Key, Rect, ScrollArea, TextEdit};
use winit::{
    event::{ElementState, WindowEvent},
    keyboard::{KeyCode, ModifiersState},
};

impl App {
    pub(crate) fn gui_modal(&self) -> bool {
        (self.show_settings || self.rename_tab.is_some())
            && self.paste_confirmation.is_none()
            && self.context_menu.is_none()
            && self.palette.is_none()
    }

    pub(crate) fn route_gui_event(&mut self, event: &WindowEvent) {
        let modal = self.gui_modal();
        if !self.rook_visible() && !modal {
            return;
        }
        let over = modal || self.rook_hit(self.cursor_pos.x, self.cursor_pos.y);
        if let WindowEvent::DroppedFile(path) = event {
            if over && !modal {
                if let Some(panel) = self.rook.as_mut() {
                    panel.drop_file(path.clone());
                }
            }
            return;
        }
        let send = match event {
            WindowEvent::KeyboardInput { event: key, .. } => {
                (modal && self.rename_tab.is_some())
                    || self.rook_focused()
                        && !self.rook_navigation(key)
                        && !(self.modifiers == (ModifiersState::CONTROL | ModifiersState::SHIFT)
                            && key.physical_key == KeyCode::KeyA)
            }
            WindowEvent::Ime(_) => self.rook_focused() || (modal && self.rename_tab.is_some()),
            WindowEvent::MouseInput { state, .. } => over || *state == ElementState::Released,
            WindowEvent::MouseWheel { .. } => over && !self.modifiers.control_key(),
            WindowEvent::CursorMoved { .. }
            | WindowEvent::CursorLeft { .. }
            | WindowEvent::ModifiersChanged(_)
            | WindowEvent::Focused(_) => true,
            _ => false,
        };
        if send {
            if let Some(state) = self.state.as_mut() {
                state.gui_event(event, self.modifiers);
            }
        }
    }

    pub(crate) fn prepare_gui(&mut self) {
        let layout = self.rook_layout();
        let modal = self.gui_modal();
        if layout.is_none() && !modal {
            if let Some(state) = &mut self.state {
                state.hide_gui();
            }
            return;
        };
        let settings = (modal && self.show_settings).then(|| Settings::from_app(self));
        let active = self.rook_focused();
        let selection = self.selection.is_some();
        let target = self
            .active_tab()
            .map(|t| {
                let name = t.custom_title.clone().unwrap_or_else(|| {
                    self.focused_pane()
                        .map(|p| p.display_title())
                        .unwrap_or_default()
                });
                format!(
                    "{}  /  Панель {}   ·   {}",
                    self.active_tab + 1,
                    t.focused_index().unwrap_or(0) + 1,
                    name
                )
            })
            .unwrap_or_default();
        let Some(state) = &mut self.state else { return };
        let mut setting = None;
        let mut commit = None;
        let mut action = None;
        state.gui_frame(self.window_focused, |ctx| {
            if let Some(layout) = &layout {
                let r = layout.rect;
                let rect = Rect::from_min_size(pos2(r.left, r.top), vec2(r.width, r.height))
                    / ctx.pixels_per_point();
                if let Some(a) = self
                    .rook
                    .as_mut()
                    .unwrap()
                    .widgets(ctx, rect, &target, active, selection)
                {
                    if !modal {
                        action = Some(a);
                    }
                }
            }
            if let Some(s) = &settings {
                if let Some(hit) = s.show(ctx) {
                    setting = Some(hit);
                }
            } else if modal {
                if let Some(rt) = &mut self.rename_tab {
                    if let Some(result) = rename(ctx, rt) {
                        commit = Some(result);
                    }
                }
            }
        });
        self.save_rook_policy();
        if let Some(action) = action {
            self.state.as_ref().unwrap().window.request_redraw();
            match action {
                Action::CheckStep => self.rook.as_mut().unwrap().check_step(self.waker.clone()),
                Action::ReviewRemote(index, undo) => {
                    self.rook
                        .as_mut()
                        .unwrap()
                        .review_remote(index, undo, self.waker.clone())
                }
                Action::ReviewFile(index, accept, hunk) => {
                    self.rook
                        .as_mut()
                        .unwrap()
                        .review_file(index, accept, hunk, self.waker.clone())
                }
                Action::Extension(op) => self
                    .rook
                    .as_mut()
                    .unwrap()
                    .extension(op, self.waker.clone()),
                Action::Worktree(op) => self.worktree(op),
                Action::ResumeRewind => self.rook.as_mut().unwrap().resume_rewind(self.waker.clone()),
                Action::Rewind => self
                    .rook
                    .as_mut()
                    .unwrap()
                    .rewind_project(self.waker.clone()),
                Action::Jump(id, index) => self.jump_to_message(id, index),
                Action::StopDelegate(chat, key) => self.stop_delegate(chat, key),
                Action::JobChat(id, index) => self.overview_job(id, index),
                Action::StopChat(id) => self.stop_chat(id),
                Action::Browse(op) => self.rook.as_mut().unwrap().browse_sessions(op,self.waker.clone()),
                Action::ToolOutput(id, changes) => self.rook.as_mut().unwrap().open_output(id, changes, self.waker.clone()),
                Action::Job(control) => self
                    .rook
                    .as_mut()
                    .unwrap()
                    .control_job(control, self.waker.clone()),
                Action::Chat(id) => self.select_chat(id),
                Action::ShowTmux(id) => self.show_tmux_chat(id),
                Action::CloseChat(id) => {
                    self.close_chat(id);
                    if self.rook_layout().is_none() {
                        self.state.as_mut().unwrap().hide_gui();
                    }
                }
                Action::RenameChat(id) => self.start_chat_rename(id),
                Action::ApprovePlan => self.approve_rook_plan(),
                Action::ResumeQueue => self.rook.as_mut().unwrap().resume_queue(self.waker.clone()),
                Action::Link(allow) => self.rook.as_mut().unwrap().start_link(allow, self.waker.clone()),
                Action::SteerProject => self.rook.as_mut().unwrap().steer_project(),
                Action::Submit => self.submit_rook(crate::rook::Attachment::Default),
                Action::Grant(grant) => self.rook.as_mut().unwrap().grant_screen(grant),
                Action::ShareOnce => self.submit_rook(crate::rook::Attachment::Once),
                Action::WithoutScreen => self.submit_rook(crate::rook::Attachment::Skip),
                Action::Choose(i) => self.choose_tab(i),
                Action::Cancel => self.rook.as_mut().unwrap().cancel_request(),
                Action::Hide => {
                    self.open_rook();
                    self.state.as_mut().unwrap().hide_gui();
                }
                Action::Blur => self.blur_rook(),
                Action::Insert => self.deliver_rook(crate::rook::Delivery::Insert),
                Action::Run => self.deliver_rook(crate::rook::Delivery::Confirmed),
            }
        }
        if let Some(hit) = setting {
            self.apply_setting(hit);
        }
        match commit {
            Some(true) => self.commit_tab_rename(),
            Some(false) => self.cancel_tab_rename(),
            None => {}
        }
        self.update_cursor_icon(self.cursor_pos.x, self.cursor_pos.y);
    }
}

fn dialog(id: &str) -> egui::Modal {
    let [r, g, b] = palette::default_bg();
    let id = Id::new(id);
    egui::Modal::new(id)
        .area(egui::Modal::default_area(id).default_height(590.))
        .frame(
            egui::Frame::none()
                .fill(egui::Color32::from_rgb(r, g, b))
                .rounding(12.)
                .inner_margin(20.)
                .stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_gray(68))),
        )
}

fn rename(ctx: &Context, rt: &mut RenameTabState) -> Option<bool> {
    let mut result = None;
    let response = dialog("rename").show(ctx, |ui| {
        ui.set_width(380.);
        ui.spacing_mut().item_spacing.y = 12.;
        match rt.target {
            RenameTarget::Terminal(index) => ui.heading(format!("Название вкладки {}", index + 1)),
            RenameTarget::Rook(_) => ui.heading("Название вкладки Rook"),
        };
        let id = Id::new("tab-title");
        if rt.pristine && !ui.is_sizing_pass() {
            let mut state = egui::text_edit::TextEditState::default();
            use egui::text::{CCursor, CCursorRange};
            state.cursor.set_char_range(Some(CCursorRange::two(
                CCursor::new(0),
                CCursor::new(rt.buffer.chars().count()),
            )));
            state.store(ctx, id);
            ui.memory_mut(|m| m.request_focus(id));
            rt.pristine = false;
        }
        let enter = ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Enter));
        ui.add(
            TextEdit::singleline(&mut rt.buffer)
                .id(id)
                .desired_width(f32::INFINITY)
                .margin(vec2(9., 8.))
                .hint_text("Автоматическое название"),
        );
        rt.buffer.retain(|c| !c.is_control());
        ui.weak("Очистите поле, чтобы вернуть название из терминала.");
        ui.horizontal(|ui| {
            if ui.button("Сохранить").clicked() || enter {
                result = Some(true);
            }
            if ui.button("Отмена").clicked() {
                result = Some(false);
            }
        });
    });
    if response.should_close() {
        Some(false)
    } else {
        result
    }
}

struct Settings {
    theme: String,
    side: crate::rook::Side,
    history: bool,
    font: f32,
    opacity: f32,
    blink: bool,
    scrollbar: bool,
    images: bool,
    highlight: bool,
}
impl Settings {
    fn from_app(app: &App) -> Self {
        Self {
            theme: app.active_theme.clone(),
            side: app.rook_side,
            history: app.restore_rook_chats,
            font: app.font_size,
            opacity: app.opacity,
            blink: app.cursor_blink,
            scrollbar: app.show_scrollbar,
            images: app.image_auto_detect,
            highlight: crate::highlight::is_enabled(),
        }
    }

    fn show(&self, ctx: &Context) -> Option<SettingsHit> {
        use SettingsHit::*;
        let mut action = None;
        let response = dialog("settings").show(ctx, |ui| {
            ui.set_width(470.);
            ui.set_max_height((ctx.screen_rect().height() - 80.).max(200.));
            ui.spacing_mut().item_spacing = vec2(8., 8.);
            ui.spacing_mut().button_padding = vec2(10., 4.);
            ui.horizontal(|ui| {
                ui.heading("Настройки");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button("Готово").clicked() {
                        action = Some(Close);
                    }
                    if ui.button("Справка").clicked() {
                        action = Some(OpenHelp);
                    }
                });
            });
            ui.separator();
            ScrollArea::vertical()
                .max_height((ctx.screen_rect().height() - 130.).max(120.))
                .show(ui, |ui| {
                    if crate::rook::enabled() {
                        ui.strong("Положение панели Rook");
                        ui.horizontal(|ui| {
                            for (side, label) in
                                crate::rook::SIDES
                                    .into_iter()
                                    .zip(["Слева", "Снизу", "Справа"])
                            {
                                if ui.selectable_label(self.side == side, label).clicked() {
                                    action = Some(RookDock(side));
                                }
                            }
                        });
                        let mut history = self.history;
                        if ui.checkbox(&mut history, "Восстанавливать чаты Rook при запуске").changed() {
                            action = Some(RookHistory(history));
                        }
                        ui.weak("Диалоги и черновики сохраняются на диске без шифрования. Задачи возобновляются вручную.");
                        ui.separator();
                    }
                    ui.strong("Цветовая тема");
                    ui.horizontal_wrapped(|ui| {
                        for &(name, _) in palette::builtin_themes() {
                            if ui
                                .selectable_label(self.theme.eq_ignore_ascii_case(name), name)
                                .clicked()
                            {
                                action = Some(Theme(name));
                            }
                        }
                    });
                    ui.separator();
                    egui::Grid::new("metrics")
                        .spacing([14., 8.])
                        .show(ui, |ui| {
                            for (title, value, step, change) in [
                                (
                                    "Размер шрифта",
                                    format!("{:.1} pt", self.font),
                                    1.,
                                    FontDelta as fn(f32) -> SettingsHit,
                                ),
                                (
                                    "Непрозрачность",
                                    format!("{:.0} %", self.opacity * 100.),
                                    0.05,
                                    OpacityDelta,
                                ),
                            ] {
                                ui.label(title);
                                ui.label(value);
                                for (label, d) in [("−", -step), ("+", step), ("Сбросить", 0.)]
                                {
                                    if ui.button(label).clicked() {
                                        action = Some(change(d));
                                    }
                                }
                                ui.end_row();
                            }
                        });
                    ui.separator();
                    for (mut on, label, hit) in [
                        (self.blink, "Мигающий курсор", ToggleBlink),
                        (self.scrollbar, "Полоса прокрутки", ToggleScrollbar),
                        (
                            self.images,
                            "Автоматически показывать изображения",
                            ToggleAutoDetectImages,
                        ),
                        (self.highlight, "Подсветка синтаксиса", ToggleHighlight),
                    ] {
                        if ui.checkbox(&mut on, label).changed() {
                            action = Some(hit);
                        }
                    }
                });
        });
        if response.should_close() {
            Some(Close)
        } else {
            action
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rename_selects_prefill_and_commits_edited_text() {
        let ctx = Context::default();
        let mut rt = RenameTabState {
            target: RenameTarget::Terminal(0),
            buffer: "bash".into(),
            pristine: true,
        };
        let mut frame = |events| {
            let mut action = None;
            let _ = ctx.run(
                egui::RawInput {
                    events,
                    ..Default::default()
                },
                |ctx| {
                    if let Some(result) = rename(ctx, &mut rt) {
                        action = Some(result);
                    }
                },
            );
            action
        };
        frame(vec![]);
        frame(vec![]);
        frame(vec![egui::Event::Text("сборка".into())]);
        assert_eq!(
            frame(vec![egui::Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                modifiers: egui::Modifiers::NONE,
                pressed: true,
                repeat: false
            }]),
            Some(true)
        );
        assert_eq!(rt.buffer, "сборка");
    }
}
