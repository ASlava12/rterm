//! Only a configured SSH destination and a literal session name cross
//! restarts. Session cache contents are never interpreted as arguments.
use anyhow::{ensure, Result};
use rterm_config::ProfileConfig;

pub(super) fn key(p: &ProfileConfig) -> Option<String> {
    let name = p.ssh_tmux.as_ref()?;
    serde_json::to_string(&(&p.name, &p.program, &p.args, name)).ok()
}

pub(super) fn command(p: &ProfileConfig, attach_only: bool) -> Result<Vec<String>> {
    ensure!(
        matches!(
            p.program.as_deref(),
            Some("ssh" | "/usr/bin/ssh" | "ssh.exe")
        ),
        "ssh_tmux requires ssh"
    );
    let name = p.ssh_tmux.as_deref().unwrap_or_default();
    ensure!(
        !name.is_empty()
            && name.len() <= 64
            && !name.starts_with('-')
            && name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-')),
        "invalid ssh_tmux session name"
    );
    let dest = match p.args.as_slice() {
        [dest] => dest,
        [flag, port, dest]
            if flag == "-p"
                && port.bytes().all(|b| b.is_ascii_digit())
                && port.parse::<u16>().is_ok_and(|v| v > 0) =>
        {
            dest
        }
        _ => anyhow::bail!("ssh_tmux expects [user@host] or [-p, port, user@host]"),
    };
    ensure!(
        !dest.is_empty()
            && !dest.starts_with('-')
            && dest
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || b"._-@:%[]".contains(&c)),
        "invalid SSH destination"
    );
    let mut args = vec!["-tt".into()];
    args.extend_from_slice(&p.args);
    let operation = if attach_only {
        format!("attach-session -t '={name}'")
    } else {
        format!("new-session -A -s {name}")
    };
    // An isolated server leaves existing user sessions and their status lines alone.
    // The final physical row lets Rook distinguish tmux's outer alternate
    // screen from the editor actually using the inner alternate screen.
    let mode = "#{?client_prefix,keys,#{?pane_in_mode,copy,#{?synchronize-panes,sync,#{?alternate_on,app,tty}}}}";
    let geometry =
        "#{pane_width}x#{pane_height}+#{pane_left}+#{pane_top}/#{window_width}x#{window_height}";
    let status =
        format!(" {mode} #{{pane_id}} {geometry}  ·  #{{pane_current_command}}  ·  {name}");
    args.push(format!(r"exec tmux -L rterm-{name} -f /dev/null {operation} \; set-option -g status-interval 1 \; set-option -g 'status-format[0]' '{status}'"));
    Ok(args)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn profile() -> ProfileConfig {
        ProfileConfig {
            name: "ops".into(),
            program: Some("ssh".into()),
            args: vec!["fixture.invalid".into()],
            ssh_tmux: Some("work".into()),
            ..Default::default()
        }
    }
    #[test]
    fn only_a_literal_tmux_target_can_be_restored() {
        let mut p = profile();
        let original = key(&p);
        assert!(command(&p, false)
            .unwrap()
            .last()
            .unwrap()
            .contains("new-session -A"));
        assert!(command(&p, true)
            .unwrap()
            .last()
            .unwrap()
            .contains("attach-session -t '=work'"));
        p.args = vec!["-p".into(), "22".into(), "alice@host".into()];
        assert_ne!(original, key(&p));
        assert!(command(&p, true).is_ok());
        for value in ["x;echo", "a.b", "-opt", "a b", "a'b", "", "$(id)"] {
            p.ssh_tmux = Some(value.into());
            assert!(command(&p, false).is_err());
        }
        let mut p = profile();
        for arg in ["-V", "-oProxyCommand=x", "user@host cmd", ""] {
            p.args = vec![arg.into()];
            assert!(command(&p, true).is_err());
        }
        p.ssh_tmux = None;
        assert!(key(&p).is_none());
    }
}

