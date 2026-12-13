//! One user-selected input per log question. The model never chooses a path or a host.
use super::*;
use regex::Regex;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::sync::LazyLock;
use std::sync::{atomic::AtomicBool, Arc};

const MAX_BYTES: u64 = 4 * 1024 * 1024 * 1024;
const MAX_LINE: usize = 64 * 1024;
const MAX_HISTORY: usize = 32 * 1024 * 1024;
const HELP: &str = "Спросите «Какие ошибки в логах?», «Проверь /tmp/app.log» или «Найди ошибки в user@host:/var/log/syslog». Для наблюдения укажите интервал до 30 секунд.";

enum Input {
    History(crate::SharedTerminal),
    File(String),
    Remote(String, String),
}

pub(super) struct Reader {
    input: Input,
    pub count_only: bool,
    requested_last: Option<u64>,
    watching: bool,
    snapshot: Option<Vec<u8>>,
    pub cancel: Arc<AtomicBool>,
    pub used: Arc<AtomicBool>,
}

pub(super) fn requested(q: &str) -> bool {
    let q = q.trim();
    if q.starts_with(['/', '@']) {
        return q.split_whitespace().next() == Some("/logs");
    }
    // Preserve screen/selection requests, command advice and terminal actions.
    static OTHER: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:экран\w*|выделен\w*|screen|selection|вкладк\w*|tab|как (?:мне )?(?:посмотреть|читать|найти|открыть|проверить|проанализировать|отследить|вывести)|какой командой|how (?:to|do i|can i)|сохрани|удали|очисти|перезапусти|запусти|выполни|открой|настрой|исправь|delete|clear|restart|execute|open|run|configure|fix)\b"
    ).unwrap()
    });
    static HISTORY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:scrollback|истори[июя]\s+(?:прокрутки|терминала|вывода|логов)|(?:последн\w*|last)\s+[\d _]+\s+(?:(?:log )?lines|строк\w*))\b"
    ).unwrap()
    });
    static LOG: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:лог(?:а|у|ом|е|и|ов|ам|ами|ах)?|журнал(?:а|е|ы|ов|ах)?|logs?|syslog|journal)\b|/var/log/|\.log\b"
    ).unwrap()
    });
    static ANALYSIS: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:объясни|расскажи|explain|проанализируй|анализ|разбери|изучи|оцени|посмотри|глянь|проверь|покажи|прочитай|поищи|найди|выяви|сгруппируй|подсчитай|посчитай|сколько|какие|почему|что|есть ли|частот\w*|ошиб\w*|проблем\w*|повтор\w*|analy[sz]e|inspect|check|show|read|find|search|group|count|how many|what|why|errors?|issues?)\b"
    ).unwrap()
    });
    static LOG_CONTENT: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"(?i)\b(?:строк\w*|ошиб\w*|errors?|lines?|warnings?|таймаут\w*|timeouts?|denied)\b",
        )
        .unwrap()
    });
    if OTHER.is_match(q) {
        return false;
    }
    HISTORY.is_match(q)
        || (LOG.is_match(q) && (ANALYSIS.is_match(q) || WATCH.is_match(q)))
        || (WATCH.is_match(q) && ANALYSIS.is_match(q))
        || (ANALYSIS.is_match(q)
            && q.contains('/')
            && FILE_HINT.is_match(q)
            && LOG_CONTENT.is_match(q))
}

static WATCH: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
    r"(?i)\b(?:watch|follow|monitor|следи|последи|наблюдай|понаблюдай|проследи|отслеживай|отследи|мониторь)\b"
).unwrap()
});
static FILE_HINT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(?:файл[ае]?|file|syslog)\b|/var/log/|\.log\b").unwrap());

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && !host.starts_with('-')
        && host.len() <= 255
        && host
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"@_.-:".contains(&c))
}

const SOURCE_HINT: &str = "Уточните один источник журнала. Например, «Проверь локальный файл /tmp/app.log» или «Найди ошибки в user@server:/var/log/syslog». Для пути с пробелами используйте кавычки.";

