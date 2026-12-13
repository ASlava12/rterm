//! Line-oriented programs that share the shell's primary screen.
use super::truncate_screen;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum State {
    Ready,
    Continuation,
    Editing,
}

pub(super) struct Prompt {
    pub app: &'static str,
    pub state: State,
}

pub(super) fn program(name: &str) -> Option<&'static str> {
    Some(match name {
        "python" | "python3" | "Python" | "pypy3" => "Python",
        "node" | "nodejs" | "Node.js" => "Node.js",
        "sqlite3" | "SQLite" => "SQLite",
        "mysql" | "mariadb" | "MySQL" => "MySQL",
        "psql" => "psql",
        "lua" | "lua5.4" | "lua5.3" | "Lua" => "Lua",
        "REPL" => "REPL",
        _ => return None,
    })
}

pub(super) fn detect(screen: &str, hint: &str) -> Option<Prompt> {
    use State::*;
    let line = screen.trim_end().lines().next_back()?.trim_start();
    let known = program(hint);
    let shown = |prefix: &str| {
        screen
            .lines()
            .rev()
            .take(80)
            .any(|l| l.trim_start().starts_with(prefix))
    };
    let python = known == Some("Python") || shown("Python 3.") || shown("Python 2.");
    let (app, token, state) = if line.starts_with(">>>") {
        (if python { "Python" } else { "REPL" }, ">>>", Ready)
    } else if line.starts_with("sqlite>") {
        ("SQLite", "sqlite>", Ready)
    } else if line
        .strip_prefix("SQLite-")
        .and_then(|s| s.split_once(' '))
        .is_some_and(|(version, _)| {
            version.contains('.') && version.bytes().all(|b| b.is_ascii_digit() || b == b'.')
        })
    {
        let (prefix, _) = line.split_once("->")?;
        ("SQLite", &line[..prefix.len() + 2], Ready)
    } else if (known == Some("SQLite") || shown("SQLite-"))
        && line.split_once("->").is_some_and(|(prefix, _)| {
            prefix.ends_with(';')
                && prefix.len() < 24
                && prefix
                    .chars()
                    .all(|c| matches!(c, ')' | ';' | ']' | '\'' | '"' | '`'))
        })
    {
        ("SQLite", line.split_whitespace().next()?, Continuation)
    } else if line.starts_with("mysql>") {
        ("MySQL", "mysql>", Ready)
    } else if line.starts_with("...>") && (known == Some("SQLite") || shown("sqlite>")) {
        ("SQLite", "...>", Continuation)
    } else if line.starts_with("->") && (known == Some("MySQL") || shown("mysql>")) {
        ("MySQL", "->", Continuation)
    } else if line.starts_with("...") && (python || shown(">>> ") || known == Some("REPL")) {
        (if python { "Python" } else { "REPL" }, "...", Continuation)
    } else if (known == Some("Node.js") || shown("Welcome to Node.js "))
        && (line.starts_with('>') || line.starts_with("..."))
    {
        if line.starts_with("...") {
            ("Node.js", "...", Continuation)
        } else {
            ("Node.js", ">", Ready)
        }
    } else if (known == Some("Lua") || shown("Lua 5.")) && line.starts_with('>') {
        if line.starts_with(">>") {
            ("Lua", ">>", Continuation)
        } else {
            ("Lua", ">", Ready)
        }
    } else if known == Some("psql") || shown("psql (") {
        let prompt = line.split_whitespace().next()?;
        let prefix = prompt.strip_suffix(['#', '>'])?;
        let state = match prefix.chars().next_back()? {
            '=' => Ready,
            '-' | '(' | '\'' | '"' | '$' | '*' => Continuation,
            _ => return None,
        };
        ("psql", prompt, state)
    } else {
        return None;
    };
    let tail = line.strip_prefix(token)?;
    if !tail.is_empty() && !tail.starts_with(char::is_whitespace) {
        return None;
    }
    Some(Prompt {
        app,
        state: if tail.trim().is_empty() {
            state
        } else {
            Editing
        },
    })
}

pub(super) fn exit(app: &str, screen: &str) -> bool {
    matches!(
        app,
        "Python" | "SQLite" | "Node.js" | "MySQL" | "psql" | "Lua"
    ) && detect(screen, app).is_some_and(|p| p.app == app && p.state == State::Ready)
}

