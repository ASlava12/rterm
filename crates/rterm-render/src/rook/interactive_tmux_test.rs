use super::*;

// Real tmux redraws sent by OpenSSH with the same status format as the profile.
#[test]
#[ignore = "run tests/ssh_tmux.py"]
fn ssh_tmux_background_result() {
    for shell in ["sh", "bash", "zsh"] {
        background_result(shell, false);
    }
}

#[test]
#[ignore = "run tests/rook_tmux.py"]
fn pinned_background_vim() {
    background_result("sh", true);
}

fn background_result(shell: &str, hidden: bool) {
    let ssh = std::env::var(if hidden {
        "RTERM_TEST_ENDPOINT"
    } else {
        "RTERM_MUX_TEST"
    })
    .unwrap();
    let name = format!("background-{shell}");
    let route = bridge::TmuxRoute::new(&ssh, &["fixture.invalid".into()], &name).unwrap();
    let mut primary=r#"stty cols 100 rows 32; export LANG=C.UTF-8; exec tmux -L rterm-SOCKET -f /dev/null new-session -s SOCKET \; split-window -hd \; set-option -g status-interval 1 \; set-option -g 'status-format[0]' ' #{?client_prefix,keys,#{?alternate_on,app,tty}} #{pane_id} #{pane_width}x#{pane_height}+#{pane_left}+#{pane_top}/#{window_width}x#{window_height}  ·  #{pane_current_command}  ·  work'"#.replace("SOCKET",&name);
    if hidden {
        // Force both receipts across physical row boundaries. The other
        // split is wide and keeps streaming while verification runs.
        primary = primary.replace("split-window -hd", "split-window -hd -l 80");
    }
    route.bind(&mut primary);
    let mut child = Command::new(ssh)
        .env("TERM", "xterm-256color")
        .args(["-tt", "fixture.invalid", &primary])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut p = crate::tests::test_pane("ssh");
    p.tmux_key = Some("work".into());
    p.tmux_route = Some(route);
    p.terminal.lock().unwrap().resize(rterm_core::Size {
        cols: 100,
        rows: 32,
    });
    let mut out = child.stdout.take().unwrap();
    let mut stdin = child.stdin.take().unwrap();
    let term = p.terminal.clone();
    let output = p.last_output_ms.clone();
    std::thread::spawn(move || {
        let mut buf = [0; 8192];
        while let Ok(n) = out.read(&mut buf) {
            if n == 0 {
                break;
            }
            term.lock().unwrap().advance(&buf[..n]);
            output.fetch_add(1, Ordering::Relaxed);
        }
    });
    let mut send = |bytes: &[u8]| {
        p.send_input(bytes);
        stdin.write_all(bytes).unwrap();
    };
    let wait = |id, needle: &str| {
        let start = Instant::now();
        loop {
            let text = live_text(&p).unwrap_or_default();
            if tmux_id(&p) == Some(id) && text.contains(needle) {
                return text;
            }
            assert!(
                start.elapsed() < Duration::from_secs(8),
                "did not reach %{id} {needle}: {text:?}"
            );
            std::thread::sleep(Duration::from_millis(30));
        }
    };
    wait(0, "#");
    if hidden {
        assert_eq!(screen::read(&p, 0).unwrap().physical_width, Some(19));
        for expanded in [false, true] {
            let cmd = "cat /tmp/build.log /tmp/missing";
            let before = wait(0, "#");
            let (bytes, tag) = receipt::Receipt::prepare(cmd, Delivery::Automatic, &before, true);
            let mut session = controls::Session::default();
            session.goal = if expanded {
                "ACTIVE_EXPANDED"
            } else {
                "ACTIVE_VISIBLE"
            }
            .into();
            session.policy = Policy::Autonomous;
            session.tmux_id = Some(0);
            let mut active = Panel {
                uid: p.uid,
                tmux_id: Some(0),
                policy: session.policy,
                report_status: true,
                share_screen: true,
                verify_output: true,
                share_errors: expanded,
                controls: Some(session),
                proposal: Some(cmd.into()),
                answer: cmd.into(),
                sent: "diagnose".into(),
                ..Default::default()
            };
            let start = Instant::now();
            send(&bytes);
            active.command_sent(Delivery::Automatic, before, p.rook_generation(), tag, start);
            while active.controls.is_some() {
                active.poll();
                active.observe_pane(Some(&p), false, None);
                assert!(
                    start.elapsed() < Duration::from_secs(12),
                    "{:?} {:?}",
                    active.activity.entries,
                    live_text(&p)
                );
                std::thread::sleep(Duration::from_millis(30));
            }
            assert!(active.answer.ends_with("DIAGNOSED"), "{}", active.answer);
            let log = &active.history[0].output.as_ref().unwrap().text;
            assert_eq!(log.contains("EARLY_FAILURE"), expanded);
            assert_eq!(log.contains("PRIVATE_NEIGHBOUR"), expanded);
        }
    }
    if shell != "sh" {
        send(format!("exec env PS1='READY# ' {shell} -i\r").as_bytes());
        wait(0, "READY#");
    }
    let before = if hidden {
        wait(0, "#")
    } else {
        let hook = shell::setup_command(&format!("/shell {shell}"), true).unwrap();
        send(format!("{hook}\r").as_bytes());
        wait(0, ":0]")
    };
    let cmd = if hidden {
        "sleep 1"
    } else {
        "sleep 1; (exit 37)"
    };
    let (bytes, tag) = receipt::Receipt::prepare(cmd, Delivery::Automatic, &before, hidden);
    assert_eq!(tag.is_some(), hidden);
    send(&bytes);
    let mut panel = Panel {
        uid: p.uid,
        tmux_id: Some(0),
        report_status: hidden,
        sent: "check".into(),
        answer: cmd.into(),
        ..Default::default()
    };
    panel.finish_turn("sent");
    let generation = p.rook_generation();
    panel.history[0].waiting = Some(generation);
    panel.watch = Some(Watch::new(generation, 0, Instant::now(), before, 15));
    panel.watch.as_mut().unwrap().receipt = tag;
    send(b"\x02");
    assert!(panel.defer_tmux(Some(&p)));
    assert!(panel.follows(ready_tmux(&p)));
    send(b"o");
    wait(1, "#");
    assert!(!panel.follows(ready_tmux(&p)));
    assert!(!same_target(&p, panel.tmux_id));
    send(b"echo OTHER; (exit 9)\r");
    wait(1, "OTHER");
    send(b"while :; do echo OTHER; sleep 0.1; done\r");
    assert!(panel.defer_tmux(Some(&p)));
    assert!(panel.watching() && panel.pending_decision());
    assert_eq!(panel.history[0].exit, None);
    if hidden {
        let mut session = controls::Session::default();
        session.goal = "PIN_VIM Open Vim and type фоновая заметка".into();
        session.policy = Policy::Free;
        panel.share_screen = true;
        panel.verify_output = true;
        panel.share_errors = true;
        session.tmux_id = Some(0);
        session.run.started = Some(Instant::now());
        session.steps.push(cmd.into());
        panel.policy = Policy::Free;
        panel.controls = Some(session);
        let start = Instant::now();
        while panel.controls.is_some() {
            panel.poll();
            panel.drive_hidden(&p, false, None);
            assert!(!panel.bridge_failed, "bridge failed");
            assert!(
                start.elapsed() < Duration::from_secs(22),
                "{} {:?} {:?}",
                panel.answer,
                panel.proposal,
                panel.activity.entries
            );
            std::thread::sleep(Duration::from_millis(30));
        }
        assert_eq!(panel.answer, "VERIFIED");
        assert_eq!(tmux_id(&p), Some(1));
        assert_eq!(panel.history[0].exit, Some((0, None)));
        assert_eq!(panel.history[1].answer, "test -d /");
        assert_eq!(panel.history[1].exit, Some((0, None)));
        assert_eq!(panel.history[2].exit, Some((1, None)));
        let log = &panel.history[2].output.as_ref().unwrap().text;
        assert!(
            log.starts_with("error: EARLY_FAILURE\nPRIVATE_NEIGHBOUR"),
            "{log}"
        );
        assert!(!log.contains("OTHER") && !log.contains("[rt") && !log.contains("test -d"));
        assert_eq!(panel.history[3].answer, "vim");
        assert!(panel.history[4].answer.contains("фоновая заметка"));
        assert!(bridge::Navigation::start(&p, 0, 1, None).is_none());
        let mut review = Panel {
            visible: true,
            tmux_id: Some(0),
            report_status: hidden,
            viewed_from: Some(1),
            question: "черновик".into(),
            navigation: Some(bridge::Navigation::start(&p, 1, 0, None).unwrap()),
            ..Default::default()
        };
        while review.navigating() {
            assert!(review.follows(ready_tmux(&p)));
            review.poll_navigation();
            std::thread::sleep(Duration::from_millis(30));
        }
        assert!(!review.navigation_failed);
        assert!(same_target(&p, Some(0)));
        assert_eq!(review.question, "черновик");
        assert!(!review.share_screen);
        wait(0, "фоновая заметка");
    } else {
        std::thread::sleep(Duration::from_millis(1200));
        send(b"\x02o");
        let after = wait(0, ":37]");
        assert!(panel.follows(ready_tmux(&p)));
        assert!(!after.contains("OTHER"));
        assert_eq!(p.rook_generation(), generation);
        let start = Instant::now();
        let stamp = p.last_output_ms.load(Ordering::Relaxed);
        while panel.watching() {
            if !panel.defer_tmux(Some(&p)) {
                panel.observe_pane(Some(&p), false, None);
            }
            assert!(start.elapsed() < Duration::from_secs(4), "{after}");
            std::thread::sleep(Duration::from_millis(40));
        }
        assert_eq!(panel.history[0].exit, Some((37, None)));
        assert!(!panel.pending_decision());
        assert!(p.last_output_ms.load(Ordering::Relaxed) > stamp + 2);
    }
    drop(stdin);
    let _ = child.kill();
    let _ = child.wait();
}
