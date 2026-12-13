//! Optional session-only integration. These are fixed local snippets, never
//! model output. Use the same command checker and pane guards as Assist.
use super::*;

pub(super) fn hook(request: &str) -> Option<&'static str> {
    let snippet = match request.trim() {
        "/shell sh" => include_str!("enable.sh"),
        "/shell bash" => include_str!("enable.bash"),
        "/shell zsh" => include_str!("enable.zsh"),
        _ => return None,
    };
    Some(snippet.trim_end())
}

pub(super) fn visible_hook(request: &str, managed: bool) -> bool {
    request.trim() == "/shell sh" || managed && hook(request).is_some()
}

pub(super) fn setup_command(request: &str, managed: bool) -> Option<&'static str> {
    if !managed {
        return hook(request);
    }
    // Outer OSC 133 has no tmux pane ID. Keep the PID and return code
    // inside the pane itself. %? is Zsh's native prompt expansion.
    match request.trim() {
        "/shell bash" => Some(include_str!("tmux.bash").trim_end()),
        "/shell zsh" => Some(include_str!("tmux.zsh").trim_end()),
        _ => hook(request),
    }
}

// ash and dash expand $$ and $? in PS1 without a command substitution.
// Only accept a complete trailing tag. Never scan earlier output for status.
pub(super) fn prompt_status(line: &str) -> Option<(u32, i32)> {
    let (_, tag) = line.trim_end().strip_suffix(']')?.rsplit_once("[rt:")?;
    let (pid, code) = tag.split_once(':')?;
    if !pid.bytes().chain(code.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pid = pid.parse::<u32>().ok()?;
    (pid != 0).then_some((pid, code.parse::<u8>().ok()?.into()))
}

impl Panel {
    pub(super) fn setup_shell(&mut self, wake: Option<crate::Waker>) {
        self.begin_turn();
        let Some(cmd) = setup_command(&self.sent, self.tmux_id.is_some()) else {
            self.answer="Выберите оболочку текущей панели — `/shell bash`, `/shell zsh` или `/shell sh` (видимый код выхода в приглашении ash/dash). Интеграция действует до выхода из оболочки. Если уже получаете коды выхода, подключать её не нужно.".into();
            return;
        };
        if self.policy == Policy::ReadOnly || self.application.is_some() {
            self.answer =
                "Для подключения откройте командную строку и выберите режим с правом ввода.".into();
            return;
        }
        self.activity
            .push("Подключаю метки команд до выхода из оболочки");
        self.start_job(wake, move |cancel| {
            check(Policy::Assist, cmd, false, cancel)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_fixed_one_line_hooks_are_available() {
        for name in ["/shell bash", "/shell zsh", "/shell sh"] {
            let command = hook(name).unwrap();
            if name == "/shell sh" {
                assert!(command.contains("[rt:$$:$?]"));
            } else {
                assert!(command.contains("133;C") && command.contains("133;D;%d"));
            }
            assert!(!command.chars().any(char::is_control));
            let mut panel = Panel {
                question: name.into(),
                policy: Policy::ReadOnly,
                ..Default::default()
            };
            panel.setup_shell(None);
            assert!(panel.job.is_none() && panel.proposal.is_none());
        }
        assert!(hook("/shell bash; echo extra").is_none());
    }
}