// For a one-line submission the echoed input and final prompt are not proof.
// If scrolling or a redraw hid the echo, leave the result unverified.
pub(super) fn result(app: &str, before: &str, screen: &str, input: &str) -> serde_json::Value {
    let line = before.trim_end().lines().next_back().unwrap_or("").trim();
    let mut output = String::new();
    if !line.is_empty() && screen != before && !input.chars().any(char::is_control) {
        // An empty submission leaves the previous prompt row unchanged.
        let mut earlier = before.trim_end().lines();
        earlier.next_back();
        let unchanged = earlier
            .zip(screen.lines())
            .take_while(|(a, b)| a == b)
            .count();
        let delta = screen
            .split_inclusive('\n')
            .take(unchanged)
            .map(str::len)
            .sum::<usize>();
        let mut lines = screen[delta..].trim_end().lines().rev();
        lines.next();
        let mut body = Vec::new();
        for row in lines {
            if row
                .trim()
                .strip_prefix(line)
                .is_some_and(|s| s.trim() == input.trim())
            {
                body.reverse();
                output = body.join("\n");
                break;
            }
            body.push(row);
        }
    }
    truncate_screen(&mut output);
    let failure = output.lines().any(|row| {
        let s = row.trim_start();
        s.starts_with("Traceback (most recent call last):")
            || s.starts_with("ERROR ")
            || s.starts_with("ERROR:")
            || s.starts_with("Uncaught ")
            || s.starts_with("Parse error:")
            || s.starts_with("Runtime error:")
            || s.starts_with("Parse error near line ")
            || s.starts_with("Runtime error near line ")
            || s.split_once(':')
                .is_some_and(|(kind, _)| kind.ends_with("Error"))
    });
    let observation = if failure {
        format!("{app} · ошибка в выводе")
    } else if detect(screen, app).is_some_and(|p| p.state == State::Continuation) {
        format!("{app} · ожидает продолжения ввода")
    } else if output.is_empty() {
        format!("{app} · новый вывод не подтверждён")
    } else {
        format!("{app} · строк в выводе {}", output.lines().count())
    };
    serde_json::json!({"event":"interactive_output","application":app,"visibleOutput":output,"observation":observation,
        "errorHint":failure.then_some("Программа сообщила об ошибке")})
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn interpreters_require_an_identifiable_prompt() {
        use State::*;
        for (screen, app, state) in [
            ("Python 3.14\n>>> ", "Python", Ready),
            (
                "Python 3.14\n>>> for x in [1]:\n...     ",
                "Python",
                Continuation,
            ),
            ("sqlite> select 1", "SQLite", Editing),
            ("sqlite> select 1\n   ...> ", "SQLite", Continuation),
            ("mysql> ", "MySQL", Ready),
            ("mysql> select 1\n    -> ", "MySQL", Continuation),
            ("psql (17)\napp=# ", "psql", Ready),
            ("psql (17)\napp-> ", "psql", Continuation),
            ("Welcome to Node.js v22.1.0.\n> ", "Node.js", Ready),
            ("Lua 5.4.3\n>> ", "Lua", Continuation),
        ] {
            let prompt = detect(screen, "ssh").unwrap();
            assert_eq!((prompt.app, prompt.state), (app, state));
            assert_eq!(exit(app, screen), state == Ready);
            assert!(!super::super::interactive::at_prompt(screen));
        }
        for screen in [
            "$",
            "more...",
            "...",
            "> ",
            "mysql>text",
            "sqlite> .quit\nhost$ ",
            "psql (17)\nroot@host:~#",
        ] {
            assert!(detect(screen, "ssh").is_none(), "{screen}");
        }
    }

    #[test]
    #[ignore = "run with tests/rook_repl.py"]
    fn replay_local_interpreters() {
        let path = std::path::PathBuf::from(std::env::var_os("RTERM_REPL_TRACES").unwrap());
        for (app, lines) in [
            ("SQLite", &["", "SELECT (", "6*7", ");", "bad;"][..]),
            ("Node.js", &["", "6*7"][..]),
        ] {
            let pane = crate::tests::test_pane("ssh");
            pane.terminal.lock().unwrap().resize(rterm_core::Size {
                cols: 100,
                rows: 30,
            });
            let mut before = String::new();
            for (i, input) in lines.iter().enumerate() {
                let bytes = std::fs::read(path.join(format!("{app}-{i}"))).unwrap();
                pane.terminal.lock().unwrap().advance(&bytes);
                let text = pane.active_screen_text().unwrap();
                let prompt = detect(&text, "ssh").expect(&text);
                assert_eq!(prompt.app, app, "{text}");
                let continuing = app == "SQLite" && matches!(i, 1 | 2);
                assert_eq!(
                    prompt.state,
                    if continuing {
                        State::Continuation
                    } else {
                        State::Ready
                    },
                    "{text}"
                );
                if i > 0 && !continuing {
                    let result = result(app, &before, &text, input);
                    if *input == "bad;" {
                        assert!(result["errorHint"].is_string(), "{result}");
                    } else {
                        assert!(
                            result["visibleOutput"].as_str().unwrap().contains("42"),
                            "{result} {text}"
                        );
                    }
                }
                before = text;
            }
        }
    }

    #[test]
    fn evidence_excludes_echo_prior_output_and_other_prompts() {
        let before = ">>> test\nold\n>>>";
        let stale = result(
            "Python",
            before,
            ">>> test\nold\n>>> other\nnext\n>>>",
            "test",
        );
        assert_eq!(stale["visibleOutput"], "");
        let value = result(
            "Python",
            before,
            ">>> test\nold\n>>> test\nnew\n>>>",
            "test",
        );
        assert_eq!(value["visibleOutput"], "new");
        let err = result(
            "SQLite",
            "sqlite>",
            "sqlite> bad;\nParse error: near bad\nsqlite>",
            "bad;",
        );
        assert!(err["errorHint"].is_string());
    }
}
