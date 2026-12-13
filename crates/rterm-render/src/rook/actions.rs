//! Translate semantic actions into a bounded input for the current program.
//! Never queue a second input past a possible return to the shell.
use super::interactive::Input;

pub(super) fn pager(app: &str) -> bool {
    matches!(app, "less" | "more" | "man")
}

pub(super) fn quit_key(app: &str) -> Option<&'static [u8]> {
    match app {
        "htop" | "top" | "btop" => Some(b"q"),
        "fzf" => Some(b"\x1b"),
        _ if pager(app) => Some(b"q"),
        _ => None,
    }
}

pub(super) fn explicit_discard(goal: &str, app: &str) -> bool {
    static EXIT: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?ix)^\s*(?:(?:теперь|пожалуйста|now|please)[,\s]+)*(?:выйди|закрой|quit|exit|close)\s+(?:(?:из|from)\s+)?(?:(vim|nvim|vi|nano|редактор[а]?|editor)\s+)?(?:без\s+сохранения|не\s+сохраняя|without\s+saving)[.!\s]*$").unwrap()
    });
    let Some(c) = EXIT.captures(goal) else {
        return false;
    };
    matches!(app, "Vim" | "nano")
        && c.get(1)
            .map_or(true, |m| match m.as_str().to_lowercase().as_str() {
                "nano" => app == "nano",
                "vi" | "vim" | "nvim" => app == "Vim",
                _ => true,
            })
}

pub(super) fn nano_confirm(screen: &str) -> bool {
    let footer = screen
        .lines()
        .rev()
        .take(5)
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase();
    (footer.contains("save modified buffer") || footer.contains("сохранить изменённый буфер"))
        && (footer.contains("n no") || footer.contains("n нет"))
}

// Distinguish editing from prompts where ordinary text changes a file
// name, answers a save question, or runs an editor command.
pub(super) fn editor_state(app: &str, screen: &str) -> Option<&'static str> {
    let last = screen.trim_end().lines().next_back().unwrap_or("").trim();
    match app {
        "nano" => {
            if nano_confirm(screen) {
                return Some("save_confirmation");
            }
            let footer = screen
                .lines()
                .rev()
                .take(3)
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase();
            if [
                "^c cancel",
                "^c отмен",
                "write to file:",
                "file name to write:",
                "search:",
                "поиск:",
            ]
            .iter()
            .any(|hint| footer.contains(hint))
            {
                return Some("dialog");
            }
            Some("buffer")
        }
        "Vim" => {
            if last.starts_with([':', '/', '?'])
                || last.contains("Press ENTER")
                || last.contains("Quit, (A)bort")
                || last.contains("-- More --")
                || last.contains("-- VISUAL")
                || last.contains("-- SELECT")
            {
                return Some("dialog");
            }
            Some(if last.contains("-- INSERT --") {
                "insert"
            } else {
                "buffer"
            })
        }
        _ => None,
    }
}

pub(super) fn type_text(
    app: &str,
    screen: &str,
    text: &str,
    paste: bool,
) -> Result<Vec<u8>, String> {
    let state = editor_state(app, screen);
    if !matches!(state, Some("buffer" | "insert")) {
        return Err("Для вставки нужен открытый буфер Vim или nano без диалогов.".into());
    }
    if text.trim().is_empty()
        || text.len() > 4096
        || text.chars().any(|c| c.is_control() && c != '\n')
    {
        return Err(
            "Нужен текст до 4096 байт без управляющих символов, кроме перевода строки.".into(),
        );
    }
    if text.contains('\n') && !paste {
        return Err(
            "Редактор не подтвердил режим многострочной вставки. Текст не отправлен.".into(),
        );
    }
    let mut bytes = Vec::new();
    if app == "Vim" && state != Some("insert") {
        bytes.extend_from_slice(b"\x1bi");
    }
    if paste {
        bytes.extend_from_slice(b"\x1b[200~");
    }
    bytes.extend_from_slice(text.as_bytes());
    if paste {
        bytes.extend_from_slice(b"\x1b[201~");
    }
    if app == "Vim" {
        bytes.push(0x1b);
    }
    Ok(bytes)
}

// Compare newly visible text, allowing terminal row padding. A repaint
// of the status bar or an old occurrence is not evidence of insertion.
pub(super) fn inserted(before: &str, after: &str, text: &str) -> bool {
    let needle = text
        .lines()
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n");
    let needle = needle.trim_matches('\n');
    if needle.is_empty() {
        return false;
    }
    let count = |screen: &str| {
        screen
            .lines()
            .map(str::trim_end)
            .collect::<Vec<_>>()
            .join("\n")
            .matches(needle)
            .count()
    };
    count(after) > count(before)
}

