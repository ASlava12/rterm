//! Physical shortcuts stay usable when the current input source is Cyrillic.
use crate::{AbsPoint, ActiveSelection, App, AppAction as A, SelectionMode};
use winit::{
    event::KeyEvent,
    keyboard::{KeyCode as K, ModifiersState as M, PhysicalKey},
};

#[derive(Debug, Clone, Copy)]
enum Shortcut {
    Action(A),
    Tab(usize),
    SelectAll,
    FindSelection,
    Rook,
    Edit(&'static [u8]),
    Ignore,
}

fn shortcut(mods: M, key: K, editor: bool) -> Option<Shortcut> {
    use Shortcut::*;
    let cmd = M::SUPER;
    let shift = cmd | M::SHIFT;
    let opt = cmd | M::ALT;
    if mods == cmd {
        let digits = [
            K::Digit1,
            K::Digit2,
            K::Digit3,
            K::Digit4,
            K::Digit5,
            K::Digit6,
            K::Digit7,
            K::Digit8,
            K::Digit9,
        ];
        if let Some(i) = digits.iter().position(|k| *k == key) {
            return Some(Tab(i));
        }
    }
    let s = match (mods, key) {
        (m, K::KeyT) if m == cmd => Action(A::NewTab),
        (m, K::KeyW) if m == cmd => Action(A::ClosePane),
        (m, K::KeyW) if m == shift => Action(A::CloseTab),
        (m, K::KeyD) if m == cmd => Action(A::SplitVertical),
        (m, K::KeyD) if m == shift => Action(A::SplitHorizontal),
        (m, K::BracketLeft) if m == cmd => Action(A::FocusPrevPane),
        (m, K::BracketRight) if m == cmd => Action(A::FocusNextPane),
        (m, K::BracketLeft) if m == shift => Action(A::PrevTab),
        (m, K::BracketRight) if m == shift => Action(A::NextTab),
        (m, K::ArrowLeft) if m == opt => Action(A::PrevTab),
        (m, K::ArrowRight) if m == opt => Action(A::NextTab),
        (m, K::Tab) if m == M::CONTROL => Action(A::NextTab),
        (m, K::Tab) if m == (M::CONTROL | M::SHIFT) => Action(A::PrevTab),
        (m, K::Slash) if m == shift => Action(A::ToggleHelp),
        (m, K::KeyI) if m == shift => Action(A::RenameTab),
        (m, K::Enter | K::NumpadEnter) if m == shift => Action(A::ZoomPane),
        (m, K::KeyP) if m == shift => Action(A::OpenPalette),
        (m, K::KeyA) if m == shift && crate::rook::enabled() => Rook,
        (m, K::Comma) if m == cmd => Action(A::OpenSettings),
        (m, K::Minus | K::NumpadSubtract) if m == cmd => Action(A::FontDecrease),
        (m, K::Equal | K::NumpadAdd) if m == cmd || m == shift => Action(A::FontIncrease),
        (m, K::Digit0 | K::Numpad0) if m == cmd => Action(A::FontReset),
        (m, K::KeyM) if m == cmd => Action(A::MinimizeWindow),
        (m, K::KeyQ) if m == cmd => Action(A::Quit),
        _ if editor => return None,
        (m, K::KeyA) if m == cmd => SelectAll,
        (m, K::KeyC) if m == cmd => Action(A::CopySelection),
        (m, K::KeyV) if m == cmd || m == shift => Action(A::PasteClipboard),
        (m, K::KeyE) if m == cmd => FindSelection,
        (m, K::ArrowUp) if m == shift => Action(A::JumpPrevPrompt),
        (m, K::ArrowDown) if m == shift => Action(A::JumpNextPrompt),
        (m, K::KeyF) if m == cmd => Action(A::StartSearch),
        (m, K::KeyK) if m == cmd => Action(A::ClearScrollback),
        (m, K::ArrowUp) if m == cmd => Action(A::ScrollHome),
        (m, K::ArrowDown) if m == cmd => Action(A::ScrollEnd),
        (m, K::ArrowLeft) if m == cmd => Edit(b"\x01"),
        (m, K::ArrowRight) if m == cmd => Edit(b"\x05"),
        (m, K::Backspace) if m == cmd => Edit(b"\x15"),
        (m, K::Delete) if m == cmd => Edit(b"\x0b"),
        (m, K::Delete) if m == M::ALT => Edit(b"\x1bd"),
        (m, K::KeyZ) if m == cmd => Edit(b"\x1f"),
        (m, K::ArrowLeft) if m == M::ALT => Edit(b"\x1bb"),
        (m, K::ArrowRight) if m == M::ALT => Edit(b"\x1bf"),
        (m, K::Backspace) if m == M::ALT => Edit(b"\x17"),
        _ if mods.super_key() => Ignore,
        _ => return None,
    };
    Some(s)
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, PartialEq)]
enum WindowKey {
    Hide,
    HideOthers,
    Fullscreen,
}

