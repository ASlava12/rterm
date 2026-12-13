//! Read the selected terminal rectangle from one grid generation.
//! Managed tmux profiles reserve the final physical row for the active pane.
use rterm_core::{Position, Terminal};
use std::ops::Range;

pub(super) struct Inner {
    pub id: u64,
    pub alt: bool,
    pub command: String,
    cols: Range<u16>,
    rows: Range<u16>,
}

fn dimensions(text: &str) -> Option<(u16, u16)> {
    let (width, height) = text.split_once('x')?;
    Some((width.parse().ok()?, height.parse().ok()?))
}

pub(super) fn inner(t: &Terminal) -> Option<Inner> {
    if !t.is_on_alt_screen() {
        return None;
    }
    let bottom = t.size().rows.checked_sub(1)?;
    let line: String = t.visible_row(0, bottom)?.iter().map(|c| c.ch).collect();
    let mut fields = line.split_whitespace();
    // Reject prefix, copy and synchronized-input modes.
    let alt = match fields.next()? {
        "app" => true,
        "tty" => false,
        _ => return None,
    };
    let id = fields.next()?.strip_prefix('%')?.parse().ok()?;
    let (rect, window) = fields.next()?.split_once('/')?;
    // A client viewing a cropped window may have a nonzero viewport offset.
    if dimensions(window)? != (t.size().cols, bottom) {
        return None;
    }
    let (size, origin) = rect.split_once('+')?;
    let (width, height) = dimensions(size)?;
    let (x, y) = origin.split_once('+')?;
    let x: u16 = x.parse().ok()?;
    let y: u16 = y.parse().ok()?;
    let cols = x..x.checked_add(width)?;
    let rows = y..y.checked_add(height)?;
    let cursor = t.cursor();
    if cols.end > t.size().cols
        || rows.end > bottom
        || !cols.contains(&cursor.col)
        || !rows.contains(&cursor.row)
    {
        return None;
    }
    if fields.next()? != "·" {
        return None;
    }
    let command = fields.next()?.to_owned();
    if fields.next()? != "·" {
        return None;
    }
    Some(Inner {
        id,
        alt,
        command,
        cols,
        rows,
    })
}

#[derive(Clone)]
pub(super) struct Snapshot {
    pub bracketed_paste: bool,
    // Split panes omit outer soft-wrap flags to avoid joining siblings.
    pub physical_width: Option<usize>,
    pub text: String,
    pub cursor: Position,
    pub alt: bool,
    pub id: Option<u64>,
    pub command: Option<String>,
}

pub(super) fn read(pane: &crate::Pane, offset: u32) -> Option<Snapshot> {
    let t = pane.terminal.lock().ok()?;
    let mut cursor = t.cursor();
    let (cols, rows, alt, id, command) = if pane.tmux_key.is_some() {
        if offset != 0 {
            return None;
        }
        let state = inner(&t)?;
        cursor.col -= state.cols.start;
        cursor.row -= state.rows.start;
        (
            state.cols,
            state.rows,
            state.alt,
            Some(state.id),
            Some(state.command),
        )
    } else {
        (
            0..t.size().cols,
            0..t.size().rows,
            t.is_on_alt_screen(),
            None,
            None,
        )
    };
    let whole_row = cols.start == 0 && cols.end == t.size().cols;
    let physical_width = (!whole_row).then_some(cols.len());
    let text = rows_text(&t, offset, cols, rows, whole_row)?;
    Some(Snapshot {
        // Outer tmux modes cannot establish inner-pane capabilities.
        bracketed_paste: id.is_none() && t.bracketed_paste(),
        physical_width,
        text,
        cursor,
        alt,
        id,
        command,
    })
}

pub(super) fn rows_text(
    t: &Terminal,
    offset: u32,
    cols: Range<u16>,
    rows: Range<u16>,
    whole_row: bool,
) -> Option<String> {
    let mut text = String::new();
    for r in rows {
        let row = t.visible_row(offset, r)?;
        let line: String = row
            .get(usize::from(cols.start)..usize::from(cols.end))?
            .iter()
            .filter(|c| !c.attrs.contains(rterm_core::CellAttrs::WIDE_SPACER))
            .map(|c| {
                if c.attrs.contains(rterm_core::CellAttrs::HIDDEN) {
                    ' '
                } else {
                    c.ch
                }
            })
            .collect();
        text.push_str(line.trim_end());
        // Wrap flags describe the outer grid and cannot join adjacent splits.
        if !whole_row || !t.row_wrapped(offset, r) {
            text.push('\n');
        }
    }
    Some(text)
}