// Only user-supplied log paths are sources. A path in a filter such as
// "сколько в логах отказов для /etc/passwd" is still part of the question.
fn natural_source(q: &str, pane: &crate::Pane) -> Result<Option<(Input, String)>, String> {
    static PATH: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?i)(?:^|\s)(?:([\w.@-]+):)?(?:"(/[^"]+)"|'(/[^']+)'|`(/[^`]+)`|(/[^\s"'`]+))"#,
        )
        .unwrap()
    });
    static HOST: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
        r"(?i)\b(?:(?:на сервере|на хосте|по ssh|через ssh|via ssh|on server|on host)\s+([a-z0-9_][a-z0-9_.@-]*)|(?:на|on)\s+([a-z0-9_.-]+@[a-z0-9_.-]+))"
    ).unwrap()
    });
    static LOCAL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\b(?:локальн\w*|local|locally)\b").unwrap());
    static REMOTE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)\b(?:ssh|удалённ\w*|удаленн\w*|remote|сервере|хосте)\b").unwrap()
    });
    let mut sources =
        PATH.captures_iter(q).filter_map(|m| {
            let path = (2..=5).find_map(|i| m.get(i))?;
            let value = if m.get(5).is_some() {
                path.as_str()
                    .trim_end_matches(['.', ',', '?', ':', '!', ';'])
            } else {
                path.as_str()
            };
            let prefix = q[..m.get(0)?.start()]
                .split_whitespace()
                .next_back()
                .unwrap_or("");
            (m.get(1).is_some() || FILE_HINT.is_match(value) || FILE_HINT.is_match(prefix))
                .then_some((m.get(0)?, m.get(1), value))
        });
    let Some((span, inline, path)) = sources.next() else {
        if (q.contains('/') && FILE_HINT.is_match(q)) || q.contains(":/") {
            return Err(SOURCE_HINT.into());
        }
        return Ok(None);
    };
    if q.contains("://")
        || sources.next().is_some()
        || path.len() > 4096
        || path.chars().any(char::is_control)
        || path.starts_with("//")
    {
        return Err(SOURCE_HINT.into());
    }
    let mut question = format!("{} [log]{}", &q[..span.start()], &q[span.end()..]);
    let mut hosts = HOST.captures_iter(&question);
    let named = hosts.next().map(|m| {
        (
            m.get(0).unwrap().range(),
            m.get(1).or_else(|| m.get(2)).unwrap().as_str(),
        )
    });
    let local = LOCAL.is_match(&question);
    let host = inline
        .map(|h| h.as_str())
        .or_else(|| named.as_ref().map(|m| m.1.trim_end_matches('.')));
    let input = match host {
        Some(host)
            if valid_host(host)
                && !local
                && hosts.next().is_none()
                && !(inline.is_some() && named.is_some()) =>
        {
            Input::Remote(host.to_owned(), path.into())
        }
        None if !REMOTE.is_match(&question)
            && (local
                || (pane.tmux_key.is_none()
                    && pane
                        .last_foreground_process
                        .lock()
                        .map_err(|_| SOURCE_HINT)?
                        .as_deref()
                        != Some("ssh"))) =>
        {
            Input::File(path.into())
        }
        _ => return Err(SOURCE_HINT.into()),
    };
    if let Some(m) = named {
        question.replace_range(m.0, "");
    }
    Ok(Some((input, question)))
}
fn part(text: &str) -> Result<(&str, &str), String> {
    let (word, rest) = text.trim().split_once(char::is_whitespace).ok_or(HELP)?;
    Ok((word, rest.trim()))
}

impl Reader {
    pub fn parse(q: &str, pane: &crate::Pane) -> Result<(Self, String), String> {
        let q = q.trim();
        let explicit = q.split_whitespace().next() == Some("/logs");
        let text = if explicit { part(q)?.1 } else { q };
        let source = if explicit {
            None
        } else {
            natural_source(q, pane)?
        };
        let (input, question) = if let Some(source) = source {
            source
        } else {
            match text.split_whitespace().next() {
                Some(mode @ ("file" | "ssh")) if explicit => {
                    let mut rest = part(text)?.1;
                    let mut host = None;
                    if mode == "ssh" {
                        let (name, next) = part(rest)?;
                        if !valid_host(name) {
                            return Err(HELP.into());
                        }
                        host = Some(name.to_owned());
                        rest = next;
                    }
                    let (path, question) = if let Some(s) = rest.strip_prefix('"') {
                        let (path, tail) = s.split_once('"').ok_or(HELP)?;
                        (path, tail.trim())
                    } else {
                        part(rest)?
                    };
                    if path.len() > 4096
                        || path.chars().any(char::is_control)
                        || question.is_empty()
                    {
                        return Err(HELP.into());
                    }
                    let input = match host {
                        Some(host) if path.starts_with('/') => Input::Remote(host, path.into()),
                        None if std::path::Path::new(path).is_absolute() => {
                            Input::File(path.into())
                        }
                        _ => return Err(HELP.into()),
                    };
                    (input, question.to_owned())
                }
                _ => {
                    if pane.tmux_key.is_some()
                        || pane.terminal.lock().map_err(|_| HELP)?.is_on_alt_screen()
                    {
                        return Err("История недоступна в tmux или полноэкранной программе. Используйте @screen или укажите файл, например user@server:/var/log/syslog.".into());
                    }
                    (Input::History(pane.terminal.clone()), text.to_owned())
                }
            }
        };
        static LAST: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
            regex::Regex::new(
                r"(?i)\b(?:последн\w*|last)\s+([0-9]+(?:[ _\x{a0}\x{202f}][0-9]{3})*)\b",
            )
            .unwrap()
        });
        let requested_last = LAST
            .captures(&question)
            .filter(|c| {
                let tail = question[c.get(0).unwrap().end()..]
                    .trim_start()
                    .to_lowercase();
                ![
                    "секунд",
                    "минут",
                    "час",
                    "дней",
                    "second",
                    "minute",
                    "hour",
                    "day",
                ]
                .iter()
                .any(|unit| tail.starts_with(unit))
            })
            .map(|c| {
                c[1].chars()
                    .filter(char::is_ascii_digit)
                    .collect::<String>()
                    .parse::<u64>()
                    .ok()
                    .filter(|n| (1..=10_000_000).contains(n))
                    .ok_or("Укажите от 1 до 10 000 000 последних строк.")
            })
            .transpose()?;
        let lower = question.to_lowercase();
        Ok((
            Self {
                input,
                requested_last,
                watching: WATCH.is_match(&question),
                count_only: [
                    "одним числом",
                    "только количество",
                    "только число",
                    "count only",
                    "just the number",
                ]
                .iter()
                .any(|phrase| lower.contains(phrase)),
                snapshot: None,
                cancel: Arc::default(),
                used: Arc::default(),
            },
            question,
        ))
    }
    pub fn label(&self) -> String {
        match &self.input {
            Input::History(_) => "История текущей панели".into(),
            Input::File(path) => format!("Локальный файл · {path}"),
            Input::Remote(host, path) => format!("SSH · {host} · {path}"),
        }
    }
    pub fn tools(&self) -> Value {
        let history = matches!(self.input, Input::History(_));
        let page = if history {
            "read_scrollback"
        } else {
            "read_log_file"
        };
        let mut tools = vec![];
        let descriptions = [
            (page,"Read a page of the selected source. offset skips records, limit sets page size. Use nextOffset to continue."),
            ("search_logs","Find literal text and count all matching records. query is case insensitive, offset skips matches."),
            ("aggregate_logs","Count repeated messages, normalizing timestamps, PIDs and addresses. Returns top groups and example line numbers. Optional query filters before grouping."),
            ("analyze_logs","Run Lua 5.4 locally. Return two closures: per-record callback (line,n), then summary function returning a string. Example: local c=0; return function(line,n) if contains(line,'DENIED') then c=c+1 end end, function() return tostring(c) end. Supports contains, string.lower/sub, table.insert/concat, pairs, ipairs, tostring, tonumber. No patterns, IO or shell."),
            ("watch_logs","Observe only new completed lines for 1 to 30 seconds. Optional query. Return counts and examples after the interval.")
        ];
        for (name, desc) in descriptions {
            if self.count_only
                && name
                    != if self.watching {
                        "watch_logs"
                    } else {
                        "search_logs"
                    }
            {
                continue;
            }
            let mut props = json!({});
            if name != "watch_logs" && !self.count_only {
                props["last"] = json!({"type":"integer","minimum":1,"maximum":10000000,"description":"Only the last N records, otherwise all available records."});
            }
            if name == "watch_logs" {
                props["seconds"] = json!({"type":"integer","minimum":1,"maximum":30});
            }
            if name == "analyze_logs" {
                props["code"] = json!({"type":"string","maxLength":4096});
            } else {
                if !self.count_only {
                    props["limit"] = json!({"type":"integer","minimum":0,"maximum":100,"description":"Use 0 for counts only, without log samples."});
                }
                if name != page {
                    props["query"] = json!({"type":"string","maxLength":512});
                }
                if !self.count_only && (name == page || name == "search_logs") {
                    props["offset"] = json!({"type":"integer","minimum":0});
                }
            }
            let required = match name {
                "analyze_logs" => vec!["code"],
                "search_logs" if !self.count_only => vec!["query"],
                _ => vec![],
            };
            let desc = if self.count_only && name == "search_logs" {
                "Count records in the range chosen by the user. Use query for a literal substring, omit query only to count all records. No log text is returned."
            } else {
                desc
            };
            tools.push(json!({"name":name,"description":desc,"inputSchema":{"type":"object","properties":props,"required":required,"additionalProperties":false}}));
        }
        json!({"tools":tools})
    }
}

