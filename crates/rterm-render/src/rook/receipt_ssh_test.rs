use super::*;

// Real interactive SSH, no prompt hooks. Keep the PTY open while the
// observer runs to detect accidental changes to the shell's next $?.
#[test]
#[ignore = "run tests/rook_receipt.py"]
fn ssh_one_command_status() {
    for shell in ["sh -i", "bash --noprofile --norc -i", "zsh -f -i"] {
        let ssh = std::env::var("RTERM_TEST_ENDPOINT").unwrap();
        let mut child = Command::new(ssh)
            .env("TERM", "xterm-256color")
            .args([
                "-tt",
                "fixture.invalid",
                &format!(
                    "stty cols 100 rows 24; export PS1='fixture# ' LANG=C.UTF-8; exec {shell}"
                ),
            ])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let (send, recv) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = stdout.read(&mut buf) {
                if n == 0 || send.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let pane = crate::tests::test_pane("ssh");
        pane.terminal.lock().unwrap().resize(rterm_core::Size {
            cols: 100,
            rows: 24,
        });
        let read = |prior: &str| {
            let start = Instant::now();
            loop {
                let b = recv
                    .recv_timeout(Duration::from_secs(5))
                    .unwrap_or_else(|_| panic!("{shell}: {:?}", live_text(&pane)));
                let mut t = pane.terminal.lock().unwrap();
                for chunk in b.chunks(3) {
                    t.advance(chunk);
                }
                assert!(t.take_command_finishes().is_empty());
                drop(t);
                let text = live_text(&pane).unwrap();
                if text.trim_end() != prior.trim_end() && text.trim_end().ends_with("fixture#") {
                    return text;
                }
                assert!(start.elapsed() < Duration::from_secs(8), "{shell} {text}");
            }
        };
        let mut before = read("");
        for (cmd, expected, visible) in [
            ("false", 1, ""),
            ("true", 0, ""),
            ("kubectl get pods -A", 127, "kubectl"),
            ("test -d /missing-rterm", 1, ""),
            ("echo hello", 0, "hello\n"),
            ("cat /tmp/build.log /tmp/missing-local", 1, "line 80"),
            ("cat /tmp/build.log /tmp/missing-shared", 1, "line 80"),
        ] {
            let (bytes, tag) = receipt::Receipt::prepare(cmd, Delivery::Automatic, &before, true);
            let mut panel = Panel {
                uid: pane.uid,
                answer: cmd.into(),
                proposal: Some(cmd.into()),
                ..Default::default()
            };
            let long = cmd.starts_with("cat ");
            let expanded = cmd.ends_with("-shared");
            let verify = long || matches!(cmd, "true" | "false" | "kubectl get pods -A");
            if verify {
                let mut session = controls::Session::default();
                session.policy = Policy::Autonomous;
                panel.share_screen = long;
                panel.verify_output = long;
                panel.share_errors = expanded;
                session.temporary = !long;
                session.goal = "CHECK_SILENT".into();
                panel.policy = session.policy;
                panel.controls = Some(session);
            }
            stdin.write_all(&bytes).unwrap();
            let text = read(&before);
            panel.command_sent(
                Delivery::Automatic,
                before,
                pane.rook_generation(),
                tag,
                Instant::now(),
            );
            let watch = panel.watch.as_mut().unwrap();
            watch.changed = Instant::now() - Duration::from_secs(1);
            let (code, output, clipped) = watch
                .receipt
                .as_ref()
                .unwrap()
                .parse_pane(&text, None)
                .unwrap_or_else(|| panic!("{shell}: {text}"));
            assert_eq!(code, expected);
            assert_eq!(clipped, long);
            if expected == 127 || long {
                assert!(
                    output.contains(visible) && !output.contains("printf"),
                    "{output}"
                );
            } else {
                assert_eq!(output, visible);
            }
            panel.observe_pane(Some(&pane), false, None);
            assert!(!panel.watching(), "{shell}: {text}");
            assert_eq!(panel.history.back().unwrap().exit, Some((expected, None)));
            if verify {
                let result = panel
                    .controls
                    .as_ref()
                    .unwrap()
                    .last_result
                    .as_ref()
                    .unwrap();
                let output = panel.history.back().unwrap().output.as_ref();
                if long {
                    let captured = &output.unwrap().text;
                    assert!(
                        captured.starts_with("error: ROOT_CAUSE\nPRIVATE_NEIGHBOUR\n"),
                        "{shell}: {captured}"
                    );
                    assert!(captured.contains("line 80") && captured.contains("missing-"));
                    assert!(!captured.contains("printf") && !captured.contains("[rt"));
                    assert_eq!(result.get("diagnosticLines").is_some(), expanded);
                } else if expected == 127 {
                    assert!(output.unwrap().text.contains("kubectl"));
                } else {
                    assert_eq!(result["visibleOutput"], "");
                    assert!(output.is_none());
                }
                assert_eq!(result["exitCode"], expected);
                let start = Instant::now();
                while panel.job.is_some() {
                    assert!(start.elapsed() < Duration::from_secs(10));
                    panel.poll();
                    std::thread::sleep(Duration::from_millis(10));
                }
                assert!(panel.answer.ends_with("CHECKED"), "{}", panel.answer);
                assert_eq!(panel.task_access(), long);
                assert_eq!(panel.answer.contains("Диагностика"), expected != 0);
            }
            stdin.write_all(b"echo CHECK=$?\r").unwrap();
            before = read(&text);
            assert!(
                before
                    .trim_end()
                    .lines()
                    .rev()
                    .nth(1)
                    .is_some_and(|s| s == format!("CHECK={expected}")),
                "{shell}: {before}"
            );
        }
        stdin.write_all(b"exit 0\r").unwrap();
        drop(stdin);
        assert!(child.wait().unwrap().success());
    }
}
