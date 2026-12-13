//! Optional one-command exit reporting for plain POSIX SSH shells.
//! No startup files, prompt changes or subsequent input to the terminal.
use super::*;

pub(super) struct Receipt(String);

pub(super) fn eligible(cmd: &str) -> bool {
    // Limit this to simple, literal diagnostic commands. In particular do
    // not cross shell boundaries, parse redirects or instrument raw input.
    let mut args = cmd.split_whitespace();
    let Some(exe) = args.next() else {
        return false;
    };
    if cmd.len() > 512
        || !cmd
            .chars()
            .all(|c| c.is_alphanumeric() || " ./_+-=:@,%".contains(c))
    {
        return false;
    }
    let program = exe.rsplit('/').next().unwrap_or("");
    let subcommand = args.next().unwrap_or("");
    matches!(
        (program, subcommand),
        ("kubectl", "get" | "describe" | "logs" | "top" | "version")
            | (
                "docker" | "podman",
                "ps" | "images" | "logs" | "inspect" | "version"
            )
            | ("systemctl", "is-active" | "is-enabled" | "is-failed")
            | ("git", "status" | "rev-parse" | "ls-files")
            | ("cargo", "check" | "build" | "test")
    ) || matches!(
        program,
        "true"
            | "false"
            | "test"
            | "pwd"
            | "ls"
            | "stat"
            | "du"
            | "df"
            | "free"
            | "sleep"
            | "uptime"
            | "date"
            | "id"
            | "whoami"
            | "hostname"
            | "uname"
            | "ps"
            | "pgrep"
            | "pidof"
            | "which"
            | "wc"
            | "head"
            | "tail"
            | "cat"
            | "grep"
            | "rg"
            | "find"
            | "readlink"
            | "realpath"
            | "cmp"
            | "diff"
            | "file"
            | "sha256sum"
            | "md5sum"
            | "lsblk"
            | "lsof"
            | "ss"
            | "netstat"
            | "ip"
            | "make"
            | "echo"
    )
}

impl Receipt {
    pub(super) fn id(&self) -> &str {
        &self.0
    }

    pub(super) fn prepare(
        cmd: &str,
        delivery: Delivery,
        before: &str,
        enabled: bool,
    ) -> (Vec<u8>, Option<Self>) {
        if enabled
            && delivery != Delivery::Insert
            && eligible(cmd)
            && interactive::at_prompt(before)
            && shell::prompt_status(before.trim_end().lines().next_back().unwrap_or("")).is_none()
        {
            let mut random = [0; 8];
            if getrandom::fill(&mut random).is_ok() {
                let tag = Self(format!("rt{:016x}", u64::from_le_bytes(random)));
                let line = tag.line(cmd);
                return (command_input(&line, delivery), Some(tag));
            }
        }
        (command_input(cmd, delivery), None)
    }

    fn line(&self, cmd: &str) -> String {
        // Positional parameters are local to the subshell. Restore the
        // original status for PS1, OSC integrations and the next command.
        format!(
            r#"command printf '\n[{0}]\n'; {cmd}; (set -- "$?"; command printf '\n[{0}:%s]\n' "$1"; exit "$1")"#,
            self.0
        )
    }