fn history(term: &crate::SharedTerminal) -> Result<Vec<u8>, String> {
    let t = term.lock().map_err(|_| "Панель закрыта")?;
    if t.is_on_alt_screen() {
        return Err("Панель перешла в полноэкранный режим".into());
    }
    let sb = t.scrollback_len();
    let mut out = String::new();
    for index in 0..sb + t.size().rows as usize {
        let offset = sb.saturating_sub(index) as u32;
        let row = index.saturating_sub(sb) as u16;
        let cells = t.visible_row(offset, row).ok_or("История изменилась")?;
        let wrap = t.row_wrapped(offset, row);
        out.push_str(&rterm_core::Terminal::log_row(cells, wrap));
        if !wrap {
            out.push('\n')
        }
        if out.len() > MAX_HISTORY {
            return Err("История больше 32 МиБ. Укажите путь к файлу журнала.".into());
        }
    }
    out.truncate(out.trim_end_matches('\n').len());
    Ok(out.into_bytes())
}

fn cut(text: &str, max: usize) -> &str {
    let mut end = text.len().min(max);
    while !text.is_char_boundary(end) {
        end -= 1
    }
    &text[..end]
}

fn template(line: &str) -> String {
    static VOLATILE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(
        r"(?i)^(?:\[[^\]]{0,64}\d\d:\d\d:\d\d[^\]]{0,24}\]|\d{4}-\d\d-\d\d[T ]\d\d:\d\d:\d\d[.\dZ+:-]*)\s*|\baudit\([\d.:]+\)|\bpid=\d+|\b(?:\d{1,3}\.){3}\d{1,3}\b").unwrap()
    });
    VOLATILE.replace_all(cut(line, 512), "#").into_owned()
}

struct Scan {
    count: u64,
    matched: u64,
    offset: u64,
    limit: usize,
    query: String,
    groups: Option<HashMap<String, (u64, u64)>>,
    overflow: u64,
    rows: Vec<String>,
    bytes: usize,
    lua: Option<(mlua::Lua, mlua::Function, mlua::Function)>,
    deadline: Instant,
    cancel: Arc<AtomicBool>,
}

