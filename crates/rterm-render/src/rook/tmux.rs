//! Input isolation for the managed tmux profile. Its single local PTY
//! multiplexes several shells. No typed bytes are kept here.
use super::*;
use std::collections::HashMap;

#[derive(Default)]
pub(crate) struct Inputs {
    sequence: u64,
    unknown: u64,
    panes: HashMap<u64, (u64, bool)>,
    prefix: Option<u64>,
    switching: Option<(u64, Instant)>,
}

impl Inputs {
    fn feed(&mut self, active: Option<(u64, bool)>, bytes: &[u8]) {
        // Only recognize navigation in the default key table of the
        // dedicated server. Never classify compound/pasted input as navigation.
        if bytes == b"\x02" && self.prefix.is_none() && active.is_some() {
            self.prefix = active.map(|a| a.0);
            return;
        }
        let prefix = self.prefix.take();
        let prefixed = prefix.is_some();
        let key = if prefixed {
            Some(bytes)
        } else {
            bytes.strip_prefix(b"\x02")
        };
        if let Some(key) = key {
            if matches!(
                key,
                b"o" | b";"
                    | b"%"
                    | b"\""
                    | b"n"
                    | b"p"
                    | b"l"
                    | [b'0'..=b'9']
                    | b"\x1b[A"
                    | b"\x1b[B"
                    | b"\x1b[C"
                    | b"\x1b[D"
            ) {
                if let Some(id) = prefix.or(active.map(|a| a.0)) {
                    self.switching = Some((id, Instant::now()));
                    return;
                }
            }
        }
        self.sequence += 1;
        if let Some((id, alt)) = active.filter(|_| !prefixed && !bytes.contains(&2)) {
            if self.panes.len() < 128 || self.panes.contains_key(&id) {
                let state = self.panes.entry(id).or_default();
                state.0 = self.sequence;
                if !alt {
                    state.1 = !matches!(bytes.last(), Some(b'\n' | b'\r' | 3 | 21));
                }
                return;
            }
        }
        // Unattributable typing (copy/sync, redraw, unknown binding)
        // invalidates all older pending input, including parked panes.
        self.unknown = self.sequence;
        self.panes.clear();
    }

    // Reserve input before waiting for a remote acknowledgment. Competing
    // actions planned against the same snapshot must recheck their generation.
    pub(super) fn reserve(&mut self, id: u64) -> u64 {
        self.sequence += 1;
        self.panes.entry(id).or_default().0 = self.sequence;
        self.sequence
    }
    pub(super) fn empty(&self, id: u64) -> bool {
        self.panes.get(&id).map_or(self.unknown == 0, |s| !s.1)
    }
    pub(super) fn generation(&self, id: u64) -> u64 {
        self.panes.get(&id).map_or(self.unknown, |s| s.0)
    }
}

impl crate::Pane {
    pub(crate) fn track_tmux_input(&self, bytes: &[u8]) {
        if self.tmux_key.is_none() {
            return;
        }
        let active = self
            .terminal
            .try_lock()
            .ok()
            .and_then(|t| screen::inner(&t))
            .map(|s| (s.id, s.alt));
        self.tmux_inputs.lock().unwrap().feed(active, bytes);
    }
    pub(crate) fn rook_generation(&self) -> u64 {
        interactive::tmux_id(self).map_or_else(
            || self.command_capture.generation(),
            |id| self.tmux_inputs.lock().unwrap().generation(id),
        )
    }
    pub(super) fn rook_empty(&self) -> bool {
        if let Some(id) = interactive::tmux_id(self) {
            let input = self.tmux_inputs.lock().unwrap();
            return input.empty(id);
        }
        self.command_capture.current_input().is_empty()
    }
    pub(super) fn tmux_ready(&self, id: u64) -> bool {
        let mut input = self.tmux_inputs.lock().unwrap();
        if input.prefix.is_some() {
            return false;
        }
        if let Some((old, when)) = input.switching {
            if old == id && when.elapsed() < Duration::from_millis(500) {
                return false;
            }
            input.switching = None;
        }
        true
    }
}

