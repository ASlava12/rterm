use super::*;

pub(super) struct Watch {
    pub generation: u64,
    pub(super) started: Instant,
    pub(super) finished: Option<Instant>,
    changed: Instant,
    stamp: u64,
    next_probe: Instant,
    tmux_sample: Option<String>,
    history_link: Option<bridge::Link>,
    minutes: u64,
    before: String,
    prompt: String,
    receipt: Option<receipt::Receipt>,
}
impl Watch {
    fn new(generation: u64, stamp: u64, started: Instant, before: String, minutes: u64) -> Self {
        Self {
            generation,
            stamp,
            started,
            changed: started,
            finished: None,
            next_probe: started,
            tmux_sample: None,
            history_link: None,
            prompt: last_line(&before).into(),
            receipt: None,
            before,
            minutes,
        }
    }
    fn budget(&self, controls: Option<&controls::Session>) -> (Instant, u64) {
        controls
            .and_then(|s| s.run.started.map(|start| (start, s.run.budget.minutes)))
            .unwrap_or((self.started, self.minutes))
    }
    pub(super) fn remaining(&self, controls: Option<&controls::Session>) -> Duration {
        let (start, minutes) = self.budget(controls);
        Duration::from_secs(minutes * 60).saturating_sub(start.elapsed())
    }
    pub(super) fn status(&self, controls: Option<&controls::Session>) -> String {
        let left = self.remaining(controls).as_secs();
        format!(
            "Без вывода {} с · осталось {}:{:02}",
            self.changed.elapsed().as_secs(),
            left / 60,
            left % 60
        )
    }
}
impl Panel {
    pub(super) fn watch_extension(&self) -> u64 {
        self.watch.as_ref().map_or(0, |w| {
            let (_, minutes) = w.budget(self.controls.as_ref());
            (240u64.saturating_sub(minutes)).min(5)
        })
    }
    pub(super) fn extend_watch(&mut self) {
        let extra = self.watch_extension();
        if let Some(w) = &mut self.watch {
            if let Some(s) = self.controls.as_mut().filter(|s| s.run.started.is_some()) {
                s.run.budget.minutes += extra;
            } else {
                w.minutes += extra;
            }
        }
    }
}
pub(super) struct Input {
    pub app: String,
    pub bytes: Vec<u8>,
}

fn app_name(proc: &str, alt: bool, screen: &str) -> Option<String> {
    let name = proc
        .rsplit('/')
        .next()
        .unwrap_or("")
        .trim_start_matches('-');
    let footer = last_line(screen);
    static RULER: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"\d+,\d+(?:-\d+)?\s+(?:All|Bot|Top|\d+%)$").unwrap()
    });
    if !alt {
        if let Some(prompt) = repl::detect(screen, name) {
            return Some(prompt.app.into());
        }
    }
    if alt
        && (screen
            .lines()
            .next()
            .is_some_and(|s| s.contains("GNU nano"))
            || name == "nano")
    {
        return Some("nano".into());
    }
    if alt
        && (footer == "(END)"
            || footer.ends_with("(END)")
            || footer.starts_with("Manual page ")
            || footer == ":")
        && matches!(name, "" | "ssh" | "less" | "man" | "more")
    {
        return Some("less".into());
    }
    if alt && screen.trim_start().starts_with("top - ") && screen.contains("load average:") {
        return Some("top".into());
    }
    let vim = RULER.is_match(footer)
        || screen.lines().filter(|s| s.trim() == "~").count() >= 3
        || screen.contains("-- INSERT --")
        || screen.contains("VIM - Vi IMproved");
    if matches!(
        name,
        "vim" | "nvim" | "vi" | "view" | "vim.basic" | "vim.tiny"
    ) || alt && vim
    {
        return Some("Vim".into());
    }
    if screen.contains("GNU nano") && alt || name == "nano" {
        return Some("nano".into());
    }
    if alt && (screen.contains("htop") || screen.contains("F10Quit")) {
        return Some("htop".into());
    }
    if matches!(
        name,
        "less" | "more" | "htop" | "top" | "man" | "lazygit" | "btop" | "mc" | "fzf"
    ) {
        return Some(name.into());
    }
    alt.then(|| "TUI".into())
}
// A remote program can show only a filename or buffer contents. Keep the
// checked executable as a hint only while the alternate screen is active.
fn launched_program(command: &str) -> Option<String> {
    let name = command.split_whitespace().next()?.rsplit('/').next()?;
    match name {
        "vi" | "vim" | "nvim" | "view" | "vim.basic" | "vim.tiny" => Some("Vim".into()),
        "nano" | "less" | "more" | "man" | "htop" | "top" | "btop" | "fzf" | "mc" | "lazygit" => {
            Some(name.into())
        }
        _ => repl::program(name).map(str::to_owned),
    }
}
pub(super) fn detect_for(
    p: screen::Target<'_>,
    session: Option<&controls::Session>,
) -> Option<String> {
    let app = detect_target(p);
    if let Some(hint) = session
        .and_then(|s| s.launched.as_deref())
        .and_then(repl::program)
    {
        if matches!(app.as_deref(), None | Some("REPL")) {
            if let Some(prompt) = p.text().and_then(|screen| repl::detect(&screen, hint)) {
                return Some(prompt.app.into());
            }
        }
    }
    if app.as_deref() == Some("TUI") {
        if let Some(name) = session.and_then(|s| s.launched.as_ref()) {
            return Some(name.clone());
        }
    }
    app
}
use screen::inner;
pub(super) fn tmux_id(p: &crate::Pane) -> Option<u64> {
    p.tmux_key.as_ref()?;
    let term = p.terminal.lock().ok()?;
    Some(inner(&term)?.id)
}
pub(super) fn ready_tmux(p: &crate::Pane) -> Option<u64> {
    tmux_id(p).filter(|&id| p.tmux_ready(id))
}
pub(super) fn same_target(p: &crate::Pane, expected: Option<u64>) -> bool {
    if p.tmux_key.is_none() {
        return expected.is_none();
    }
    expected.is_some_and(|id| tmux_id(p) == Some(id) && p.tmux_ready(id))
}
pub(super) fn alternate(p: &crate::Pane, t: &rterm_core::Terminal) -> bool {
    if p.tmux_key.is_none() {
        t.is_on_alt_screen()
    } else {
        inner(t).map_or(true, |state| state.alt)
    }
}
pub(super) fn detect(p: &crate::Pane) -> Option<String> {
    detect_target(p.into())
}
fn detect_target(p: screen::Target<'_>) -> Option<String> {
    if p.tmux_key.is_some() {
        let Some(snapshot) = p.snapshot() else {
            return Some("TUI".into());
        };
        return app_name(snapshot.command.as_deref()?, snapshot.alt, &snapshot.text);
    }
    let proc = p
        .last_foreground_process
        .lock()
        .ok()?
        .clone()
        .unwrap_or_default();
    let alt = p.terminal.lock().ok()?.is_on_alt_screen();
    let text = p.text().unwrap_or_default();
    app_name(&proc, alt, &text)
}
pub(super) fn launch_vim(question: &str) -> Option<String> {
    static OPEN: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(r"(?i)^\s*(?:зайди\s+в|открой|запусти|open)\s+vim\s+(?:и|and)\s+(?:напиши|вставь|введи|type|insert)\s+(.+)$").unwrap()
    });
    let text = OPEN.captures(question)?.get(1)?.as_str();
    (!text.chars().any(char::is_control)).then(|| text.to_owned())
}
fn input(app: &str, question: &str) -> Option<(String, Input)> {
    let q = question.trim();
    let lower = q.to_lowercase();
    if app == "Vim" && actions::explicit_discard(q, app) {
        return actions::exit(app, true, "").ok();
    }
    let result = |title: String, bytes: Vec<u8>| {
        Some((
            title,
            Input {
                app: app.into(),
                bytes,
            },
        ))
    };
    if matches!(app, "Vim" | "nano") {
        let text = q.split_once(char::is_whitespace).and_then(|(verb, text)| {
            matches!(
                verb.to_lowercase().as_str(),
                "напиши" | "вставь" | "введи" | "type" | "insert"
            )
            .then_some(text.trim())
        });
        if let Some(text) = text.filter(|s| !s.is_empty() && !s.chars().any(char::is_control)) {
            let bytes = if app == "Vim" {
                format!("\x1ba{text}\x1b").into_bytes()
            } else {
                text.as_bytes().to_vec()
            };
            return result(format!("{app} · Вставить текст\n{text}"), bytes);
        }
    }
    let bytes: &[u8] = match lower.as_str() {
        "вверх" | "up" => b"\x1b[A",
        "вниз" | "down" => b"\x1b[B",
        "влево" | "left" => b"\x1b[D",
        "вправо" | "right" => b"\x1b[C",
        "страницу вниз" | "page down" => b"\x1b[6~",
        "страницу вверх" | "page up" => b"\x1b[5~",
        "esc" | "нажми esc" => b"\x1b",
        "в начало" if app == "Vim" => b"\x1bgg",
        "в конец" if app == "Vim" => b"\x1bG",
        "выйди" | "закрой" if matches!(app, "less" | "more" | "man" | "top" | "htop") => {
            b"q"
        }
        _ => return None,
    };
    result(format!("{app} · {q}"), bytes.to_vec())
}