pub(super) fn exit(app: &str, discard: bool, screen: &str) -> Result<(String, Input), String> {
    let (label, bytes): (&str, &[u8]) = match app {
        _ if !discard && super::repl::exit(app, screen) => ("Выйти · Ctrl+D", b"\x04"),
        "Vim" if discard => ("Выйти без сохранения · Esc :q! Enter", b"\x1b:q!\r"),
        "Vim" => ("Выйти · Esc :q Enter", b"\x1b:q\r"),
        "nano" if nano_confirm(screen) && discard => ("Не сохранять изменения · N", b"n"),
        "nano" if nano_confirm(screen) => return Err("nano ожидает решения о сохранении.".into()),
        "nano" => ("Запросить выход · Ctrl+X", b"\x18"),
        _ => (
            "Выйти",
            quit_key(app).ok_or("Для этой программы выход не настроен.")?,
        ),
    };
    Ok((
        format!("{app} · {label}"),
        Input {
            app: app.into(),
            bytes: bytes.to_vec(),
        },
    ))
}

pub(super) fn search(app: &str, query: &str) -> Result<Vec<u8>, String> {
    if query.trim().is_empty() || query.len() > 256 || query.chars().any(char::is_control) {
        return Err("Для поиска нужна одна строка до 256 байт.".into());
    }
    let prefix = match app {
        "Vim" => "\x1b/\\V",
        "nano" => "\x17",
        _ if pager(app) => "/",
        _ => return Err("Поиск недоступен для этой программы.".into()),
    };
    let pattern = if app == "Vim" {
        query.replace('\\', "\\\\").replace('/', "\\/")
    } else {
        query.into()
    };
    Ok(format!("{prefix}{pattern}\r").into_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn editor_dialogs_and_control_bytes_are_not_buffer_input() {
        for (app, screen) in [
            ("nano", "GNU nano\nSave modified buffer?\n Y Yes\n N No"),
            ("nano", "File Name to Write: name\n^C Cancel"),
            ("nano", "Search: abc\n^C Cancel"),
            ("Vim", "~\n~\n~\n:w draft"),
            ("Vim", "Press ENTER or type command to continue"),
            ("Vim", "-- VISUAL BLOCK --"),
            ("less", "file\n(END)"),
        ] {
            assert!(type_text(app, screen, "текст", true).is_err());
        }
        for text in ["a\rb", "a\x1b[201~", "a\0", "a\t", "a\u{7f}"] {
            assert!(type_text("Vim", "", text, true).is_err());
        }
        assert!(type_text("nano", "", "a\nb", false).is_err());
        assert_eq!(
            type_text("Vim", "-- INSERT --", "x", false).unwrap(),
            b"x\x1b"
        );
        assert_eq!(
            type_text("nano", "", "a\nb", true).unwrap(),
            b"\x1b[200~a\nb\x1b[201~"
        );
    }

    #[test]
    fn editor_verification_needs_a_new_occurrence_in_order() {
        let block = "строка\n\n  текст";
        assert!(inserted("", "строка    \n\n  текст\n~", block));
        assert!(!inserted("", "строка\nтекст", block));
        assert!(!inserted(block, &format!("{block}\nmodified"), block));
        assert!(!inserted("", "текст\n\n  строка", block));
    }

    #[test]
    fn discard_requires_a_direct_request_for_this_editor() {
        assert!(explicit_discard(
            "Теперь выйди из vim без сохранения",
            "Vim"
        ));
        assert!(explicit_discard("exit nano without saving", "nano"));
        for goal in [
            "не выходи без сохранения",
            "выйди из nano без сохранения",
            "Как выйти без сохранения?",
            "напиши выйди без сохранения",
        ] {
            assert!(!explicit_discard(goal, "Vim"));
        }
    }
    #[test]
    fn nano_requires_a_separate_observed_confirmation() {
        assert_eq!(exit("nano", true, "GNU nano").unwrap().1.bytes, b"\x18");
        let question = "Save modified buffer?\n Y Yes\n N No";
        assert!(exit("nano", false, question).is_err());
        assert_eq!(exit("nano", true, question).unwrap().1.bytes, b"n");
        assert!(exit("TUI", true, "").is_err());
    }
    #[test]
    fn bounded_app_specific_inputs() {
        for name in ["less", "man", "more", "top", "htop", "btop"] {
            assert_eq!(exit(name, false, "").unwrap().1.bytes, b"q");
        }
        assert_eq!(search("less", "error").unwrap(), b"/error\r");
        assert_eq!(search("nano", "abc").unwrap(), b"\x17abc\r");
        assert_eq!(search("Vim", "a/b").unwrap(), b"\x1b/\\Va\\/b\r");
        assert!(search("less", "x\n!sh").is_err());
        assert!(search("", "hello").is_err());
    }
}