impl Panel {
    // Let already launched commands and model calls run. The next terminal
    // step requires the original pane, stable after the screen redraw.
    pub(super) fn defer_tmux(&mut self, p: Option<&crate::Pane>) -> bool {
        let Some((id, p)) = self.tmux_id.zip(p).filter(|(_, p)| {
            self.project.is_none()
                && (self.auto_pending || self.watching())
                && p.tmux_key.is_some()
                && p.alive.load(Ordering::Relaxed)
        }) else {
            self.tmux_wait = None;
            return false;
        };
        if !interactive::same_target(p, Some(id)) {
            let (since, ready) = self.tmux_wait.get_or_insert((Instant::now(), None));
            *ready = None;
            if since.elapsed() >= Duration::from_secs(self.budget.minutes * 60)
                || self
                    .watch
                    .as_ref()
                    .is_some_and(|w| w.remaining(self.controls.as_ref()).is_zero())
            {
                self.pause_task("Лимит ожидания панели tmux исчерпан. Проверьте исходную панель.");
            }
            return true;
        }
        if let Some((_, ready)) = &mut self.tmux_wait {
            if ready.get_or_insert_with(Instant::now).elapsed() < Duration::from_millis(350) {
                return true;
            }
            self.tmux_wait = None;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_a_navigation_key_can_preserve_both_generations() {
        let mut keys = Inputs::default();
        keys.feed(Some((7, false)), b"make\r");
        keys.feed(Some((7, false)), b"\x02");
        keys.feed(None, b"o");
        keys.feed(Some((8, false)), b"hello");
        assert_eq!(keys.generation(7), 1);
        assert!(keys.panes[&8].1);
        keys.feed(Some((8, false)), b"\x02o");
        assert_eq!(keys.generation(8), 2);
        keys.feed(Some((7, false)), b"x");
        assert_eq!(keys.generation(7), 3);
        keys.feed(Some((7, false)), b"\x02oextra");
        assert_eq!(keys.generation(7), 4);
        assert_eq!(keys.generation(8), 4);
        keys.feed(None, b"\r");
        assert_eq!(keys.generation(7), 5);
    }

    #[test]
    fn parked_auto_waits_for_stable_original_and_respects_cancellation() {
        let mut p = crate::tests::test_pane("ssh");
        p.tmux_key = Some("test".into());
        let paint = |status: &str| {
            let mut t = p.terminal.lock().unwrap();
            t.resize(rterm_core::Size { cols: 48, rows: 6 });
            t.advance(format!("\x1b[?1049h\x1b[2J\x1b[Hhost$ \x1b[6;1H {status} 48x5+0+0/48x5  ·  bash  ·  work\x1b[1;7H").as_bytes());
        };
        let mut panel = Panel {
            tmux_id: Some(7),
            uid: p.uid,
            proposal: Some("pwd".into()),
            auto_pending: true,
            policy: Policy::Free,
            ..Default::default()
        };
        for status in ["keys %7", "tty %8", "copy %7", "sync %7"] {
            paint(status);
            assert!(panel.defer_tmux(Some(&p)));
            assert!(panel.auto_pending && panel.pending_decision());
        }
        paint("tty %7");
        assert!(panel.defer_tmux(Some(&p)));
        panel.tmux_wait.as_mut().unwrap().1 = Some(Instant::now() - Duration::from_secs(1));
        assert!(!panel.defer_tmux(Some(&p)));
        assert!(panel.auto_pending && !panel.pending_decision());
        paint("tty %8");
        assert!(panel.defer_tmux(Some(&p)));
        panel.cancel_request();
        paint("tty %7");
        assert!(!panel.defer_tmux(Some(&p)));
        assert!(!panel.auto_pending && panel.proposal.is_none());
    }
}