fn last_line(text: &str) -> &str {
    text.trim_end().lines().last().unwrap_or("").trim()
}
fn prompt(s: &str) -> bool {
    !s.is_empty() && s.len() < 256 && s.ends_with(['$', '#', '%', '>', '❯', '➜'])
}
pub(super) fn at_prompt(screen: &str) -> bool {
    let line = last_line(screen);
    if repl::detect(screen, "").is_some() {
        return false;
    }
    shell::prompt_status(line).is_some()
        || prompt(line) && !matches!(line, ">" | ">>" | ">>>") && !line.ends_with("?>")
}
pub(super) fn disconnected(output: &str) -> bool {
    output.lines().any(|line| {
        let l = line.trim().to_ascii_lowercase();
        l.starts_with("connection to ")
            && (l.ends_with(" closed.") || l.contains("closed by remote host"))
            || l.starts_with("client_loop: send disconnect:")
            || l.starts_with("connection reset by ")
    })
}
pub(super) fn auth_prompt(text: &str) -> bool {
    let line = last_line(text).to_lowercase();
    line.ends_with("password:")
        || line.ends_with("пароль:")
        || line.contains("enter passphrase for key")
        || line.contains("are you sure you want to continue connecting")
        || line.ends_with("verification code:")
}
fn remote_prompt(screen: &str, previous: &str) -> bool {
    let line = last_line(screen);
    let same_shell = shell::prompt_status(previous)
        .zip(shell::prompt_status(line))
        .is_some_and(|(a, b)| a.0 == b.0);
    !same_shell
        && line != previous
        && at_prompt(screen)
        && !screen.trim_end().lines().rev().take(3).any(disconnected)
}
// Anchor to the echoed prompt, not to an arbitrary occurrence of the
// command in its own output. A scroll can remove the echo entirely.
fn visible_output<'a>(before: &str, after: &'a str, command: &str) -> &'a str {
    let same = before
        .lines()
        .zip(after.lines())
        .take_while(|(a, b)| a == b)
        .count();
    let offset = after
        .split_inclusive('\n')
        .take(same)
        .map(str::len)
        .sum::<usize>();
    let changed = &after[offset..];
    let prompt = last_line(before);
    if !prompt.is_empty() {
        let mut lines = changed.split_inclusive('\n');
        while let Some(line) = lines.next() {
            if line
                .trim()
                .strip_prefix(prompt)
                .is_some_and(|tail| tail.trim() == command)
            {
                return &after[after.len() - lines.map(str::len).sum::<usize>()..];
            }
        }
    }
    changed
}
fn observation(text: &str, previous: &str, app: Option<&str>) -> Option<String> {
    if let Some(app) = app {
        return Some(format!("Открыта программа · {app}"));
    }
    let current = last_line(text);
    if matches!(current, ">" | ">>" | ">>>") {
        return None;
    }
    if !prompt(current) && (current.is_empty() || current != previous) {
        return None;
    }
    let output = text.trim_end().strip_suffix(current).unwrap_or(text);
    Some(
        output_error(output)
            .unwrap_or("Оболочка снова готова · код выхода неизвестен")
            .into(),
    )
}

fn command_result(
    turn: &Turn,
    output: &str,
    previous: &str,
    app: Option<&str>,
    ssh: bool,
) -> serde_json::Value {
    // The full screen is supplied separately. Exclude an ordinary shell
    // prompt from proof. A changed SSH prompt is a connection signal.
    let shell = app.is_none() && !ssh;
    let evidence = if shell && (at_prompt(output) || last_line(output) == previous) {
        output
            .trim_end()
            .strip_suffix(last_line(output))
            .unwrap_or(output)
    } else {
        output
    };
    let error = if shell && turn.exit.is_none() {
        output_error(evidence)
    } else {
        None
    };
    let mut delta = evidence.to_owned();
    truncate_screen(&mut delta);
    serde_json::json!({
        "command":turn.answer,
        "exitCode":turn.exit.map(|e|e.0),
        "observation":turn.observation,
        "application":app,
        "visibleOutput":delta,
        "errorHint":error,
    })
}