#[cfg(test)]
mod integration {
    use crate::{Config, GuiSpawner, Pane, PaneSpawner};
    use std::{
        sync::Mutex,
        time::{Duration, Instant},
    };
    fn wait(p: &Pane, text: &str) {
        let start = Instant::now();
        loop {
            let screen = {
                let t = p.terminal.lock().unwrap();
                (0..t.size().rows)
                    .map(|row| {
                        t.visible_row(0, row)
                            .unwrap()
                            .iter()
                            .map(|c| c.ch)
                            .collect::<String>()
                            .trim_end()
                            .to_owned()
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            if screen.contains(text) {
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "Expected {text} in {screen}"
            );
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    fn isolated(p: &Pane, wanted: &str, excluded: &str) {
        let start = Instant::now();
        loop {
            let text = p.active_screen_text().unwrap_or_default();
            if text.contains(wanted) {
                assert!(!text.contains(excluded) && !text.contains("│"), "{text}");
                return;
            }
            assert!(
                start.elapsed() < Duration::from_secs(5),
                "missing {wanted} in {text}"
            );
            std::thread::sleep(Duration::from_millis(40));
        }
    }

    #[test]
    #[ignore = "run with tests/ssh_tmux.py"]
    fn ssh_tmux_restore_editor() {
        let wrapper = std::env::var("RTERM_MUX_TEST").unwrap();
        assert_eq!(
            std::env::split_paths(&std::env::var_os("PATH").unwrap())
                .next()
                .unwrap()
                .join("ssh"),
            std::path::PathBuf::from(&wrapper)
        );
        let config = Config::from_toml_str(
            r#"
[[profiles]]
name="lab"
program="ssh"
args=["fixture.invalid"]
ssh_tmux="work"
"#,
        )
        .unwrap();
        let spawner = GuiSpawner {
            config,
            active_profile: None,
            history: None,
            waker: Mutex::new(None),
        };
        let p = spawner.spawn_pane_with_profile(None, "lab").unwrap();
        wait(&p, "tty %0");
        p.io.write_input(b"echo LEFT_ONLY\r");
        wait(&p, "LEFT_ONLY");
        p.io.write_input(b"\x02%");
        wait(&p, "tty %1 49x31+51+0/100x31");
        p.io.write_input(b"echo RIGHT_ONLY\r");
        wait(&p, "RIGHT_ONLY");
        isolated(&p, "RIGHT_ONLY", "LEFT_ONLY");
        let sync = |mode: &str| {
            assert!(std::process::Command::new(&wrapper)
                .args([
                    "fixture.invalid",
                    "tmux",
                    "-L",
                    "rterm-work",
                    "setw",
                    "synchronize-panes",
                    mode
                ])
                .status()
                .unwrap()
                .success());
        };
        sync("on");
        wait(&p, "sync %1");
        assert!(p.active_screen_text().is_none());
        sync("off");
        wait(&p, "tty %1");
        p.io.write_input(b"\x02o");
        wait(&p, "tty %0 50x31+0+0/100x31");
        isolated(&p, "LEFT_ONLY", "RIGHT_ONLY");
        p.io.write_input(b"\x02o");
        wait(&p, "tty %1");
        p.io.write_input(b"exit\r");
        wait(&p, "tty %0 100x31+0+0/100x31");
        p.io.write_input(b"\x02\"");
        wait(&p, "tty %2 100x15+0+16/100x31");
        p.io.write_input(b"echo BOTTOM_ONLY\r");
        isolated(&p, "BOTTOM_ONLY", "LEFT_ONLY");
        p.io.write_input(b"exit\r");
        wait(&p, "tty %0 100x31+0+0/100x31");
        p.io.write_input(b"vim -Nu NONE /srv/test/notes\r");
        wait(&p, "app %0 100x31+0+0/100x31  ·  vim");
        p.io.write_input(b"ibefore");
        wait(&p, "before");
        let serialized = format!(
            "[[tab]]\ntmux_key = {}\n",
            toml::Value::String(p.tmux_key.clone().unwrap())
        );
        let (tabs, _) = crate::parse_session(&serialized).unwrap();
        let key = tabs[0].tmux_key.clone().unwrap();
        drop(p);
        std::thread::sleep(Duration::from_millis(500));
        assert!(spawner
            .restore_tmux(&key.replace("fixture.invalid", "changed.invalid"))
            .is_err());
        let p = spawner.restore_tmux(&key).unwrap();
        wait(&p, "before");
        wait(&p, "app %0 100x31+0+0/100x31  ·  vim");
        p.io.write_input(b"-after\x1b:wq\r");
        wait(&p, "tty %0");
        p.io.write_input(b"exit\r");
        let wait_exit = |pane: &Pane| {
            let start = Instant::now();
            while pane.alive.load(std::sync::atomic::Ordering::Relaxed) {
                assert!(
                    start.elapsed() < Duration::from_secs(8),
                    "unexpected active session"
                );
                std::thread::sleep(Duration::from_millis(40));
            }
        };
        wait_exit(&p);
        // Reconnecting after an explicit remote exit must never silently
        // place the user or a pending task in a fresh shell.
        wait_exit(&spawner.restore_tmux(&key).unwrap());
    }
}