impl Scan {
    fn check(&self) -> Result<(), String> {
        if self.cancel.load(Ordering::Relaxed) || Instant::now() >= self.deadline {
            return Err("Чтение отменено или истекло время анализа.".into());
        }
        Ok(())
    }
    fn line(&mut self, bytes: &[u8]) -> Result<(), String> {
        self.check()?;
        self.count += 1;
        let raw = std::str::from_utf8(bytes)
            .map_err(|_| "Нужен текстовый журнал UTF-8.")?
            .trim_end_matches('\r');
        if raw.chars().any(|c| c.is_control() && c != '\t') {
            return Err("В журнале есть управляющие символы. Нужен обычный текст.".into());
        }
        if let Some((_, each, _)) = &self.lua {
            each.call::<()>((raw, self.count))
                .map_err(|_| "Ошибка обработки Lua или исчерпан лимит.")?;
            return Ok(());
        }
        if !self.query.is_empty() && !raw.to_lowercase().contains(&self.query) {
            return Ok(());
        }
        self.matched += 1;
        if let Some(groups) = &mut self.groups {
            let key = template(raw);
            if groups.len() >= 2048 && !groups.contains_key(&key) {
                self.overflow += 1;
                return Ok(());
            }
            groups.entry(key).or_insert((0, self.count)).0 += 1;
        } else if self.matched > self.offset && self.rows.len() < self.limit && self.bytes < 8192 {
            let mut start = 0;
            if !self.query.is_empty() && raw.len() > 512 {
                if let Some(index) = raw.to_lowercase().find(&self.query) {
                    start = index.saturating_sub(96).min(raw.len());
                    while !raw.is_char_boundary(start) {
                        start -= 1
                    }
                }
            }
            let text = cut(&raw[start..], 512);
            let row = format!(
                "{} · {}{}{}",
                self.count,
                if start != 0 { "…" } else { "" },
                text,
                if start + text.len() < raw.len() {
                    "…"
                } else {
                    ""
                }
            );
            self.bytes += row.len();
            self.rows.push(row);
        }
        Ok(())
    }
    fn read(&mut self, mut input: impl BufRead) -> Result<(), String> {
        let mut bytes = 0u64;
        let mut buf = Vec::new();
        loop {
            buf.clear();
            let n = (&mut input)
                .take(MAX_LINE as u64 + 1)
                .read_until(b'\n', &mut buf)
                .map_err(|_| "Ошибка чтения журнала")?;
            if n == 0 {
                break;
            }
            bytes += n as u64;
            if bytes > MAX_BYTES || n > MAX_LINE {
                return Err("Превышен лимит 4 ГиБ или 64 КиБ на строку.".into());
            }
            self.line(buf.strip_suffix(b"\n").unwrap_or(&buf))?;
        }
        Ok(())
    }
    fn finish(mut self, last: u64, seconds: u64) -> Result<String, String> {
        let mut out = json!({"recordsScanned":self.count});
        if last > 0 {
            out["requestedLast"] = last.into();
        }
        if seconds > 0 {
            out["observedSeconds"] = seconds.into();
        }
        if !self.query.is_empty() {
            out["query"] = self.query.into();
        }
        if self.offset != 0 {
            out["offset"] = self.offset.into();
        }
        if let Some((_lua, _, finish)) = self.lua {
            let text = finish
                .call::<String>(())
                .map_err(|_| "Lua должна вернуть текст.")?;
            if text.len() > 8192
                || text
                    .chars()
                    .any(|c| c.is_control() && !matches!(c, '\n' | '\t'))
            {
                return Err("Недопустимый результат Lua".into());
            }
            out["summary"] = text.into();
        } else {
            out["matches"] = self.matched.into();
            if let Some(groups) = self.groups {
                let mut groups = groups.into_iter().collect::<Vec<_>>();
                groups.sort_by_key(|(_, (count, first))| (std::cmp::Reverse(*count), *first));
                out["knownGroups"] = groups.len().into();
                out["ungroupedRecords"] = self.overflow.into();
                out["normalizedPrefixBytes"] = 512.into();
                for (key, (count, first)) in groups.into_iter().take(self.limit) {
                    if self.bytes >= 8192 {
                        break;
                    }
                    let row = format!("{count} × · #{first} · {key}");
                    self.bytes += row.len();
                    self.rows.push(row);
                }
            } else {
                let next = self.offset + self.rows.len() as u64;
                if seconds == 0 && self.limit > 0 && next < self.matched {
                    out["nextOffset"] = next.into()
                }
            }
            out["rows"] = self.rows.into();
        }
        serde_json::to_string_pretty(&out).map_err(|_| "Ошибка формирования выборки".into())
    }
}

fn tail_start(input: &mut (impl Read + Seek), end: u64, last: u64) -> Result<u64, String> {
    if last == 0 {
        return Ok(0);
    }
    let mut pos = end;
    let mut left = last;
    let mut chunk = [0; 65536];
    while pos > 0 {
        let n = pos.min(chunk.len() as u64) as usize;
        pos -= n as u64;
        input
            .seek(SeekFrom::Start(pos))
            .and_then(|_| input.read_exact(&mut chunk[..n]))
            .map_err(|_| "Файл изменился")?;
        for i in (0..n).rev() {
            if chunk[i] == b'\n' && pos + i as u64 + 1 != end {
                left -= 1;
                if left == 0 {
                    return Ok(pos + i as u64 + 1);
                }
            }
        }
        if end - pos >= MAX_BYTES {
            return Err("Слишком большой диапазон чтения".into());
        }
    }
    Ok(0)
}