fn output_error(output: &str) -> Option<&'static str> {
    for line in output.lines().rev() {
        let l = line.to_lowercase();
        if l.contains("command not found")
            || l.contains("not found, but can be installed")
            || l.contains("команда не найдена")
            || l.ends_with(": not found")
        {
            return Some("Ошибка · команда не найдена");
        }
        if [
            "permission denied",
            "no such file or directory",
            "connection refused",
            "fatal:",
            "error:",
            "отказано в доступе",
        ]
        .iter()
        .any(|e| l.contains(e))
        {
            return Some("В выводе обнаружена ошибка");
        }
    }
    None
}

impl Panel {
    pub(super) fn prepare_interaction(&mut self, app: &str, policy: Policy) -> bool {
        if policy == Policy::ReadOnly {
            return false;
        }
        let Some((title, action)) = input(app, &self.question) else {
            return false;
        };
        self.begin_turn();
        self.interaction = Some(action);
        self.answer = title.clone();
        self.proposal = Some(title);
        self.auto_pending = policy.auto() && app != "TUI";
        true
    }

    pub(super) fn accepts_input(&self, p: screen::Target<'_>, delivery: Delivery) -> bool {
        let automatic = delivery == Delivery::Automatic;
        p.same(self.tmux_id)
            && p.rook_generation() == self.input_generation
            && p.io.foreground_pgid() == self.foreground
            && !self.controls.as_ref().is_some_and(|s| s.remote_changed(p))
            && p.alive.load(Ordering::Relaxed)
            && self.controls.as_ref().map_or_else(
                || p.stamp() == self.output_ms,
                |s| {
                    (s.insertion.is_none() && p.tmux_key.is_none() && p.stamp() == self.output_ms)
                        || s.unchanged(p)
                },
            )
            && if let Some(action) = &self.interaction {
                (self.controls.is_none() || self.task_access())
                    && !(self.controls.is_none()
                        && matches!(action.app.as_str(), "nano" | "Vim")
                        && p.text().is_some_and(|text| {
                            matches!(
                                actions::editor_state(&action.app, &text),
                                Some("dialog" | "save_confirmation")
                            )
                        }))
                    && delivery != Delivery::Insert
                    && detect_for(p, self.controls.as_ref())
                        .as_deref()
                        .unwrap_or("")
                        == action.app
                    && p.alternate().is_some_and(|alt| {
                        self.controls.as_ref().map_or(alt, |s| {
                            alt == s.alt
                                && (!automatic
                                    || if s.raw {
                                        self.policy == Policy::Free && s.policy == Policy::Free
                                    } else {
                                        alt
                                    })
                        })
                    })
            } else {
                p.rook_empty()
                    && p.text().is_some_and(|screen| !auth_prompt(&screen))
                    && detect_target(p).is_none()
                    && p.alternate() == Some(false)
                    && (p.tmux_key.is_none() || p.text().is_some_and(|s| at_prompt(&s)))
            }
    }

    pub(super) fn deliver(&mut self, app: &App, delivery: Delivery) -> bool {
        if !self.check_budget() {
            return false;
        }
        let automatic = delivery == Delivery::Automatic;
        let Some(cmd) = &self.proposal else {
            return false;
        };
        if automatic != self.auto_pending
            || automatic && !self.policy.auto()
            || !automatic && !self.review_visible
            || self.policy == Policy::ReadOnly
        {
            return false;
        }
        let pane = app
            .find_pane_indices_by_uid(self.uid)
            .and_then(|(t, i)| app.tabs[t].pane_at(i));
        let Some(p) = pane.filter(|p| {
            (automatic
                || app
                    .focused_pane()
                    .is_some_and(|active| active.uid == self.uid)
                    && app.window_focused
                    && self.focused
                    && self.visible
                    && app.rook_available())
                && !app.broadcast_input
                && self.accepts_input((*p).into(), delivery)
        }) else {
            self.remember_task("Ввод в терминале изменился.");
            self.finish_turn("Отправка остановлена · терминал, ввод или программа изменились. Проверьте исходную панель.");
            return false;
        };
        if let Some(action) = &self.interaction {
            if action.app.is_empty() {
                p.send_input(&action.bytes);
                self.input_generation = p.rook_generation();
            } else {
                p.io.write_input(&action.bytes);
            }
            self.input_sent();
            return true;
        }
        let before = live_text(p).unwrap_or_default();
        if delivery != Delivery::Insert {
            self.activity.push("run_command · отправляю команду");
        }
        let (bytes, receipt) =
            receipt::Receipt::prepare(cmd, delivery, &before, self.report_status);
        let started = Instant::now();
        p.send_input(&bytes);
        self.command_sent(delivery, before, p.rook_generation(), receipt, started);
        true
    }

    pub(super) fn command_sent(
        &mut self,
        delivery: Delivery,
        before: String,
        generation: u64,
        receipt: Option<receipt::Receipt>,
        now: Instant,
    ) {
        let cmd = self.proposal.as_ref().expect("checked command");
        let mut controls = if delivery != Delivery::Insert && self.task_access() {
            self.controls.take()
        } else {
            None
        };
        if let Some(session) = &mut controls {
            session.launched = launched_program(cmd);
            session.run.checking = false;
            session.steps.push(cmd.clone());
        }
        if receipt.is_some() {
            self.activity.push("Проверка кода выхода · метки printf");
        }
        self.finish_turn(match delivery {
            Delivery::Insert => "Вставлено · нажмите Enter в терминале для запуска",
            _ => "Команда отправлена",
        });
        self.controls = controls;
        if delivery != Delivery::Insert {
            if let Some(turn) = self.history.back_mut() {
                turn.waiting = Some(generation);
            }
            self.activity.push("Жду вывода терминала");
            let mut watch =
                Watch::new(generation, self.output_ms, now, before, self.budget.minutes);
            watch.receipt = receipt;
            self.watch = Some(watch);
        }
    }

    pub(super) fn observe(&mut self, app: &App) {
        if self.watch.is_none() {
            return;
        }
        let pane = app
            .find_pane_indices_by_uid(self.uid)
            .and_then(|(t, i)| app.tabs[t].pane_at(i));
        self.observe_pane(pane, app.broadcast_input, app.waker.clone());
    }

    fn observe_pane(
        &mut self,
        pane: Option<&crate::Pane>,
        broadcast: bool,
        wake: Option<crate::Waker>,
    ) {
        self.observe_target(pane.map(Into::into), broadcast, wake);
    }

