use super::*;

#[test]
#[ignore = "run tests/rook_editor.py"]
fn ssh_editor_multiline() {
    for (app, cmd) in [("Vim", "vim -Nu NONE -n"), ("nano", "nano -I")] {
        let mut ssh = Command::new(std::env::var_os("RTERM_TEST_ENDPOINT").unwrap())
            .args([
                "-tt",
                "fixture.invalid",
                &format!("stty cols 80 rows 24; export LANG=C.UTF-8; exec {cmd} /tmp/{app}.txt"),
            ])
            .env("TERM", "xterm-256color")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut writer = ssh.stdin.take().unwrap();
        let mut reader = ssh.stdout.take().unwrap();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let mut buf = [0; 4096];
            while let Ok(n) = reader.read(&mut buf) {
                if n == 0 || tx.send(buf[..n].to_vec()).is_err() {
                    break;
                }
            }
        });
        let pane = crate::tests::test_pane("ssh");
        pane.terminal
            .lock()
            .unwrap()
            .resize(rterm_core::Size { cols: 80, rows: 24 });
        let drain = |first| {
            let mut timeout = if first { 5000 } else { 30 };
            while let Ok(bytes) = rx.recv_timeout(Duration::from_millis(timeout)) {
                pane.terminal.lock().unwrap().advance(&bytes);
                pane.last_output_ms.fetch_add(1, Ordering::Relaxed);
                timeout = if first { 250 } else { 30 };
            }
        };
        drain(true);
        assert_eq!(
            detect(&pane).as_deref(),
            Some(app),
            "{:?}",
            live_text(&pane)
        );
        assert!(screen::read(&pane, 0).unwrap().bracketed_paste);
        let mut panel = Panel {
            uid: pane.uid,
            policy: Policy::Autonomous,
            application: Some(app.into()),
            sent: "EDITOR_CHECK".into(),
            share_screen: true,
            verify_output: true,
            ..Default::default()
        };
        panel.begin_controls(&pane, None, Policy::Autonomous);
        let start = Instant::now();
        let mut sent = false;
        while panel.controls.is_some() {
            panel.poll();
            if panel.auto_pending {
                assert!(!sent);
                assert!(panel.accepts_input((&pane).into(), Delivery::Automatic));
                let action = panel.interaction.as_ref().unwrap();
                assert!(action.bytes.windows(6).any(|s| s == b"\x1b[200~"));
                writer.write_all(&action.bytes).unwrap();
                panel.input_sent();
                sent = true;
            }
            drain(false);
            panel.observe_control_target(Some((&pane).into()), false, None);
            assert!(
                start.elapsed() < Duration::from_secs(12),
                "{app} {:?} {:?}",
                panel.answer,
                live_text(&pane)
            );
        }
        assert!(
            sent && panel.answer == "CHECKED",
            "{app} {} {:?}",
            panel.answer,
            live_text(&pane)
        );
        assert!(panel.history[0].observation.contains("Текст виден"));
        // Test harness, not the model, saves to a disposable path for a byte comparison.
        if app == "Vim" {
            writer.write_all(b":wq\r").unwrap();
        } else {
            writer.write_all(b"\x0f").unwrap();
            drain(true);
            let dialog = live_text(&pane).unwrap();
            assert_eq!(
                actions::editor_state(app, &dialog),
                Some("dialog"),
                "{dialog}"
            );
            assert!(actions::type_text(app, &dialog, "bad", true).is_err());
            writer.write_all(b"\r\x18").unwrap();
        }
        let deadline = Instant::now() + Duration::from_secs(5);
        while ssh.try_wait().unwrap().is_none() {
            if Instant::now() > deadline {
                let _ = ssh.kill();
                panic!("{app} did not exit");
            }
            std::thread::sleep(Duration::from_millis(25));
        }
        assert!(ssh.wait().unwrap().success());
    }
}