fn file_range(
    scan: &mut Scan,
    mut input: impl Read + Seek,
    start: u64,
    end: u64,
) -> Result<(), String> {
    if end < start || end - start > MAX_BYTES {
        return Err("Выберите диапазон до 4 ГиБ.".into());
    }
    input
        .seek(SeekFrom::Start(start))
        .map_err(|_| "Не удалось перейти к строке")?;
    let mut reader = input.take(end - start);
    scan.read(BufReader::new(&mut reader))?;
    if reader.limit() != 0 {
        return Err("Файл изменился во время чтения.".into());
    }
    Ok(())
}

fn file(scan: &mut Scan, path: &str, last: u64, seconds: u64) -> Result<(), String> {
    let mut opts = std::fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.custom_flags(libc::O_NONBLOCK | libc::O_NOFOLLOW);
    }
    let err = "Нужен доступный обычный файл.";
    if !std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file()) {
        return Err(err.into());
    }
    let mut f = opts.open(path).map_err(|_| err)?;
    let meta = f.metadata().map_err(|_| err)?;
    if !meta.is_file() {
        return Err(err.into());
    }
    let end = meta.len();
    if seconds == 0 {
        let start = tail_start(&mut f, end, last)?;
        return file_range(scan, f, start, end);
    }
    f.seek(SeekFrom::End(0)).map_err(|_| err)?;
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut buf = Vec::new();
    let mut total = 0;
    let mut f = BufReader::new(f);
    while Instant::now() < until {
        scan.check()?;
        let n = (&mut f)
            .take(MAX_LINE as u64 + 1)
            .read_until(b'\n', &mut buf)
            .map_err(|_| err)?;
        total += n as u64;
        if buf.len() > MAX_LINE || total > MAX_BYTES {
            return Err("Превышен размер журнала".into());
        }
        if n == 0 {
            let now = std::fs::metadata(path).map_err(|_| err)?;
            #[cfg(unix)]
            {
                use std::os::unix::fs::MetadataExt;
                if meta.ino() != now.ino() || meta.dev() != now.dev() {
                    return Err("Ротация журнала".into());
                }
            }
            if now.len() < end + total {
                return Err("Журнал усечён".into());
            }
            std::thread::sleep(Duration::from_millis(100));
        } else if buf.ends_with(b"\n") {
            scan.line(&buf[..buf.len() - 1])?;
            buf.clear()
        }
    }
    Ok(())
}

fn watch(scan: &mut Scan, term: &crate::SharedTerminal, seconds: u64) -> Result<(), String> {
    let rx = {
        let mut t = term.lock().map_err(|_| HELP)?;
        if t.is_on_alt_screen() {
            return Err("Полноэкранный режим".into());
        }
        t.watch_rows()
    };
    let until = Instant::now() + Duration::from_secs(seconds);
    let mut buf = String::new();
    while Instant::now() < until {
        scan.check()?;
        match rx.recv_timeout(Duration::from_millis(100)) {
            Err(mpsc::RecvTimeoutError::Timeout) => continue,
            Err(_) => {
                return Err(
                    "Поток прерван или очередь заполнена. Повторите анализ по файлу.".into(),
                )
            }
            Ok((row, wrapped)) => {
                buf.push_str(&row);
                if buf.len() > MAX_LINE {
                    return Err("Слишком длинная строка".into());
                }
                if !wrapped {
                    scan.line(buf.as_bytes())?;
                    buf.clear();
                }
            }
        }
    }
    Ok(())
}