    pub(super) fn observe_target(
        &mut self,
        pane: Option<screen::Target<'_>>,
        broadcast: bool,
        wake: Option<crate::Waker>,
    ) {
        let Some(mut watch) = self.watch.take() else {
            return;
        };
        let allow_followup = self.task_access();
        let Some(turn) = self.history.back_mut() else {
            return;
        };
        let Some(p) = pane.filter(|p| p.uid == self.uid && p.alive.load(Ordering::Relaxed)) else {
            turn.waiting = None;
            turn.observation = "Исходный терминал закрыт".into();
            self.pause_task("Терминал закрыт. Результат команды не подтверждён.");
            return;
        };
        if p.tmux_key.is_some() && !p.same(self.tmux_id) {
            turn.waiting = None;
            turn.observation = "Проверка остановлена · панель tmux изменилась".into();
            self.pause_task(
                "Вернитесь в исходную панель tmux. Запущенная команда может продолжать работу.",
            );
            return;
        }
        if p.rook_generation() != watch.generation {
            turn.waiting = None;
            turn.observation = "Проверка остановлена · ввод в терминале изменился".into();
            self.pause_task("Ввод в исходном терминале изменился.");
            return;
        }
        let stamp = p.stamp();
        if p.tmux_key.is_none() && stamp != watch.stamp {
            watch.changed = Instant::now();
            watch.stamp = stamp;
        }
        if watch.remaining(self.controls.as_ref()).is_zero() {
            turn.waiting = None;
            turn.observation = "Лимит ожидания исчерпан · команда может ещё выполняться".into();
            self.pause_task("Достигнут лимит времени. Проверьте терминал.");
            return;
        }
        if self.controls.as_ref().is_some_and(|s| s.remote_changed(p)) {
            turn.waiting = None;
            turn.observation = "SSH-соединение изменилось".into();
            self.end_controls("SSH-соединение изменилось. Следующая команда не отправлена.");
            return;
        }
        // A quiet build can run for hours. Limit full screen reads while idle,
        // but handle a real exit even when output continues to stream.
        let quiet = Duration::from_millis(450);
        let settling = watch.finished.map_or_else(
            || {
                (turn.exit.is_none() || watch.history_link.is_some())
                    && (watch.changed.elapsed() < quiet || Instant::now() < watch.next_probe)
            },
            |received| watch.changed.elapsed() < quiet && received.elapsed() < quiet,
        );
        if settling {
            self.watch = Some(watch);
            return;
        }
        watch.next_probe = Instant::now() + Duration::from_millis(500);
        let Some(screen::Snapshot {
            mut text,
            physical_width,
            ..
        }) = p.snapshot().filter(|s| s.id == self.tmux_id)
        else {
            turn.waiting = None;
            self.pause_task("Не удалось прочитать исходную панель.");
            return;
        };
        // A busy sibling and the tmux status clock also bump last_output_ms.
        // Confirm two identical samples of this pane only.
        if p.tmux_key.is_some() && watch.tmux_sample.as_ref() != Some(&text) {
            watch.tmux_sample = Some(text);
            watch.changed = Instant::now();
            self.watch = Some(watch);
            return;
        }
        let current_app = detect_for(p, self.controls.as_ref());
        let output = if current_app.is_some() {
            &text[..]
        } else {
            visible_output(&watch.before, &text, &turn.answer)
        };
        if self.controls.is_some() && current_app.is_none() && disconnected(output) {
            turn.waiting = None;
            turn.observation = "SSH-соединение закрыто".into();
            self.end_controls("SSH-соединение закрыто. Следующая команда не отправлена.");
            return;
        }
        if current_app.is_none() && auth_prompt(&text) && text != watch.before {
            turn.waiting = None;
            turn.observation = "Требуется ручная авторизация в терминале".into();
            self.pause_task("Требуется ручная авторизация в терминале.");
            return;
        }
        let ssh = turn
            .answer
            .split_whitespace()
            .next()
            .is_some_and(|s| s.rsplit('/').next() == Some("ssh"));
        let mut measured = None;
        let mut tmux_log = None;
        if let Some(tag) = watch.receipt.as_ref().filter(|_| current_app.is_none()) {
            let Some((code, data, clipped)) = tag.parse_pane(&text, physical_width) else {
                // A prompt-like log line is not completion. If the original
                // prompt persists without proof, pause instead of guessing.
                if text != watch.before
                    && last_line(&text) == watch.prompt
                    && watch.changed.elapsed() >= Duration::from_secs(5)
                {
                    turn.waiting = None;
                    turn.exit = None;
                    turn.observation = "Метка кода выхода не найдена".into();
                    self.pause_task("Не удалось подтвердить код выхода. Проверьте вывод и тип оболочки. Команда не повторялась.");
                    return;
                }
                self.watch = Some(watch);
                return;
            };
            if turn.exit.is_some_and(|(osc, _)| osc != code) {
                turn.waiting = None;
                turn.exit = None;
                turn.observation = "Коды выхода не совпали".into();
                self.pause_task(
                    "Оболочка и метка команды сообщили разные коды выхода. Проверьте терминал.",
                );
                return;
            }
            // Pin the observed status while the separate history channel
            // runs. A conflicting marker on the next sample must stop us.
            turn.exit.get_or_insert((code, None));
            if clipped
                && code != 0
                && !broadcast
                && allow_followup
                && self.controls.is_some()
                && self.share_screen
                && self.verify_output
                && self.share_errors
            {
                if let Some((id, route)) = self.tmux_id.zip(p.tmux_route.as_ref()) {
                    if watch.history_link.is_none() {
                        self.activity.push("tmux · ищу начало вывода команды");
                        watch.history_link =
                            bridge::Link::history(route.clone(), id, tag.id(), code, wake.clone());
                    }
                    match watch
                        .history_link
                        .as_mut()
                        .ok_or(())
                        .and_then(bridge::Link::poll_log)
                    {
                        Ok(None) => {
                            self.watch = Some(watch);
                            return;
                        }
                        Ok(Some(output)) => tmux_log = Some(output),
                        Err(()) => self.activity.push("tmux · доступен только видимый вывод"),
                    }
                }
            }
            measured = Some(data);
        }
        let tag = shell::prompt_status(last_line(&text));
        if shell::visible_hook(&turn.question, p.tmux_key.is_some())
            && text != watch.before
            && current_app.is_none()
            && tag.is_some()
        {
            turn.waiting = None;
            turn.observation = "Код выхода виден в приглашении оболочки".into();
            return;
        }
        if shell::hook(&turn.question).is_some()
            && watch.finished.is_none()
            && turn.exit.is_none()
            && text != watch.before
            && (at_prompt(&text) || last_line(&text).ends_with("[rt:$$:$?]"))
        {
            turn.waiting = None;
            turn.observation = "Метки не получены. Проверьте тип оболочки.".into();
            return;
        }
        // A log line ending in '#' or '$' cannot finish an integrated command.
        if !ssh
            && p.tmux_key.is_none()
            && watch.finished.is_none()
            && current_app.is_none()
            && turn.exit.is_none()
            && p.terminal
                .lock()
                .is_ok_and(|t| t.command_started_since(watch.started))
        {
            self.watch = Some(watch);
            return;
        }
        if turn.exit.is_none() && watch.finished.is_none() {
            // The prompt before dispatch must identify the same shell.
            // When tagged, ignore prompt-like log lines until it returns.
            if let Some((pid, _)) = shell::prompt_status(&watch.prompt).filter(|(pid, _)| {
                current_app.is_none() && (!ssh || tag.is_some_and(|(id, _)| id == *pid))
            }) {
                let Some((_, code)) = tag.filter(|(id, _)| *id == pid && text != watch.before)
                else {
                    self.watch = Some(watch);
                    return;
                };
                turn.exit = Some((code, None));
                turn.observation = "Код из приглашения оболочки".into();
            } else {
                let note = if text != watch.before {
                    observation(output, &watch.prompt, current_app.as_deref())
                } else {
                    None
                };
                if let Some(note) = note {
                    turn.observation = note;
                } else {
                    self.watch = Some(watch);
                    return;
                }
            }
        }
        turn.waiting = None;
        if let Some(session) = &mut self.controls {
            if !allow_followup || broadcast || !p.alive.load(Ordering::Relaxed) {
                self.controls = None;
                return;
            }
            if ssh
                && (watch.finished.is_some()
                    || turn.exit.is_some()
                    || current_app.is_some()
                    || !remote_prompt(&text, &watch.prompt))
            {
                self.end_controls("Вход по SSH не подтверждён. Следующая команда не отправлена.");
                return;
            }
            if ssh {
                session.remote = p.io.foreground_pgid();
            }
            session.shell_prompt = current_app
                .as_deref()
                .and_then(repl::program)
                .map(|_| watch.prompt.clone());
            session.app_shell_pid = current_app
                .as_ref()
                .and_then(|_| shell::prompt_status(&watch.prompt))
                .map(|(pid, _)| pid);
            let mut result =
                command_result(turn, output, &watch.prompt, current_app.as_deref(), ssh);
            if let Some(data) = measured {
                let mut visible = data.to_owned();
                truncate_screen(&mut visible);
                result["visibleOutput"] = visible.into();
            }
            if current_app.is_none() && !ssh {
                let marked = if p.tmux_key.is_none() && p.remote.is_none() {
                    p.terminal.lock().ok().and_then(|t| {
                        let rows = if let Some(tag) = &watch.receipt {
                            tag.output_rows(&t, turn.exit?.0)?
                        } else {
                            t.output_rows(watch.started, watch.finished?)?
                        };
                        Some(terminal_output::Output::marked(&t, rows))
                    })
                } else {
                    tmux_log.map(Some)
                };
                if self.share_screen
                    && self.verify_output
                    && self.share_errors
                    && marked
                        .as_ref()
                        .and_then(Option::as_ref)
                        .is_some_and(|o| o.attach_errors(&mut result))
                {
                    self.activity
                        .push("Передаю строки с ошибками из вывода команды");
                }
                turn.output =
                    marked.unwrap_or_else(|| terminal_output::Output::from_result(&result));
            }
            session.last_result = Some(result);
            if let Some(result) = &session.last_result {
                session.run.record(session.steps.len(), result);
            }
            self.activity
                .push("Проверяю результат команды перед следующим шагом");
            self.source = turn.source;
            self.application = current_app;
            self.resume_target(p, wake);
            return;
        }
        if let Some(name) = current_app.as_deref() {
            if !broadcast && self.policy != Policy::ReadOnly && p.alternate() == Some(true) {
                let question = turn.question.clone();
                if name == "Vim" && turn.answer == "vim" {
                    if let Some(text) = launch_vim(&question) {
                        let draft = std::mem::replace(&mut self.question, format!("Вставь {text}"));
                        self.application = Some(name.into());
                        self.foreground = p.io.foreground_pgid();
                        self.input_generation = watch.generation;
                        self.output_ms = stamp;
                        self.prepare_interaction(name, self.policy);
                        self.question = draft;
                        return;
                    }
                }
            }
        }
        if !matches!(turn.source, Some(Source::Screen))
            || !self.share_screen
            || !self.verify_output
            || self.job.is_some()
            || self.project.is_some()
        {
            return;
        }
        truncate_screen(&mut text);
        if text.is_empty() {
            return;
        }
        self.sent="Проверь результат последней команды по выводу. Объясни, достигнута ли цель, и разберись с ошибками без запуска команд.".into();
        self.application = current_app;
        self.source = Some(Source::Screen);
        self.start_request(Policy::ReadOnly, request_bytes(self, Some(&text)), wake);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn watching(pane: &crate::Pane, seconds: u64) -> Panel {
        let mut panel = Panel {
            uid: pane.uid,
            sent: "build".into(),
            answer: "make".into(),
            question: "следующий вопрос".into(),
            ..Default::default()
        };
        panel.finish_turn("sent");
        let generation = pane.rook_generation();
        panel.history.back_mut().unwrap().waiting = Some(generation);
        panel.watch = Some(Watch::new(
            generation,
            0,
            Instant::now() - Duration::from_secs(seconds),
            "$\n".into(),
            15,
        ));
        panel
    }

    #[test]
    fn failed_receipt_never_continues_or_displays_a_successful_osc_status() {
        for conflict in [true, false] {
            let pane = crate::tests::test_pane("ssh");
            let mut panel = watching(&pane, 7);
            let (bytes, tag) = receipt::Receipt::prepare("make", Delivery::Automatic, "$", true);
            panel.watch.as_mut().unwrap().receipt = tag;
            panel.history[0].exit = Some((0, None));
            let line = String::from_utf8(bytes).unwrap();
            let id = line.split_once('[').unwrap().1.split_once(']').unwrap().0;
            let end = if conflict {
                format!("[{id}:1]")
            } else {
                "[old:0]".to_string()
            };
            pane.terminal
                .lock()
                .unwrap()
                .advance(format!("$ make\r\n[{id}]\r\n\r\n{end}\r\n$ ").as_bytes());
            panel.observe_pane(Some(&pane), false, None);
            assert!(panel.history[0].exit.is_none());
            assert!(!panel.watching() && panel.job.is_none() && panel.proposal.is_none());
            assert!(panel.answer.contains(if conflict {
                "разные коды"
            } else {
                "подтвердить код"
            }));
        }
    }

    #[test]
    fn managed_tmux_exposes_inner_app_and_stops_on_ambiguous_targets() {
        let mut p = crate::tests::test_pane("ssh");
        p.tmux_key = Some("lab".into());
        let paint = |status: &str| {
            let mut term = p.terminal.lock().unwrap();
            term.resize(rterm_core::Size { cols: 48, rows: 6 });
            term.advance(
                format!("\x1b[?1049h\x1b[2J\x1b[Hhost$ \x1b[6;1H{status}\x1b[1;7H").as_bytes(),
            );
        };
        paint(" tty %7 48x5+0+0/48x5  ·  bash  ·  work");
        assert_eq!(detect(&p), None);
        assert!(at_prompt(&live_text(&p).unwrap()));
        assert!(!live_text(&p).unwrap().contains("tty"));
        let mut s = controls::Session::default();
        s.tmux_id = tmux_id(&p);
        assert!(!s.remote_changed((&p).into()));
        paint(" app %7 48x5+0+0/48x5  ·  vim  ·  work");
        assert_eq!(detect(&p).as_deref(), Some("Vim"));
        assert!(!s.remote_changed((&p).into()));
        for mode in ["split", "copy", "keys", "sync", "missing"] {
            paint(&format!(" {mode} %7 48x5+0+0/48x5  ·  sh  ·  work"));
            assert!(s.remote_changed((&p).into()));
            assert_eq!(detect(&p).as_deref(), Some("TUI"));
        }
        paint(" tty %8 48x5+0+0/48x5  ·  bash  ·  work");
        assert!(s.remote_changed((&p).into()));
    }

    #[test]
    fn shell_result_excludes_prompt_and_distinguishes_diagnostics() {
        let pane = crate::tests::test_pane("ssh");
        let mut panel = watching(&pane, 1);
        let turn = &mut panel.history[0];
        let prompt = "root@server:~#";
        let result = |text, app, ssh| command_result(turn, text, prompt, app, ssh);
        assert_eq!(result(prompt, None, false)["visibleOutput"], "");
        assert_eq!(result(prompt, None, true)["visibleOutput"], prompt);
        assert_eq!(result(prompt, Some("Vim"), false)["visibleOutput"], prompt);
        let text = "kubectl: command not found\nroot@server:~# ";
        let missing = result(text, None, false);
        assert_eq!(missing["visibleOutput"], "kubectl: command not found");
        assert!(task::Run::failure(Some(&missing))
            .unwrap()
            .contains("не найдена"));
        turn.exit = Some((0, None));
        let logs = command_result(turn, text, prompt, None, false);
        assert!(task::Run::failure(Some(&logs)).is_none());
    }

    #[test]
    #[ignore = "run with tests/rook_verification.py"]
    fn terminal_verification_round_trip() {
        for expanded in [false, true] {
            verify_build(expanded);
        }
    }

    fn verify_build(expanded: bool) {
        let pane = crate::tests::test_pane("ssh");
        let mut panel = watching(&pane, 2);
        let mut session = controls::Session::default();
        session.goal = if expanded {
            "BUILD_DIAGNOSE"
        } else {
            "BUILD_CHECK"
        }
        .into();
        panel.share_screen = expanded;
        panel.verify_output = expanded;
        panel.share_errors = expanded;
        session.policy = Policy::Autonomous;
        session.temporary = !expanded;
        session.steps.push("make".into());
        panel.policy = session.policy;
        panel.controls = Some(session);
        let mut t = pane.terminal.lock().unwrap();
        t.resize(rterm_core::Size { cols: 80, rows: 8 });
        let log = format!("PRIVATE_PREVIOUS\r\n$ make\r\n\x1b]133;C\x07failed FIRST\r\nerror[E0308]: TYPE_MISMATCH\r\n{}PRIVATE_OTHER_PAGE\r\n{}failed\r\n\x1b]133;D;2\x07\x1b]133;A\x07$ ",
            "строка теста\r\n".repeat(400), "next\r\n".repeat(20));
        t.advance(log.as_bytes());
        let finish = t.take_command_finishes()[0];
        drop(t);
        panel.shell_finish(pane.uid, pane.rook_generation(), finish);
        panel.observe_pane(Some(&pane), false, None);
        let start = Instant::now();
        for pass in 0..2 {
            assert!(panel.job.is_some(), "{}", panel.answer);
            while panel.job.is_some() {
                assert!(start.elapsed() < Duration::from_secs(20));
                panel.poll();
                std::thread::sleep(Duration::from_millis(10));
            }
            if expanded {
                assert!(
                    panel.answer.contains("Диагностика") && panel.answer.contains("TYPE_MISMATCH"),
                    "{}",
                    panel.answer
                );
                assert!(panel.controls.is_none() && panel.proposal.is_none());
                assert!(!request_body(&panel, None)
                    .to_string()
                    .contains("TYPE_MISMATCH"));
                return;
            }
            if pass == 0 {
                assert!(
                    panel.proposal.is_none() && panel.watching(),
                    "{}",
                    panel.answer
                );
                panel.resume_controls(&pane, None);
            }
        }
        assert_eq!(panel.proposal.as_deref(), Some("pwd"), "{}", panel.answer);
        assert_eq!(panel.history.len(), 1);
        let output = panel.history[0].output.as_ref().unwrap();
        assert!(output.text.starts_with("failed FIRST"));
        assert!(output.text.contains("PRIVATE_OTHER_PAGE"));
        assert!(output.text.ends_with("failed"));
        assert!(!output.text.contains("PRIVATE_PREVIOUS"));
        let id = output.id;
        pane.terminal
            .lock()
            .unwrap()
            .advance(b"\r\nPRIVATE_LIVE_SCREEN");
        panel.question = "PRIVATE_NEXT_DRAFT".into();
        panel.inspect_output(id);
        panel.inspector.as_mut().unwrap().test_question();
        assert_eq!(panel.proposal.as_deref(), Some("pwd"));
        assert_eq!(panel.question, "PRIVATE_NEXT_DRAFT");
        assert_eq!(panel.history.len(), 1);
    }

    #[test]
    fn long_integrated_build_waits_for_real_exit_across_chat_switch() {
        let pane = crate::tests::test_pane("ssh");
        let other = crate::tests::test_pane("bash");
        let mut panel = watching(&pane, 186);
        assert!(!panel.visible && !panel.focused);
        pane.terminal
            .lock()
            .unwrap()
            .advance(b"\x1b]133;C\x07progress #");
        panel.observe_pane(Some(&pane), false, None);
        assert!(panel.watching());
        panel.shell_exit(other.uid, pane.rook_generation(), 0, None);
        assert!(panel.history[0].exit.is_none());
        let mut terminal = pane.terminal.lock().unwrap();
        terminal.advance(b"\r\n\x1b]133;D;37\x07$ ");
        let finish = terminal.take_command_finishes()[0].exit_code;
        drop(terminal);
        panel.shell_exit(pane.uid, pane.rook_generation(), finish, Some(186000));
        panel.observe_pane(Some(&pane), false, None);
        assert_eq!(panel.history[0].exit, Some((37, Some(186000))));
        assert!(!panel.busy());
        assert_eq!(panel.question, "следующий вопрос");
    }

    #[test]
    fn quiet_unmarked_build_obeys_budget_and_extension() {
        let pane = crate::tests::test_pane("ssh");
        pane.terminal.lock().unwrap().advance(b"building");
        let mut panel = watching(&pane, 901);
        panel.observe_pane(Some(&pane), false, None);
        assert!(!panel.watching() && panel.history[0].waiting.is_none());
        assert!(panel.history[0].observation.contains("Лимит"));
        let mut panel = watching(&pane, 895);
        panel.extend_watch();
        assert_eq!(panel.watch.as_ref().unwrap().minutes, 20);
        assert_eq!(panel.budget.minutes, 15);
        panel.watch.as_mut().unwrap().started -= Duration::from_secs(10);
        panel.observe_pane(Some(&pane), false, None);
        assert!(panel.watching());
        pane.terminal.lock().unwrap().advance(b"\r\n$ ");
        panel.watch.as_mut().unwrap().next_probe = Instant::now();
        panel.observe_pane(Some(&pane), false, None);
        assert!(!panel.watching());
        assert!(panel.history[0].exit.is_none());
        assert!(panel.history[0].observation.contains("неизвестен"));
    }

    #[test]
    fn extend_active_budget_and_pause_on_manual_input() {
        let pane = crate::tests::test_pane("ssh");
        let mut panel = watching(&pane, 90);
        let mut session = controls::Session::default();
        session.goal = "test".into();
        session.policy = Policy::Autonomous;
        session.run.started = Some(Instant::now() - Duration::from_secs(119));
        session.run.budget.minutes = 2;
        panel.controls = Some(session);
        panel.extend_watch();
        assert_eq!(panel.controls.as_ref().unwrap().run.budget.minutes, 7);
        assert_eq!(panel.budget.minutes, 15);
        pane.send_input(b"x");
        panel.observe_pane(Some(&pane), false, None);
        assert!(!panel.busy() && panel.history[0].waiting.is_none());
        assert_eq!(panel.paused.unwrap().goal, "test");
    }

    #[test]
    fn missing_code_and_stale_markers_never_report_success() {
        for marker in [b"\x1b]133;D\x07".as_slice(), b"\x1b]633;D;bad\x07"] {
            let pane = crate::tests::test_pane("ssh");
            let mut panel = watching(&pane, 75);
            let mut t = pane.terminal.lock().unwrap();
            t.advance(b"\x1b]633;D;0\x07");
            t.advance(marker);
            let events = t.take_command_finishes();
            drop(t);
            let generation = pane.rook_generation();
            let mut stale = events[0];
            stale.received -= Duration::from_secs(90);
            panel.shell_finish(pane.uid, generation, stale);
            assert!(panel.history[0].waiting.is_some());
            panel.shell_finish(pane.uid, generation, events[1]);
            panel.shell_finish(pane.uid, generation, events[0]);
            panel.observe_pane(Some(&pane), false, None);
            assert!(!panel.busy());
            assert!(panel.history[0].exit.is_none());
            assert!(panel.history[0].observation.contains("не сообщила"));
        }
    }

    #[test]
    fn prompt_status_waits_for_original_shell_and_rejects_failed_login() {
        let pane = crate::tests::test_pane("ssh");
        let mut panel = watching(&pane, 5);
        let mut term = pane.terminal.lock().unwrap();
        term.resize(rterm_core::Size { cols: 80, rows: 10 });
        term.advance(b"host# [rt:42:0] make\r\n");
        drop(term);
        for line in [
            "progress #",
            "host# [rt:41:0]",
            "[rt:42:256]",
            "[rt:42:0] more",
            "[rt:42:+1]",
            "[rt:42:",
        ] {
            pane.terminal
                .lock()
                .unwrap()
                .advance(format!("\r\n{line}").as_bytes());
            panel.watch = Some(Watch::new(
                pane.rook_generation(),
                0,
                Instant::now() - Duration::from_secs(2),
                "host# [rt:42:0]".into(),
                15,
            ));
            panel.observe_pane(Some(&pane), false, None);
            assert!(panel.watching(), "{line}");
            assert_eq!(panel.history[0].exit, None);
        }
        assert!(!remote_prompt("host# [rt:42:255]", "host# [rt:42:0]"));
        assert!(remote_prompt("remote$ ", "host# [rt:42:0]"));
    }

    #[test]
    #[ignore = "run with tests/rook_terminal.py"]
    fn ssh_terminal_prompt_status() {
        let path = std::path::PathBuf::from(std::env::var_os("RTERM_SH_TRACE").unwrap());
        let pane = crate::tests::test_pane("ssh");
        pane.terminal.lock().unwrap().resize(rterm_core::Size {
            cols: 100,
            rows: 24,
        });
        for (i, (cmd, expected)) in [
            (shell::hook("/shell sh").unwrap(), None),
            ("(exit 37)", Some(37)),
            ("true", Some(0)),
            ("missing_rterm_command", Some(127)),
        ]
        .into_iter()
        .enumerate()
        {
            let before = live_text(&pane).unwrap();
            let mut panel = watching(&pane, 2);
            panel.history[0].answer = cmd.into();
            if i == 0 {
                panel.history[0].question = "/shell sh".into();
            }
            panel.watch = Some(Watch::new(
                pane.rook_generation(),
                0,
                Instant::now() - Duration::from_secs(2),
                before.clone(),
                15,
            ));
            let trace = std::fs::read(path.join(format!("{i}.pty"))).unwrap();
            let mut t = pane.terminal.lock().unwrap();
            for chunk in trace.chunks(3) {
                t.advance(chunk);
            }
            assert!(t.take_command_finishes().is_empty());
            drop(t);
            panel.observe_pane(Some(&pane), false, None);
            let text = live_text(&pane).unwrap();
            assert!(!panel.watching(), "{text}");
            let turn = &panel.history[0];
            assert_eq!(turn.exit.map(|e| e.0), expected, "{text}");
            if i == 0 {
                assert!(turn.observation.contains("виден"));
                continue;
            }
            let result = command_result(
                turn,
                visible_output(&before, &text, cmd),
                last_line(&before),
                None,
                false,
            );
            assert_eq!(result["exitCode"], serde_json::json!(expected));
            assert!(
                !result["visibleOutput"].as_str().unwrap().contains("[rt:"),
                "{result}"
            );
        }
    }

    #[test]
    #[ignore = "run with tests/rook_terminal.py"]
    fn ssh_terminal_long_command() {
        let trace = std::fs::read(std::env::var_os("RTERM_SSH_TRACE").unwrap()).unwrap();
        let marker = b"\x1b]133;D;37\x07";
        let initial = trace.strip_suffix(marker.as_slice()).unwrap();
        let pane = crate::tests::test_pane("ssh");
        let mut panel = watching(&pane, 62);
        pane.terminal.lock().unwrap().advance(initial);
        assert!(live_text(&pane).unwrap().contains("progress #"));
        panel.observe_pane(Some(&pane), false, None);
        assert!(panel.watching());
        let mut t = pane.terminal.lock().unwrap();
        t.advance(marker);
        let exits = t.take_command_finishes();
        assert_eq!(exits.len(), 1);
        let rows = t
            .output_rows(panel.watch.as_ref().unwrap().started, exits[0].received)
            .unwrap();
        let log = terminal_output::Output::marked(&t, rows).unwrap();
        let mut result = serde_json::json!({"exitCode":37, "visibleOutput":"progress #"});
        assert!(log.attach_errors(&mut result));
        assert_eq!(
            result["diagnosticLines"],
            serde_json::json!(["error: missing dependency"])
        );
        drop(t);
        panel.shell_finish(pane.uid, pane.rook_generation(), exits[0]);
        panel.observe_pane(Some(&pane), false, None);
        assert_eq!(panel.history[0].exit.unwrap().0, 37);
        assert!(!panel.busy());
        let result = command_result(
            &panel.history[0],
            &live_text(&pane).unwrap(),
            "$",
            None,
            false,
        );
        let mut session = controls::Session::default();
        session.goal = "build".into();
        session.policy = Policy::Free;
        session.steps.push("make".into());
        session.last_result = Some(result);
        panel.controls = Some(session);
        let wrong =
            r#"{"tool":"finish","outcome":"verified","evidence":"exit:37","message":"Готово"}"#;
        panel.control_reply(wrong);
        assert!(panel.controls.as_ref().unwrap().run.checking);
        panel.control_reply(wrong);
        assert!(panel.paused.is_some() && panel.answer.contains("Код выхода 37"));
    }

    #[test]
    fn authentication_pauses_without_forwarding_terminal_contents() {
        let pane = crate::tests::test_pane("ssh");
        let mut panel = watching(&pane, 72);
        let mut session = controls::Session::default();
        session.goal = "deploy".into();
        session.policy = Policy::Autonomous;
        session.run.started = Some(Instant::now());
        panel.controls = Some(session);
        pane.terminal.lock().unwrap().advance(b"Password:");
        panel.observe_pane(Some(&pane), false, None);
        assert!(panel.paused.is_some() && panel.controls.is_none());
        assert!(!panel.busy() && panel.history[0].waiting.is_none());
        assert!(panel.history[0].observation.contains("авторизация"));
        assert_eq!(panel.question, "следующий вопрос");
    }

    #[test]
    fn budget_exhaustion_clears_the_watcher_preserving_the_draft() {
        let pane = crate::tests::test_pane("ssh");
        let mut panel = watching(&pane, 90);
        let mut session = controls::Session::default();
        session.goal = "deploy".into();
        session.policy = Policy::Free;
        session.run.started = Some(Instant::now() - Duration::from_secs(90));
        session.run.budget.minutes = 1;
        panel.controls = Some(session);
        assert!(!panel.check_budget());
        assert!(panel.paused.is_some() && !panel.busy());
        assert!(panel.history[0].waiting.is_none());
        assert_eq!(panel.question, "следующий вопрос");
    }

    #[test]
    fn canceled_watch_cannot_claim_later_exit() {
        let pane = crate::tests::test_pane("bash");
        let mut panel = watching(&pane, 200);
        panel.cancel_request();
        panel.shell_exit(pane.uid, pane.rook_generation(), 0, None);
        assert!(panel.history[0].exit.is_none());
        assert!(panel.history[0].observation.contains("остановлено"));
    }

    #[test]
    fn launch_hints_only_use_the_executable() {
        assert_eq!(
            launched_program("/usr/bin/nvim notes").as_deref(),
            Some("Vim")
        );
        assert_eq!(launched_program("less data").as_deref(), Some("less"));
        assert_eq!(launched_program("echo vim"), None);
        assert_eq!(launched_program("ssh demo"), None);
    }
    #[test]
    fn recognize_remote_programs_and_stop_at_authentication() {
        for (screen, name) in [
            ("GNU nano 7\n~\n~\n~", "nano"),
            ("foo\n(END)", "less"),
            ("file\n1,2      52%", "Vim"),
            ("top - 11:10:01 load average: 2", "top"),
        ] {
            assert_eq!(app_name("ssh", true, screen).as_deref(), Some(name));
        }
        assert_eq!(
            app_name("ssh", false, "Python\n>>> ").as_deref(),
            Some("REPL")
        );
        assert!(!at_prompt(">>> "));
        assert!(auth_prompt("user@host's password: "));
        assert!(auth_prompt(
            "Are you sure you want to continue connecting (yes/no)?"
        ));
        assert!(!remote_prompt(
            "Connection to demo closed.\nlocal$",
            "root@demo#"
        ));
        assert!(!remote_prompt("local$", "local$"));
        assert!(remote_prompt("Welcome\nuser@demo:~$", "local$"));
    }

    #[test]
    fn output_is_not_cut_by_repeated_command_text() {
        let before = "old error: bad\nhost$ ";
        assert_eq!(
            visible_output(
                before,
                "old error: bad\nhost$ pwd\n/home/pwd/log\nhost$",
                "pwd"
            ),
            "/home/pwd/log\nhost$"
        );
        assert_eq!(
            visible_output(before, "new lines\nhost$", "pwd"),
            "new lines\nhost$"
        );
    }
    #[test]
    fn ssh_completion_distinguishes_errors_from_missing_status() {
        assert_eq!(observation("\nCommand 'kubectl' not found, but can be installed with:\nsnap install kubectl\nroot@server:~# ","root@server:~#",None).unwrap(),"Ошибка · команда не найдена");
        assert!(observation("still running", "bash-5.3$", None).is_none());
        assert!(observation("OK\nroot@remote:~#", "bash-5.3$", None)
            .unwrap()
            .contains("неизвестен"));
    }
    #[test]
    fn vim_text_is_literal_and_never_ends_with_shell_enter() {
        assert_eq!(
            app_name("ssh", true, "privet mir\n~\n~\n~\n1,10 All").as_deref(),
            Some("Vim")
        );
        assert!(app_name("ssh", false, "~\n~\n~\n").is_none());
        assert_eq!(
            launch_vim("Зайди в vim и напиши Привет мир").as_deref(),
            Some("Привет мир")
        );
        let (_, action) = input("Vim", "Напиши touch 123").unwrap();
        assert_eq!(action.bytes, b"\x1batouch 123\x1b");
        assert!(input("Vim", "напиши x\x1b:q").is_none());
        assert!(input("TUI", "напиши text").is_none());
        assert!(input("less", "вниз").is_some());
        assert!(input("nano", "напиши привет").is_some());
    }
}

#[cfg(test)]
#[path = "interactive_tmux_test.rs"]
mod tmux_test;

#[cfg(test)]
#[path = "receipt_ssh_test.rs"]
mod receipt_ssh_test;

#[cfg(test)]
#[path = "editor_ssh_test.rs"]
mod editor_ssh_test;
