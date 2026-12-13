use super::*;
use crate::{bg::BgQuad, PAD};

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub(crate) enum Side {
    #[default]
    Left,
    Bottom,
    Right,
}
impl Side {
    pub(crate) fn parse(value: &str) -> Self {
        match value {
            "right" => Self::Right,
            "bottom" => Self::Bottom,
            _ => Self::Left,
        }
    }
}
pub(crate) const SIDES: [Side; 3] = [Side::Left, Side::Bottom, Side::Right];

pub(crate) struct Layout {
    pub(crate) terminal: PaneRect,
    pub(crate) rect: PaneRect,
    pub(super) side: Side,
}

// One geometry for drawing, hit testing and the PTY grid. Never cover the
// last few shell rows in a narrow window: use the other axis if necessary.
fn split(full: PaneRect, p: &Panel, cw: f32, lh: f32) -> Option<Layout> {
    let (w, h) = (full.width, full.height);
    let can_side = w >= cw * 60. + PAD && h >= lh * 13.;
    let can_bottom = w >= cw * 40. && h >= lh * 17. + PAD;
    let side = match p.side {
        Side::Bottom if can_bottom => Side::Bottom,
        Side::Bottom if can_side => Side::Right,
        _ if can_side => p.side,
        _ if can_bottom => Side::Bottom,
        _ => return None,
    };
    let mut terminal = full;
    let mut rect = full;
    if side == Side::Bottom {
        let max = ((h - PAD) / lh - 4.).floor().max(13.);
        rect.height = p
            .height_cells
            .unwrap_or((h / lh * 0.42).min(20.))
            .floor()
            .clamp(13., max)
            * lh;
        terminal.height -= rect.height + PAD;
        rect.top += h - rect.height;
    } else {
        let max = ((w - PAD) / cw - 20.).floor().max(40.);
        rect.width = p
            .width_cells
            .unwrap_or((w / cw * 0.34).min(62.))
            .floor()
            .clamp(40., max)
            * cw;
        terminal.width -= rect.width + PAD;
        if side == Side::Right {
            rect.left += w - rect.width;
        } else {
            terminal.left += rect.width + PAD;
        }
    }
    Some(Layout {
        terminal,
        rect,
        side,
    })
}

impl App {
    pub(crate) fn rook_divider(&self, x: f64, y: f64) -> Option<winit::window::CursorIcon> {
        use winit::window::CursorIcon;
        if !self.rook_available() {
            return None;
        }
        let l = self.rook_layout()?;
        let r = l.rect;
        let (x, y) = (x as f32, y as f32);
        let edge = match l.side {
            Side::Bottom => {
                return ((r.left..r.left + r.width).contains(&x)
                    && (r.top - PAD..r.top).contains(&y))
                .then_some(CursorIcon::NsResize)
            }
            Side::Left => r.left + r.width,
            Side::Right => r.left - PAD,
        };
        ((edge..edge + PAD).contains(&x) && (r.top..r.top + r.height).contains(&y))
            .then_some(CursorIcon::EwResize)
    }

    pub(crate) fn drag_rook(&mut self, x: f64, y: f64) -> bool {
        if !self.rook.as_ref().is_some_and(|p| p.dragging) {
            return false;
        }
        let Some(l) = self.rook_layout() else {
            return false;
        };
        let full = self.workspace_rect().unwrap();
        let state = self.state.as_ref().unwrap();
        let scale = state.window.scale_factor() as f32;
        let p = self.rook.as_mut().unwrap();
        match l.side {
            Side::Bottom => {
                p.height_cells = Some(
                    (full.top + full.height - y as f32 - PAD * 0.5)
                        / state.text.line_height().max(16. * scale),
                )
            }
            Side::Left => {
                p.width_cells = Some(
                    (x as f32 - full.left - PAD * 0.5) / state.text.cell_width().max(7. * scale),
                )
            }
            Side::Right => {
                p.width_cells = Some(
                    (full.left + full.width - x as f32 - PAD * 0.5)
                        / state.text.cell_width().max(7. * scale),
                )
            }
        }
        self.pending_pty_resize_at = Some(std::time::Instant::now());
        true
    }

    pub(crate) fn release_rook(&mut self) -> bool {
        if self
            .rook
            .as_mut()
            .is_some_and(|p| std::mem::take(&mut p.dragging))
        {
            self.sync_terminal_size();
            return true;
        }
        false
    }

    pub(crate) fn start_rook_drag(&mut self) {
        self.capture_rook_selection();
        self.rook.as_mut().unwrap().dragging = true;
    }

    // Snapshot the selected text before reflow changes its cell coordinates.
    pub(super) fn capture_rook_selection(&mut self) {
        let Some(sel) = self.selection else { return };
        if self
            .rook
            .as_ref()
            .is_some_and(|p| p.selection.as_ref().is_some_and(|(s, _)| *s == sel))
        {
            return;
        }
        let mut text = self.selection_text_filtered(true).unwrap_or_default();
        if text.len() > 32768 {
            let mut start = text.len() - 32768;
            while !text.is_char_boundary(start) {
                start += 1;
            }
            text.drain(..start);
        }
        self.rook.as_mut().unwrap().selection = Some((sel, text));
    }

    pub(crate) fn rook_visible(&self) -> bool {
        self.rook.as_ref().is_some_and(|p| p.visible)
    }