impl crate::Pane {
    /// Live text of the active inner pane. Ambiguous tmux layouts yield no text.
    pub fn active_screen_text(&self) -> Option<String> {
        read(self, 0).map(|s| s.text)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rook::{request_body, Panel, Source};

    #[test]
    fn splits_use_local_cursor_and_reject_inconsistent_geometry() {
        let mut p = crate::tests::test_pane("ssh");
        p.tmux_key = Some("lab".into());
        let paint = |status: &str| {
            let mut t = p.terminal.lock().unwrap();
            t.resize(rterm_core::Size { cols: 64, rows: 8 });
            t.advance(format!("\x1b[?1049h\x1b[2J\x1b[HABOVE\x1b[4;1HLEFT\x1b[4;34HRIGHT\x1b[8;1H {status}  ·  bash  · work\x1b[4;39H").as_bytes());
        };
        paint("tty %7 31x4+33+3/64x7");
        let s = read(&p, 0).unwrap();
        assert_eq!(s.text.trim(), "RIGHT");
        assert_eq!((s.cursor.col, s.cursor.row), (5, 0));
        assert_eq!(s.id, Some(7));
        assert!(read(&p, 1).is_none());
        for status in [
            "tty %7 31x4+33+3/65x7",
            "tty %7 31x4+33+3/64x6",
            "tty %7 32x4+33+3/64x7",
            "tty %7 65535x4+33+3/64x7",
            "tty %7 31x5+33+3/64x7",
            "tty %7 31x4+0+3/64x7",
            "tty %7 31x4+33",
            "sync %7 31x4+33+3/64x7",
            "copy %7 31x4+33+3/64x7",
            "keys %7 31x4+33+3/64x7",
        ] {
            paint(status);
            assert!(read(&p, 0).is_none(), "{status}");
        }
    }

    #[test]
    fn history_stays_with_its_inner_pane() {
        let mut panel = Panel {
            uid: 1,
            tmux_id: Some(7),
            sent: "question".into(),
            answer: "reply".into(),
            source: Some(Source::Chat),
            ..Default::default()
        };
        panel.finish_turn("");
        assert_eq!(request_body(&panel, None)["history"][0]["answer"], "reply");
        for id in [Some(8), None] {
            panel.tmux_id = id;
            assert!(request_body(&panel, None).get("history").is_none());
        }
    }
}

/// The terminal that owns an action, with an optional snapshot from a
/// specifically addressed tmux pane. Only the local variant may write a PTY.
#[derive(Clone, Copy)]
pub(super) struct Target<'a> {
    pub pane: &'a crate::Pane,
    pub remote: Option<&'a Snapshot>,
}
impl<'a> From<&'a crate::Pane> for Target<'a> {
    fn from(pane: &'a crate::Pane) -> Self {
        Self { pane, remote: None }
    }
}
impl std::ops::Deref for Target<'_> {
    type Target = crate::Pane;
    fn deref(&self) -> &Self::Target {
        self.pane
    }
}
impl Target<'_> {
    pub fn snapshot(self) -> Option<Snapshot> {
        self.remote.cloned().or_else(|| read(self.pane, 0))
    }
    pub fn text(self) -> Option<String> {
        self.snapshot().map(|s| s.text)
    }
    pub fn id(self) -> Option<u64> {
        self.remote
            .map_or_else(|| super::interactive::tmux_id(self.pane), |s| s.id)
    }
    pub fn same(self, id: Option<u64>) -> bool {
        self.remote.map_or_else(
            || super::interactive::same_target(self.pane, id),
            |s| id.is_some() && s.id == id,
        )
    }
    pub fn alternate(self) -> Option<bool> {
        if let Some(view) = self.remote {
            return Some(view.alt);
        }
        let term = self.terminal.lock().ok()?;
        Some(super::interactive::alternate(self.pane, &term))
    }
    pub fn stamp(self) -> u64 {
        if let Some(s) = self.remote {
            use std::hash::{Hash, Hasher};
            let mut hash = std::hash::DefaultHasher::new();
            (&s.text, s.cursor.row, s.cursor.col, s.alt, &s.command).hash(&mut hash);
            hash.finish()
        } else {
            self.last_output_ms
                .load(std::sync::atomic::Ordering::Relaxed)
        }
    }
    pub fn rook_generation(self) -> u64 {
        if let Some(id) = self.remote.and_then(|s| s.id) {
            return self.tmux_inputs.lock().unwrap().generation(id);
        }
        self.pane.rook_generation()
    }
    pub fn rook_empty(self) -> bool {
        if let Some(id) = self.remote.and_then(|s| s.id) {
            return self.tmux_inputs.lock().unwrap().empty(id);
        }
        self.pane.rook_empty()
    }
}