#[cfg(any(target_os = "macos", test))]
fn window_key(mods: M, key: PhysicalKey) -> Option<WindowKey> {
    match key {
        PhysicalKey::Code(K::KeyH) if mods == M::SUPER => Some(WindowKey::Hide),
        PhysicalKey::Code(K::KeyH) if mods == (M::SUPER | M::ALT) => Some(WindowKey::HideOthers),
        PhysicalKey::Code(K::KeyF) if mods == (M::SUPER | M::CONTROL) => {
            Some(WindowKey::Fullscreen)
        }
        _ => None,
    }
}

fn selection_query(text: &str) -> Option<&str> {
    text.lines()
        .find(|line| !line.trim().is_empty())
        .filter(|line| line.len() <= 4096 && !line.chars().any(char::is_control))
}

impl App {
    fn mac_find_selection(&mut self) {
        let Some(sel) = self.selection else { return };
        if self.active_tab().and_then(|tab| tab.focused_index()) != Some(sel.pane_idx) {
            return;
        }
        let Some(text) = self.selection_text_filtered(true) else {
            return;
        };
        let Some(query) = selection_query(&text) else {
            return;
        };
        if self.search.is_none() {
            self.start_search();
        }
        if let Some(search) = &mut self.search {
            search.query = query.to_owned();
            search.regex_mode = false;
            self.refresh_matches();
        }
    }

    // Window commands also work over modal editors. Consume their events
    // before either egui or the PTY gets the corresponding letter.
    #[cfg(target_os = "macos")]
    pub(crate) fn mac_window_key(
        &mut self,
        el: &winit::event_loop::ActiveEventLoop,
        event: &KeyEvent,
    ) -> bool {
        use winit::platform::macos::ActiveEventLoopExtMacOS;
        use winit::window::Fullscreen;
        let Some(key) = window_key(self.modifiers, event.physical_key) else {
            return false;
        };
        if event.state != winit::event::ElementState::Pressed || event.repeat {
            return true;
        }
        if !self.gui_modal()
            && self.paste_confirmation.is_none()
            && self.context_menu.is_none()
            && self.palette.is_none()
            && self.search.is_none()
            && !self.show_help
            && !self.show_settings
        {
            if let Some(exit) = self.check_user_bindings(event) {
                if exit {
                    el.exit();
                }
                return true;
            }
        }
        match key {
            WindowKey::Hide => el.hide_application(),
            WindowKey::HideOthers => el.hide_other_applications(),
            WindowKey::Fullscreen => {
                if let Some(state) = &self.state {
                    let w = &state.window;
                    w.set_fullscreen(
                        w.fullscreen()
                            .is_none()
                            .then_some(Fullscreen::Borderless(None)),
                    );
                }
            }
        }
        true
    }

    pub(crate) fn mac_query(&mut self, event: &KeyEvent) -> bool {
        if !cfg!(target_os = "macos") {
            return false;
        }
        let erase_word = self.modifiers == M::ALT && event.physical_key == K::Backspace;
        if !erase_word && !self.modifiers.super_key() {
            return false;
        }
        if self.search.is_some() && self.modifiers == M::SUPER && event.physical_key == K::KeyE {
            if !event.repeat {
                self.mac_find_selection();
            }
            return true;
        }
        if self.search.is_some() && event.physical_key == K::KeyG {
            self.search_step(if self.modifiers.shift_key() { -1 } else { 1 });
            return true;
        }
        let query = if let Some(search) = &mut self.search {
            &mut search.query
        } else if let Some(palette) = &mut self.palette {
            &mut palette.query
        } else {
            return false;
        };
        match event.physical_key {
            PhysicalKey::Code(K::KeyV) if !event.repeat => {
                if let Ok(text) = arboard::Clipboard::new().and_then(|mut cb| cb.get_text()) {
                    query.extend(text.chars().filter(|c| !c.is_control()).take(4096));
                }
            }
            PhysicalKey::Code(K::Backspace) if erase_word => {
                query.truncate(crate::word_back_delete_index(query))
            }
            PhysicalKey::Code(K::Backspace) => query.clear(),
            _ => return true,
        }
        if self.search.is_some() {
            self.refresh_matches();
        } else {
            self.refresh_palette();
        }
        true
    }