    pub(crate) fn rook_layout(&self) -> Option<Layout> {
        let p = self.rook.as_ref().filter(|p| p.visible)?;
        let s = self.state.as_ref()?;
        let scale = s.window.scale_factor() as f32;
        // The widgets use logical points independently of terminal zoom.
        split(
            self.workspace_rect()?,
            p,
            s.text.cell_width().max(7. * scale),
            s.text.line_height().max(16. * scale),
        )
    }
    pub(super) fn rook_available(&self) -> bool {
        self.paste_confirmation.is_none()
            && self.context_menu.is_none()
            && self.palette.is_none()
            && self.rename_tab.is_none()
            && !self.show_help
            && !self.show_settings
            && self.search.is_none()
    }
    pub(crate) fn rook_focused(&self) -> bool {
        self.rook.as_ref().is_some_and(|p| p.focused)
            && self.rook_available()
            && self.rook_layout().is_some()
    }
    pub(crate) fn rook_hit(&self, x: f64, y: f64) -> bool {
        self.rook_available()
            && self.rook_layout().is_some_and(|l| {
                let r = l.rect;
                (r.left..r.left + r.width).contains(&(x as f32))
                    && (r.top..r.top + r.height).contains(&(y as f32))
            })
    }
    pub(crate) fn blur_rook(&mut self) {
        if let Some(p) = &mut self.rook {
            if p.focused {
                self.ime_preedit.clear();
                self.ime_anchor = None;
                p.focused = false;
            }
        }
    }
    pub(crate) fn set_rook_side(&mut self, side: Side) {
        self.rook_side = side;
        if let Some(p) = &mut self.rook {
            p.side = side;
            self.sync_terminal_size();
        }
        if let Some(save) = &self.on_rook_dock_change {
            save(match side {
                Side::Left => "left",
                Side::Bottom => "bottom",
                Side::Right => "right",
            });
        }
    }
    pub(crate) fn open_rook(&mut self) {
        if !enabled()
            || !self.rook_available()
            || self.mouse_dragging
            || self.mouse_pty_pane.is_some()
            || self.tab_drag_pending.is_some()
            || self.gap_dragging.is_some()
            || self.tab_dragging.is_some()
        {
            return;
        }
        let Some(uid) = self.focused_pane().map(|p| p.uid) else {
            return;
        };
        let selected = self.selection.is_some();
        let policy = Policy::parse(&self.rook_policy);
        let p = self.rook.get_or_insert_with(|| Panel {
            policy,
            chat_id: chats::next_id(),
            uid,
            share_screen: selected,
            side: self.rook_side,
            ..Default::default()
        });
        p.dragging = false;
        p.visible = !p.visible;
        p.focused = p.visible;
        p.focus_editor = p.visible;
        self.ime_preedit.clear();
        self.ime_anchor = None;
        self.suggestion_popup = None;
        self.refresh_rook();
        if let Some(panel) = self.rook.as_mut().filter(|p| p.visible && p.uid == uid) {
            panel.ensure_chat();
        }
        self.capture_rook_selection();
        self.sync_terminal_size();
    }

    pub(crate) fn refresh_rook(&mut self) {
        if self.rook.is_none() {
            return;
        }
        self.drive_chats();
    }

    pub(crate) fn rook_quads(&self) -> Vec<BgQuad> {
        let Some(l) = self.rook_layout() else {
            return vec![];
        };
        let p = self.rook.as_ref().unwrap();
        let r = l.rect;
        let bg = palette::default_bg();
        let fg = palette::default_fg();
        let accent = palette::accent();
        let panel = std::array::from_fn(|i| ((bg[i] as u16 * 97 + fg[i] as u16 * 3) / 100) as u8);
        let inset = if l.side == Side::Bottom {
            PAD
        } else {
            PAD * 0.5
        };
        let left = r.left - if l.side == Side::Right { inset } else { PAD };
        let mut v = vec![BgQuad::from_srgb(
            [left, r.top - PAD],
            [r.width + PAD + inset, r.height + 2. * PAD],
            panel,
            1.,
        )];
        let hover = self
            .rook_divider(self.cursor_pos.x, self.cursor_pos.y)
            .is_some();
        let highlight = hover || p.dragging;
        let stroke = if highlight { 3. } else { 1. };
        let (pos, size) = match l.side {
            Side::Bottom => ([left, r.top - PAD], [r.width + PAD + inset, stroke]),
            Side::Right => ([left, r.top - PAD], [stroke, r.height + 2. * PAD]),
            Side::Left => (
                [r.left + r.width + inset - stroke, r.top - PAD],
                [stroke, r.height + 2. * PAD],
            ),
        };
        v.push(BgQuad::from_srgb(
            pos,
            size,
            if highlight { accent } else { fg },
            if highlight { 1. } else { 0.12 },
        ));
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dock_reserves_exactly_one_edge() {
        let full = PaneRect {
            left: 10.,
            top: 50.,
            width: 1000.,
            height: 600.,
        };
        let mut p = Panel::default();
        for side in SIDES {
            p.side = side;
            let l = split(full, &p, 9., 18.).unwrap();
            let (r, t) = (l.rect, l.terminal);
            assert_eq!(l.side, side);
            assert!(r.height >= 13. * 18. && r.width >= 40. * 9.);
            match side {
                Side::Left => assert_eq!(r.left + r.width + PAD, t.left),
                Side::Right => assert_eq!(t.left + t.width + PAD, r.left),
                Side::Bottom => assert_eq!(t.top + t.height + PAD, r.top),
            }
        }
        p.width_cells = Some(52.);
        let resized = split(full, &p, 9., 18.).unwrap();
        assert_eq!(resized.rect.width, 52. * 9.);
        p.height_cells = Some(16.);
        p.side = Side::Bottom;
        assert_eq!(split(full, &p, 9., 18.).unwrap().rect.height, 16. * 18.);
        p.side = Side::Right;
        let narrow = PaneRect {
            width: 405.,
            ..full
        };
        assert_eq!(split(narrow, &p, 9., 18.).unwrap().side, Side::Bottom);
        assert!(split(narrow, &p, 15., 18.).is_none());
    }
}