fn remote(scan: &mut Scan, host: &str, path: &str, last: u64, seconds: u64) -> Result<(), String> {
    use std::fmt::Write as _;
    let mut hex = String::new();
    for b in path.bytes() {
        let _ = write!(hex, "{b:02x}");
    }
    let err="Не удалось прочитать файл по SSH. Проверьте доступ без пароля, ключ хоста, путь и Python 3.";
    let mut child = Command::new("ssh")
        .args([
            "-T",
            "-oBatchMode=yes",
            "-oConnectTimeout=10",
            "-oStrictHostKeyChecking=yes",
            "-oClearAllForwardings=yes",
            "-oForwardAgent=no",
            "-oForwardX11=no",
            "--",
            host,
        ])
        .arg(format!("python3 -I - {hex} {last} {seconds}"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|_| err)?;
    let mut stdin = child.stdin.take().ok_or(err)?;
    let stdout = child.stdout.take().ok_or(err)?;
    let (done, stop) = mpsc::channel::<()>();
    let deadline = scan.deadline;
    let cancel = scan.cancel.clone();
    let waiter = std::thread::spawn(move || loop {
        if let Ok(Some(status)) = child.try_wait() {
            break status.success();
        }
        if cancel.load(Ordering::Relaxed)
            || Instant::now() >= deadline
            || !matches!(
                stop.recv_timeout(Duration::from_millis(100)),
                Err(mpsc::RecvTimeoutError::Timeout)
            )
        {
            let _ = child.kill();
            let _ = child.wait();
            break false;
        }
    });
    stdin
        .write_all(include_bytes!("log_reader.py"))
        .map_err(|_| err)?;
    drop(stdin);
    scan.read(BufReader::new(stdout))?;
    let ok = waiter.join().unwrap_or(false);
    drop(done);
    if !ok {
        return Err(err.into());
    }
    Ok(())
}

impl Reader {
    pub fn run(&mut self, name: &str, args: &Value) -> Result<String, String> {
        let tools = self.tools();
        let err = "Недопустимый запрос анализа журналов";
        let schema = &tools["tools"]
            .as_array()
            .ok_or(err)?
            .iter()
            .find(|t| t["name"] == name)
            .ok_or(err)?["inputSchema"];
        for (k, v) in args.as_object().ok_or(err)? {
            let prop = &schema["properties"][k];
            match prop["type"].as_str() {
                Some("integer")
                    if v.as_u64().is_some_and(|n| {
                        n >= prop["minimum"].as_u64().unwrap_or(0)
                            && n <= prop["maximum"].as_u64().unwrap_or(u64::MAX)
                    }) => {}
                Some("string")
                    if v.as_str().is_some_and(|s| {
                        !s.trim().is_empty()
                            && s.len() <= prop["maxLength"].as_u64().unwrap_or(0) as usize
                    }) => {}
                _ => return Err(err.into()),
            }
        }
        if !self.count_only && name == "search_logs" && args["query"].is_null() {
            return Err(err.into());
        }
        let lua = if name == "analyze_logs" {
            let code = args["code"].as_str().ok_or(err)?;
            let (lua, env) = mcp::sandbox(code, true).map_err(|_| err)?;
            let (each, finish) = lua
                .load(code)
                .set_mode(mlua::ChunkMode::Text)
                .set_environment(env)
                .eval::<(mlua::Function, mlua::Function)>()
                .map_err(|_| {
                    "Lua должна вернуть функции обработки строки и формирования ответа."
                })?;
            Some((lua, each, finish))
        } else {
            None
        };
        let last = self
            .requested_last
            .or_else(|| args["last"].as_u64())
            .unwrap_or(0);
        let seconds = if name == "watch_logs" {
            args["seconds"].as_u64().unwrap_or(10)
        } else {
            0
        };
        let mut scan = Scan {
            count: 0,
            matched: 0,
            offset: args["offset"].as_u64().unwrap_or(0),
            limit: if self.count_only {
                0
            } else {
                args["limit"].as_u64().unwrap_or(20) as usize
            },
            query: args["query"].as_str().unwrap_or("").to_lowercase(),
            groups: (name == "aggregate_logs").then(HashMap::new),
            overflow: 0,
            rows: Vec::new(),
            bytes: 0,
            lua,
            deadline: Instant::now() + Duration::from_secs(60),
            cancel: self.cancel.clone(),
        };
        scan.check()?;
        match &self.input {
            Input::History(t) if seconds > 0 => watch(&mut scan, t, seconds)?,
            Input::History(t) => {
                if self.snapshot.is_none() {
                    self.snapshot = Some(history(t)?)
                }
                let mut input = std::io::Cursor::new(self.snapshot.as_deref().ok_or(err)?);
                let end = input.get_ref().len() as u64;
                let start = tail_start(&mut input, end, last)?;
                file_range(&mut scan, input, start, end)?;
            }
            Input::File(path) => file(&mut scan, path, last, seconds)?,
            Input::Remote(host, path) => remote(&mut scan, host, path, last, seconds)?,
        }
        scan.check()?;
        scan.finish(last, seconds)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    const EVENTS: &str = include_str!("../../../../tests/fixtures/events.log.txt");
    const LUA: &str = include_str!("../../../../tests/fixtures/count.lua");

    #[test]
    fn native_log_requests() {
        let pane = crate::tests::test_pane("sh");
        for q in [
            "Покажи ошибки из лога терминала",
            "Разбери последние логи терминала",
            "найди проблему в логах терминала",
            "Что сломалось в терминальных логах?",
            "Сколько в логах отказов для /etc/passwd?",
            "Следи за ошибками 20 секунд",
            "Сгруппируй ошибки в истории терминала",
            "Count errors in the last 1000 lines",
        ] {
            assert!(requested(q), "{q}");
            let (r, question) = Reader::parse(q, &pane).unwrap();
            assert!(matches!(r.input, Input::History(_)));
            assert_eq!(question, q);
        }
        for q in [
            "Открой лог в терминале",
            "Очисти лог в терминале",
            "Сохрани вывод терминала в лог",
            "Как посмотреть логи?",
            "Найди вкладку с логами",
            "Посмотри логи на экране",
            "Почему команда не работает?",
            "Покажи файл /etc/hosts",
            "@selection Разбери логи",
            "/plan Проанализируй логи",
            "How do I count errors in logs?",
        ] {
            assert!(!requested(q), "{q}");
        }
        let q = r#"Сколько ERROR за последние 100 000 строк в "/tmp/my app.log"? Только число"#;
        assert!(requested(q));
        let (r, question) = Reader::parse(q, &pane).unwrap();
        assert!(matches!(r.input, Input::File(ref path) if path=="/tmp/my app.log"));
        assert!(!question.contains("/tmp"));
        assert!(r.count_only);
        assert_eq!(r.requested_last, Some(100000));
        for q in [
            "Найди ошибки в user@server:/var/log/syslog",
            "Посмотри /var/log/syslog на user@server",
            "Проверь /var/log/syslog на сервере user@server.",
            "Следи за /var/log/syslog по SSH user@server 20 секунд",
            "Analyze logs on host user@server in /var/log/syslog",
        ] {
            assert!(requested(q), "{q}");
            let (r, question) = Reader::parse(q, &pane).unwrap();
            assert!(
                matches!(r.input,Input::Remote(ref h,ref path) if h=="user@server" && path=="/var/log/syslog")
            );
            assert!(!question.contains("user@server") && !question.contains("/var/log"));
        }
        for q in [
            "Проверь /tmp/a.log и /tmp/b.log",
            "Проверь -V:/tmp/b.log",
            "Проверь /tmp/a.log по SSH",
            "Проверь логи в ./a.log",
            "Проверь foo:/tmp/a.log на сервере bar",
        ] {
            assert!(Reader::parse(q, &pane).is_err(), "{q}");
        }
        *pane.last_foreground_process.lock().unwrap() = Some("ssh".into());
        assert!(Reader::parse("Проверь /tmp/a.log", &pane).is_err());
        assert!(Reader::parse("Проверь локальный файл /tmp/a.log", &pane).is_ok());
    }

    fn reader(text: &str) -> Reader {
        let mut r = Reader::parse("/logs check", &crate::tests::test_pane("sh"))
            .unwrap()
            .0;
        r.snapshot = Some(text.as_bytes().to_vec());
        r
    }
    fn query(r: &mut Reader, name: &str, args: Value) -> Value {
        serde_json::from_str(&r.run(name, &args).unwrap()).unwrap()
    }
    #[test]
    fn history_rejoins_wraps_masks_hidden_and_stays_frozen() {
        let pane = crate::tests::test_pane("bash");
        let advance = |b: &[u8]| pane.terminal.lock().unwrap().advance(b);
        advance(b"ERROR starts here\r\n\x1b[8msecret\x1b[0m\r\nsecond\r\nthird\r\nfourth\r\nfifth");
        let mut r = Reader::parse("/logs check", &pane).unwrap().0;
        let result = query(&mut r, "read_scrollback", json!({"limit":1}));
        assert_eq!(result["rows"][0], "1 · ERROR starts here");
        assert_eq!(result["nextOffset"], 1);
        advance(b"\r\nappended");
        let rest = query(&mut r, "read_scrollback", json!({"offset":1})).to_string();
        assert!(rest.contains("fifth") && !rest.contains("secret") && !rest.contains("appended"));
        advance(b"\x1b[?1049h");
        assert!(Reader::parse("/logs check", &pane).is_err());
    }
    #[test]
    fn groups_lua_search_and_scope() {
        let mut r = reader(EVENTS);
        let a = query(&mut r, "aggregate_logs", json!({}));
        assert_eq!(a["knownGroups"], 4);
        assert!(a["rows"][0].as_str().unwrap().starts_with("2 ×"));
        let b = query(&mut r, "analyze_logs", json!({"code":LUA}));
        assert_eq!(b["summary"], "denied=2 errors=2");
        assert_eq!(
            query(&mut r, "search_logs", json!({"query":"ошибка","last":2}))["matches"],
            1
        );
        assert!(r.run("read_log_file", &json!({})).is_err());
        assert!(r
            .run("read_scrollback", &json!({"path":"/tmp/other"}))
            .is_err());
        assert!(r.run("watch_logs", &json!({"seconds":40})).is_err());
        assert!(r
            .run(
                "analyze_logs",
                &json!({"code":"return function(s) os.execute(s) end, function() return '' end"})
            )
            .is_err());
        assert!(Reader::parse("/logs ssh -V /tmp/a x", &crate::tests::test_pane("sh")).is_err());
        assert!(Reader::parse("/logs file ../a x", &crate::tests::test_pane("sh")).is_err());
        assert!(requested("Проанализируй последние 100 000 строк логов"));
        let mut counts = Reader::parse("/logs только число", &crate::tests::test_pane("sh"))
            .unwrap()
            .0;
        counts.snapshot = Some(EVENTS.as_bytes().to_vec());
        let reply = query(&mut counts, "search_logs", json!({"query":"DENIED"}));
        assert_eq!(reply["matches"], 2);
        assert_eq!(reply["rows"], json!([]));
        assert!(counts
            .run("search_logs", &json!({"query":"DENIED","last":1}))
            .is_err());
        let mut tail = Reader::parse(
            "/logs последние 100 000 строк, только число",
            &crate::tests::test_pane("sh"),
        )
        .unwrap()
        .0;
        tail.snapshot = Some(EVENTS.as_bytes().to_vec());
        assert_eq!(
            query(&mut tail, "search_logs", json!({}))["requestedLast"],
            100000
        );
        assert!(reply.get("nextOffset").is_none());
        assert!(counts.run("analyze_logs", &json!({"code":LUA})).is_err());
        assert!(!requested("Проанализируй логи на экране"));
        assert!(requested("Проанализируй логи и сгруппируй ошибки"));
    }
    #[test]
    fn hundred_thousand_lines_and_oversize() {
        let text = "OLD\n".to_owned() + &"ERROR 123\n".repeat(100000);
        let mut r = reader(&text);
        let result = query(
            &mut r,
            "search_logs",
            json!({"last":100000,"query":"ERROR","limit":2}),
        );
        assert_eq!(result["recordsScanned"], 100000);
        assert_eq!(result["matches"], 100000);
        assert_eq!(result["nextOffset"], 2);
        assert_eq!(
            query(&mut r, "analyze_logs", json!({"code":LUA}))["summary"],
            "denied=0 errors=100000"
        );
        let mut r = reader(&"x".repeat(MAX_LINE + 1));
        assert!(r.run("read_scrollback", &json!({})).is_err());
    }
    #[test]
    fn live_rows_skip_old_and_join_wraps() {
        let pane = crate::tests::test_pane("bash");
        pane.terminal.lock().unwrap().advance(b"ERROR old\r\n");
        let mut r = Reader::parse("/logs watch", &pane).unwrap().0;
        let thread = std::thread::spawn(move || query(&mut r, "watch_logs", json!({"seconds":1})));
        std::thread::sleep(Duration::from_millis(100));
        pane.terminal.lock().unwrap().advance(b"ERROR new text\r\n");
        let result = thread.join().unwrap();
        assert_eq!(result["rows"], json!(["1 · ERROR new text"]));
    }

    #[test]
    fn cancelled_and_untrusted_inputs_stop() {
        let mut r = reader("private");
        r.cancel.store(true, Ordering::Relaxed);
        assert!(r.run("read_scrollback", &json!({})).is_err());
        let mut r = reader("secret");
        assert!(r.run("analyze_logs",&json!({"code":"return function(s) while true do end end, function() return 'x' end"})).is_err());
        let mut r = reader("first\nsecond");
        assert_eq!(
            query(&mut r, "read_scrollback", json!({"last":1}))["rows"][0],
            "1 · second"
        );
    }

    #[test]
    #[ignore = "requires a synthetic file with 2^22 records"]
    fn scan_gib() {
        let path = std::env::var("RTERM_LOG_BENCH").unwrap();
        let mut r = reader("");
        r.input = Input::File(path);
        let start = Instant::now();
        let result = query(&mut r, "search_logs", json!({"query":"timeout","limit":1}));
        assert_eq!(result["recordsScanned"], 4194304);
        assert_eq!(result["matches"], 4096);
        println!("1 GiB · {:?}", start.elapsed());
    }

    #[test]
    #[ignore = "contacts the configured model with synthetic data only"]
    fn configured_logs_smoke() {
        let pane = crate::tests::test_pane("sh");
        pane.terminal
            .lock()
            .unwrap()
            .advance(EVENTS.replace('\n', "\r\n").as_bytes());
        let mut p = Panel {
            uid: pane.uid,
            policy: Policy::Free,
            question: "Сколько раз в логах встречается DENIED? Ответь одним числом.".into(),
            ..Default::default()
        };
        p.start_logs(&pane, None);
        let mut approved = false;
        while p.job.is_some() {
            p.poll();
            if let Some(req) = p.controls.as_ref().and_then(|s| s.permission.as_ref()) {
                assert!(req.log_source.is_some());
                println!("{}", req.preview);
                approved = true;
                p.grant_screen(mcp::Grant::Once);
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        println!("{}", p.answer);
        assert!(approved && p.answer.contains('2'));
        assert!(p.proposal.is_none() && !p.auto_pending);
    }

    #[test]
    #[ignore = "tests/rook_logs.py"]
    fn log_mcp_fixture() {
        let pane = crate::tests::test_pane("bash");
        let mut p = Panel {
            uid: pane.uid,
            policy: Policy::Free,
            share_screen: true,
            verify_output: true,
            ..Default::default()
        };
        let root = std::env::var("RTERM_TEST_PROJECT").unwrap();
        for src in [
            format!("file \"{root}/private file.log\""),
            "ssh fixture.invalid /tmp/private.log".into(),
        ] {
            let text = format!("/logs {src} watch");
            let mut reader = Reader::parse(&text, &pane).unwrap().0;
            let file = format!("{root}/private file.log");
            let remote = src.starts_with("ssh ");
            let writer = std::thread::spawn(move || {
                std::thread::sleep(Duration::from_millis(650));
                if remote {
                    assert!(Command::new("ssh")
                        .args(["fixture.invalid", "echo LIVE >>/tmp/private.log"])
                        .status()
                        .unwrap()
                        .success());
                } else {
                    writeln!(
                        std::fs::OpenOptions::new().append(true).open(file).unwrap(),
                        "LIVE"
                    )
                    .unwrap();
                }
            });
            let delta = query(&mut reader, "watch_logs", json!({"seconds":2}));
            writer.join().unwrap();
            assert_eq!(delta["rows"], json!(["1 · LIVE"]));
            p.question = if remote {
                "Проверь логи fixture.invalid:/tmp/private.log LOG_TEST".into()
            } else {
                format!(r#"Проверь логи "{root}/private file.log" LOG_TEST"#)
            };
            assert!(requested(&p.question));
            p.start_logs(&pane, None);
            let start = Instant::now();
            let mut previews = 0;
            while p.job.is_some() {
                p.poll();
                if let Some(req) = p.controls.as_ref().and_then(|s| s.permission.as_ref()) {
                    assert!(req.log_source.is_some());
                    assert!(!req.preview.contains("PRIVATE"));
                    let result: Value = serde_json::from_str(&req.preview).unwrap();
                    assert_eq!(result["recordsScanned"], 100000);
                    if previews == 0 {
                        assert_eq!(result["matches"], 2)
                    } else {
                        assert_eq!(result["summary"], "denied=2 errors=2")
                    }
                    p.grant_screen(mcp::Grant::Once);
                    previews += 1;
                }
                assert!(start.elapsed() < Duration::from_secs(30));
                std::thread::sleep(Duration::from_millis(10));
            }
            assert_eq!(p.answer, "DONE");
            assert_eq!(previews, 2);
            assert!(!p.auto_pending && p.proposal.is_none() && p.controls.is_none());
        }
    }
}