    // Called after parse verified the end marker and shell prompt. Recheck
    // both boundaries on one primary grid before reading any scrollback.
    // The echoed printf command contains the same ID, but never by itself
    // on a logical line. A marker can span several narrow physical rows.
    pub(super) fn output_rows(
        &self,
        t: &rterm_core::Terminal,
        code: i32,
    ) -> Option<std::ops::Range<usize>> {
        use rterm_core::CellAttrs;
        if t.is_on_alt_screen() {
            return None;
        }
        let cols = usize::from(t.size().cols);
        if cols == 0 {
            return None;
        }
        let history = t.scrollback_len();
        let coords = |i: usize| {
            (
                history.saturating_sub(i) as u32,
                i.saturating_sub(history) as u16,
            )
        };
        let wrapped = |i| {
            let (offset, row) = coords(i);
            t.row_wrapped(offset, row)
        };
        let row_at = |i| {
            let (offset, row) = coords(i);
            t.visible_row(offset, row)
        };
        let matches = |first: usize, token: &str| {
            if first > 0 && wrapped(first - 1) {
                return false;
            }
            token.as_bytes().chunks(cols).enumerate().all(|(n, bytes)| {
                let Some(row) = row_at(first + n) else {
                    return false;
                };
                let more = (n + 1) * cols < token.len();
                wrapped(first + n) == more
                    && row.len() == cols
                    && row.iter().enumerate().all(|(j, cell)| {
                        !cell
                            .attrs
                            .intersects(CellAttrs::HIDDEN | CellAttrs::WIDE_SPACER)
                            && cell.ch == char::from(bytes.get(j).copied().unwrap_or(b' '))
                    })
            })
        };
        let mut prompt = history + usize::from(t.cursor().row);
        while prompt > history && wrapped(prompt - 1) {
            prompt -= 1;
        }
        let end = format!("[{}:{code}]", self.0);
        let last = prompt.checked_sub(end.len().div_ceil(cols))?;
        if last < history || !matches(last, &end) {
            return None;
        }
        let start = format!("[{}]", self.0);
        let height = start.len().div_ceil(cols);
        // Keep the search bounded even when the scrollback limit is huge.
        for i in (last.saturating_sub(10_000)..last).rev() {
            if row_at(i)?.first()?.ch != '[' {
                continue;
            }
            if matches(i, &end) {
                return None;
            }
            if i + height <= last && matches(i, &start) {
                return Some(i + height..last);
            }
        }
        None
    }