    pub(crate) fn mac_global(&self, event: &KeyEvent) -> bool {
        cfg!(target_os = "macos")
            && matches!(event.physical_key,PhysicalKey::Code(k) if shortcut(self.modifiers,k,true).is_some())
    }
    pub(crate) fn mac_shortcut(&mut self, event: &KeyEvent, editor: bool) -> Option<bool> {
        if !cfg!(target_os = "macos") {
            return None;
        }
        let PhysicalKey::Code(k) = event.physical_key else {
            return self.modifiers.super_key().then_some(false);
        };
        let key = shortcut(self.modifiers, k, editor)?;
        if event.repeat
            && !matches!(
                key,
                Shortcut::Edit(_)
                    | Shortcut::Action(A::FontIncrease | A::FontDecrease | A::NextTab | A::PrevTab)
            )
        {
            return Some(false);
        }
        if editor {
            if let Some(exit) = self.check_user_bindings(event) {
                return Some(exit);
            }
            if !matches!(
                key,
                Shortcut::Rook
                    | Shortcut::Action(
                        A::FontIncrease | A::FontDecrease | A::FontReset | A::MinimizeWindow
                    )
            ) {
                self.blur_rook();
            }
        }
        match key {
            Shortcut::Action(action) => {
                if self.dispatch_action(action) {
                    return Some(true);
                }
            }
            Shortcut::Tab(i) => self.select_tab(i),
            Shortcut::Rook => self.open_rook(),
            Shortcut::FindSelection => self.mac_find_selection(),
            Shortcut::SelectAll => {
                let tab = self.active_tab()?;
                let pane_idx = tab.focused_index()?;
                let term = tab.pane_at(pane_idx)?.terminal.lock().ok()?;
                let history = if term.is_on_alt_screen() {
                    0
                } else {
                    term.scrollback_len()
                };
                let size = term.size();
                drop(term);
                self.selection = Some(ActiveSelection {
                    pane_idx,
                    mode: SelectionMode::Char,
                    pivot: None,
                    anchor: AbsPoint { abs_row: 0, col: 0 },
                    focus: AbsPoint {
                        abs_row: (history + usize::from(size.rows)).saturating_sub(1) as i64,
                        col: size.cols.saturating_sub(1),
                    },
                });
            }
            Shortcut::Edit(bytes) => {
                if !self.ime_preedit.is_empty() {
                    return Some(false);
                }
                if self.focused_pane().is_some_and(|p| {
                    p.terminal
                        .lock()
                        .is_ok_and(|t| t.is_on_alt_screen() || t.kitty_keyboard_flags() != 0)
                }) {
                    if self.modifiers.alt_key() {
                        self.forward_key_to_pty(event);
                    }
                    return Some(false);
                }
                self.selection = None;
                self.reset_cursor_blink();
                self.dispatch_input_bytes(bytes);
            }
            Shortcut::Ignore => return Some(false),
        }
        if editor {
            self.refresh_rook();
        }
        Some(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn mac_search_and_prompt_navigation_leave_editor_keys_alone() {
        let shift = M::SUPER | M::SHIFT;
        assert!(matches!(
            shortcut(M::SUPER, K::KeyE, false),
            Some(Shortcut::FindSelection)
        ));
        assert!(matches!(
            shortcut(shift, K::ArrowUp, false),
            Some(Shortcut::Action(A::JumpPrevPrompt))
        ));
        assert!(matches!(
            shortcut(shift, K::ArrowDown, false),
            Some(Shortcut::Action(A::JumpNextPrompt))
        ));
        for (mods, key) in [
            (M::SUPER, K::KeyE),
            (shift, K::ArrowUp),
            (shift, K::ArrowDown),
        ] {
            assert!(shortcut(mods, key, true).is_none());
        }
        assert_eq!(
            selection_query("\nошибка [42]\r\nдалее"),
            Some("ошибка [42]")
        );
        assert_eq!(selection_query("   "), None);
        assert_eq!(selection_query(&"a".repeat(4097)), None);
    }

    #[test]
    fn window_keys_require_exact_modifiers() {
        assert_eq!(window_key(M::SUPER, K::KeyH.into()), Some(WindowKey::Hide));
        assert_eq!(
            window_key(M::SUPER | M::ALT, K::KeyH.into()),
            Some(WindowKey::HideOthers)
        );
        assert_eq!(
            window_key(M::SUPER | M::CONTROL, K::KeyF.into()),
            Some(WindowKey::Fullscreen)
        );
        assert_eq!(window_key(M::SUPER, K::KeyF.into()), None);
        assert_eq!(window_key(M::CONTROL, K::KeyH.into()), None);
    }

    #[test]
    fn shell_edits_leave_editor_and_job_control_alone() {
        for (mods, key, expected) in [
            (M::SUPER, K::KeyZ, &b"\x1f"[..]),
            (M::SUPER, K::Delete, b"\x0b"),
            (M::ALT, K::Delete, b"\x1bd"),
        ] {
            assert!(
                matches!(shortcut(mods,key,false),Some(Shortcut::Edit(bytes)) if bytes == expected)
            );
            assert!(shortcut(mods, key, true).is_none());
        }
        assert!(shortcut(M::CONTROL, K::KeyZ, false).is_none());
        let shift = M::SUPER | M::SHIFT;
        assert!(shortcut(shift, K::KeyV, true).is_none());
        assert!(matches!(
            shortcut(shift, K::KeyV, false),
            Some(Shortcut::Action(A::PasteClipboard))
        ));
        for editor in [false, true] {
            assert!(matches!(
                shortcut(shift, K::Slash, editor),
                Some(Shortcut::Action(A::ToggleHelp))
            ));
            assert!(matches!(
                shortcut(shift, K::KeyI, editor),
                Some(Shortcut::Action(A::RenameTab))
            ));
            assert!(matches!(
                shortcut(shift, K::Enter, editor),
                Some(Shortcut::Action(A::ZoomPane))
            ));
        }
    }

    #[test]
    fn mac_key_routing() {
        for k in [
            K::KeyA,
            K::KeyC,
            K::KeyV,
            K::KeyX,
            K::KeyZ,
            K::ArrowLeft,
            K::Backspace,
        ] {
            assert!(shortcut(M::SUPER, k, true).is_none());
        }
        assert!(matches!(
            shortcut(M::SUPER, K::KeyC, false),
            Some(Shortcut::Action(A::CopySelection))
        ));
        assert!(shortcut(M::CONTROL, K::KeyC, false).is_none());
        assert!(matches!(
            shortcut(M::SUPER, K::KeyV, false),
            Some(Shortcut::Action(A::PasteClipboard))
        ));
        for editor in [true, false] {
            assert!(matches!(
                shortcut(M::SUPER, K::KeyW, editor),
                Some(Shortcut::Action(A::ClosePane))
            ));
            assert!(matches!(
                shortcut(M::SUPER | M::SHIFT, K::KeyW, editor),
                Some(Shortcut::Action(A::CloseTab))
            ));
            assert!(matches!(
                shortcut(M::SUPER, K::KeyD, editor),
                Some(Shortcut::Action(A::SplitVertical))
            ));
            assert!(matches!(
                shortcut(M::SUPER | M::SHIFT, K::KeyD, editor),
                Some(Shortcut::Action(A::SplitHorizontal))
            ));
            assert!(matches!(
                shortcut(M::SUPER | M::ALT, K::ArrowRight, editor),
                Some(Shortcut::Action(A::NextTab))
            ));
            assert!(matches!(
                shortcut(M::SUPER, K::KeyT, editor),
                Some(Shortcut::Action(A::NewTab))
            ));
            assert!(matches!(
                shortcut(M::SUPER, K::Digit9, editor),
                Some(Shortcut::Tab(8))
            ));
            assert!(matches!(
                shortcut(M::SUPER | M::SHIFT, K::BracketLeft, editor),
                Some(Shortcut::Action(A::PrevTab))
            ));
        }
        assert!(matches!(
            shortcut(M::ALT, K::ArrowLeft, false),
            Some(Shortcut::Edit(b"\x1bb"))
        ));
        assert!(matches!(
            shortcut(M::SUPER, K::KeyS, false),
            Some(Shortcut::Ignore)
        ));
    }
}