    pub(super) fn parse_pane<'a>(
        &self,
        text: &'a str,
        physical_width: Option<usize>,
    ) -> Option<(i32, &'a str, bool)> {
        let (body, prompt) = text.trim_end().rsplit_once('\n')?;
        if !interactive::at_prompt(prompt) {
            return None;
        }
        // A managed tmux split supplies physical lines. Join only the
        // exact ASCII marker at known wrap positions, never the log body.
        let width = physical_width.unwrap_or(usize::MAX);
        if width == 0 {
            return None;
        }
        let wrap = |ascii: &str| {
            let mut out = String::new();
            for (i, c) in ascii.chars().enumerate() {
                if i > 0 && i % width == 0 {
                    out.push('\n');
                }
                out.push(c);
            }
            out
        };
        let prefix = format!("[{}:", self.0);
        let prefix_wrapped = wrap(&prefix);
        let (data, suffix) = body.rsplit_once(&prefix_wrapped)?;
        let data = if data.is_empty() {
            data
        } else {
            data.strip_suffix('\n')?
        };
        if suffix.len() > 8 {
            return None;
        }
        let compact = suffix.replace('\n', "");
        let digits = compact.strip_suffix(']')?;
        if digits.len() > 3
            || !digits.bytes().all(|c| c.is_ascii_digit())
            || wrap(&format!("{prefix}{compact}")) != format!("{prefix_wrapped}{suffix}")
        {
            return None;
        }
        let code = digits.parse::<u8>().ok()?;
        // A long listing may have already scrolled the start offscreen.
        let start = format!("{}\n", wrap(&format!("[{}]", self.0)));
        let output = data
            .strip_prefix(&start)
            .or_else(|| data.rsplit_once(&format!("\n{start}")).map(|(_, out)| out));
        Some((code.into(), output.unwrap_or(data), output.is_none()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_opted_in_literal_commands_get_a_receipt() {
        for cmd in [
            "docker exec -it web sh",
            "kubectl exec pod -- bash",
            "ssh host",
            "vim",
            "sh",
            "python3",
            "exit",
            "cat <<EOF",
            "ls; pwd",
            "ls | wc",
            "echo $?",
            "echo 'hi'",
            "ls\r",
            "true # ignore",
        ] {
            let (bytes, tag) = Receipt::prepare(cmd, Delivery::Automatic, "host$ ", true);
            assert!(tag.is_none(), "{cmd}");
            assert_eq!(bytes, command_input(cmd, Delivery::Automatic));
        }
        for (mode, prompt, enabled) in [
            (Delivery::Insert, "host$", true),
            (Delivery::Confirmed, "host$", false),
            (Delivery::Automatic, "Password:", true),
            (Delivery::Automatic, "host# [rt:3:0]", true),
        ] {
            let (bytes, tag) = Receipt::prepare("test -f file", mode, prompt, enabled);
            assert!(tag.is_none());
            assert_eq!(bytes, command_input("test -f file", mode));
        }
        let (_, one) = Receipt::prepare("test -f file", Delivery::Automatic, "host$", true);
        let (_, two) = Receipt::prepare("test -f file", Delivery::Confirmed, "host$", true);
        assert_ne!(one.unwrap().0, two.unwrap().0);
    }

    #[test]
    fn receipt_range_uses_only_complete_lines_for_this_id() {
        let tag = Receipt("rt1234567890abcdef".into());
        for width in [6, 10, 20, 22, 24, 80] {
            let mut t = rterm_core::Terminal::new(rterm_core::Size {
                cols: width,
                rows: 8,
            });
            t.advance(b"old\r\n[rt1234567890abcdef]\r\nfirst\r\n\x1b[8msecret\x1b[0m\r\nlast\r\n\r\n[rt1234567890abcdef:1]\r\nsh# ");
            let rows = tag
                .output_rows(&t, 1)
                .unwrap_or_else(|| panic!("width {width}"));
            assert_eq!(
                terminal_output::Output::marked(&t, rows).unwrap().text,
                "first\n\nlast"
            );
            assert!(tag.output_rows(&t, 0).is_none());
            assert!(Receipt("rt0000000000000000".into())
                .output_rows(&t, 1)
                .is_none());
            t.advance(b"other\r\nsh# ");
            assert!(tag.output_rows(&t, 1).is_none());
        }
    }

    #[test]
    fn receipt_range_rejects_echoes_missing_start_and_duplicate_end() {
        let tag = Receipt("rtA".into());
        for prefix in [
            "printf '[rtA]'\r\n",
            "1234567890[rtA]\r\n",
            "[rtA]more\r\n",
            "[rtA]\r\n[rtA:1]\r\n",
            "\x1b[8m[rtA]\x1b[0m\r\n",
            "[rtB]\r\n",
        ] {
            let mut t = rterm_core::Terminal::new(rterm_core::Size { cols: 10, rows: 8 });
            t.advance(format!("{prefix}data\r\n[rtA:1]\r\nsh$ ").as_bytes());
            assert_eq!(tag.output_rows(&t, 1), None, "{prefix:?}");
        }
    }

    #[test]
    fn narrow_tmux_joins_only_marker_rows_at_the_exact_pane_width() {
        let tag = Receipt("rt1234567890abcdef".into());
        for width in 5..=26 {
            let wrap = |line: &str| {
                line.as_bytes()
                    .chunks(width)
                    .map(|row| std::str::from_utf8(row).unwrap())
                    .collect::<Vec<_>>()
                    .join("\n")
            };
            let screen = format!(
                "old\n{}\nfirst\nnext\n\n{}\nsh# ",
                wrap("[rt1234567890abcdef]"),
                wrap("[rt1234567890abcdef:127]")
            );
            assert_eq!(
                tag.parse_pane(&screen, Some(width)),
                Some((127, "first\nnext\n", false)),
                "{width}"
            );
            if width < 24 {
                assert_eq!(tag.parse_pane(&screen, Some(width + 1)), None);
            }
        }
        assert_eq!(
            tag.parse_pane("[rt1234567890abcdef:\n0]\nsh#", Some(10)),
            None
        );
        assert_eq!(tag.parse_pane("[rt1234567890abcdef:0]\nsh#", Some(0)), None);
    }

    #[test]
    fn only_a_matching_complete_receipt_can_supply_evidence() {
        let tag = Receipt("rtA".into());
        for text in [
            "[rtA]\nprogress #",
            "[rtB:0]\nsh$",
            "[rtA:0]\n",
            "[rtA:0]\nmore\nsh$",
            "[rtA:256]\nsh$",
            "[rtA:+1]\nsh$",
            "[rtA:0]\nPassword:",
        ] {
            assert!(tag.parse_pane(text, None).is_none(), "{text}");
        }
        assert_eq!(tag.parse_pane("[rtA:37]\nsh$", None), Some((37, "", true)));
        assert_eq!(
            tag.parse_pane("old\n[rtA]\n\n[rtA:1]\nsh$ ", None),
            Some((1, "", false))
        );
        assert_eq!(
            tag.parse_pane("old\n[rtA]\nvalue #\n\n[rtA:0]\nsh$ ", None),
            Some((0, "value #\n", false))
        );
        assert_eq!(
            tag.parse_pane("last lines\n[rtA:37]\nsh$ ", None),
            Some((37, "last lines", true))
        );
    }
}
