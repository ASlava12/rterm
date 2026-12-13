//! On-demand, non-interactive SSH channel for a hidden managed tmux pane.
//! One outstanding request. A lost write acknowledgment is never retried.
use super::*;
use rterm_core::{Position, Size, Terminal};
use std::io::{BufRead, BufReader};
use std::process::Child;
use std::sync::{Arc, Mutex};

#[derive(Clone)]
pub struct TmuxRoute {
    program: String,
    args: Vec<String>,
    env: Vec<(String, String)>,
    cwd: Option<String>,
    name: String,
    token: String,
}
impl TmuxRoute {
    /// Called only after SSH argument validation in the managed profile launcher.
    pub fn new(program: &str, args: &[String], name: &str) -> Option<Self> {
        if name.is_empty()
            || !name
                .bytes()
                .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'-' | b'_'))
        {
            return None;
        }
        let mut bytes = [0; 16];
        getrandom::fill(&mut bytes).ok()?;
        let token = format!("r{:032x}", u128::from_le_bytes(bytes));
        Some(Self {
            program: program.into(),
            args: args.to_vec(),
            name: name.into(),
            token,
            env: vec![],
            cwd: None,
        })
    }
    pub fn bind(&self, primary: &mut String) {
        primary.push_str(&format!(
            r" \; set-option -g @rterm_instance {}",
            self.token
        ));
    }
    pub fn environment(&mut self, env: Vec<(String, String)>, cwd: Option<String>) {
        self.env = env;
        self.cwd = cwd;
    }
    fn connect(&self, id: u64) -> std::io::Result<Child> {
        let mut cmd = Command::new(&self.program);
        if let Some(dir) = &self.cwd {
            cmd.current_dir(dir);
        }
        let script = include_str!("tmux_bridge.sh").replace('\'', "'\\''");
        cmd.envs(self.env.iter().map(|(k, v)| (k, v)))
            .args([
                "-T",
                "-oBatchMode=yes",
                "-oStrictHostKeyChecking=yes",
                "-oClearAllForwardings=yes",
                "-oForwardAgent=no",
                "-oConnectTimeout=5",
            ])
            .args(&self.args)
            .arg(format!(
                "exec sh -c '{script}' rterm {} {} {}",
                self.name, id, self.token
            ))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
    }
}

fn capture(reader: &mut impl BufRead, token: &str, id: u64) -> Option<screen::Snapshot> {
    let mut line = String::new();
    reader.take(512).read_line(&mut line).ok()?;
    if !line.ends_with('\n') {
        return None;
    }
    let mut fields = line.split_whitespace();
    let len = fields.next()?.parse::<usize>().ok()?;
    if len > 1024 * 1024
        || fields.next()? != token
        || fields.next()? != format!("%{id}")
        || fields.next()? != "ok"
    {
        return None;
    }
    let mut number = || fields.next()?.parse::<u16>().ok();
    let size = Size {
        cols: number()?,
        rows: number()?,
    };
    let cursor = Position {
        col: number()?,
        row: number()?,
    };
    if cursor.col >= size.cols
        || cursor.row >= size.rows
        || size.rows > 1024
        || size.cols > 2048
        || usize::from(size.rows) * usize::from(size.cols) > 262144
    {
        return None;
    }
    let alt = match fields.next()? {
        "0" => false,
        "1" => true,
        _ => return None,
    };
    let command = fields.next()?.to_owned();
    if fields.next().is_some() {
        return None;
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).ok()?;
    // tmux -e includes SGR attributes. Run through the normal grid to blank
    // hidden text, handle wide cells and keep the same row trimming rules.
    let mut term = Terminal::new(size);
    for (n, row) in bytes.split(|&c| c == b'\n').enumerate() {
        if n >= usize::from(size.rows) {
            return None;
        }
        if n != 0 {
            term.advance(b"\r\n");
        }
        term.advance(row);
    }
    let text = screen::rows_text(&term, 0, 0..size.cols, 0..size.rows, false)?;
    Some(screen::Snapshot {
        bracketed_paste: false,
        physical_width: Some(usize::from(size.cols)),
        text,
        cursor,
        alt,
        id: Some(id),
        command: Some(command),
    })
}

// No keystrokes or navigation on this short-lived connection. Parse on
// the worker thread and discard everything on a mismatched frame.
fn command_log(
    reader: &mut impl BufRead,
    token: &str,
    id: u64,
    tag: &str,
    code: i32,
) -> Option<terminal_output::Output> {
    let mut line = String::new();
    reader.take(128).read_line(&mut line).ok()?;
    let (size, origin) = line.split_once(' ')?;
    let len = size.parse::<usize>().ok()?;
    if len > 262144 || origin != format!("{token} %{id}\n") {
        return None;
    }
    let mut bytes = vec![0; len];
    reader.read_exact(&mut bytes).ok()?;
    let text = std::str::from_utf8(&bytes).ok()?;
    let body = text
        .strip_prefix(&format!("[{tag}]\n"))?
        .strip_suffix(&format!("\n[{tag}:{code}]"))?;
    if body.contains(tag) {
        return None;
    }
    // tmux -Je joins soft wraps. Only allow SGR styling, then use the
    // normal renderer to hide concealed characters and handle wide cells.
    static SGR: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;:]{0,96}m").unwrap());
    if SGR
        .replace_all(body, "")
        .chars()
        .any(|c| c.is_control() && c != '\n')
    {
        return None;
    }
    let mut term = Terminal::new(Size { cols: 128, rows: 4 });
    term.set_scrollback_limit(2004);
    'lines: for line in body.split('\n') {
        for chunk in line.as_bytes().chunks(256) {
            term.advance(chunk);
            if term.scrollback_len() >= 2000 {
                break 'lines;
            }
        }
        term.advance(b"\r\n");
        if term.scrollback_len() >= 2000 {
            break;
        }
    }
    let end = term.scrollback_len() + usize::from(term.cursor().row);
    terminal_output::Output::marked(&term, 0..end)
}

enum Request {
    Read,
    History(String, i32),
    Select(u64),
    Write(Vec<u8>),
}
pub(super) enum Response {
    Screen(screen::Snapshot),
    Log(terminal_output::Output),
    Sent,
    Selected,
}
#[derive(Default)]
struct Process {
    closed: bool,
    child: Option<Child>,
}
pub(super) struct Link {
    pid: Arc<Mutex<Process>>,
    tx: mpsc::SyncSender<Request>,
    rx: mpsc::Receiver<Response>,
    started: Option<Instant>,
    pub id: u64,
    pub next: Instant,
    pub sending: Option<(String, Option<receipt::Receipt>)>,
}

impl Link {
    pub fn start(route: TmuxRoute, id: u64, wake: Option<crate::Waker>) -> Self {
        let (tx, requests) = mpsc::sync_channel(1);
        let (results, rx) = mpsc::channel();
        let pid = Arc::new(Mutex::new(Process::default()));
        let slot = Arc::clone(&pid);
        std::thread::spawn(move || {
            let Ok(mut child) = route.connect(id) else {
                return;
            };
            let mut input = child.stdin.take().unwrap();
            let mut reader = BufReader::new(child.stdout.take().unwrap());
            // The chat may have been closed while the worker was starting.
            {
                let mut process = slot.lock().unwrap();
                if process.closed {
                    drop(process);
                    let _ = child.kill();
                    let _ = child.wait();
                    return;
                }
                process.child = Some(child);
            }
            while let Ok(request) = requests.recv() {
                let reply = match request {
                    Request::Read => {
                        if input.write_all(b"read\n").is_err() {
                            break;
                        }
                        let Some(view) = capture(&mut reader, &route.token, id) else {
                            break;
                        };
                        Response::Screen(view)
                    }
                    Request::History(tag, code) => {
                        if writeln!(input, "history {tag}:{code}").is_err() {
                            break;
                        }
                        let Some(output) = command_log(&mut reader, &route.token, id, &tag, code)
                        else {
                            break;
                        };
                        Response::Log(output)
                    }
                    Request::Select(from) => {
                        let mut ack = String::new();
                        if writeln!(input, "select {from}").is_err()
                            || reader.by_ref().take(32).read_line(&mut ack).is_err()
                            || ack != "selected\n"
                        {
                            break;
                        }
                        Response::Selected
                    }
                    Request::Write(bytes) => {
                        use std::fmt::Write as _;
                        let mut line = String::from("write");
                        for b in bytes {
                            write!(line, " {b:02x}").unwrap();
                        }
                        line.push('\n');
                        if input.write_all(line.as_bytes()).is_err() {
                            break;
                        }
                        let mut ack = String::new();
                        if reader.by_ref().take(32).read_line(&mut ack).is_err() || ack != "sent\n"
                        {
                            break;
                        }
                        Response::Sent
                    }
                };
                if results.send(reply).is_err() {
                    break;
                }
                if let Some(w) = &wake {
                    w.wake();
                }
            }
            let child = slot.lock().unwrap().child.take();
            if let Some(mut child) = child {
                let _ = child.kill();
                let _ = child.wait();
            }
        });
        Self {
            pid,
            tx,
            rx,
            id,
            started: None,
            next: Instant::now(),
            sending: None,
        }
    }

    pub(super) fn history(
        route: TmuxRoute,
        id: u64,
        tag: &str,
        code: i32,
        wake: Option<crate::Waker>,
    ) -> Option<Self> {
        let mut link = Self::start(route, id, wake);
        link.tx.try_send(Request::History(tag.into(), code)).ok()?;
        link.started = Some(Instant::now());
        Some(link)
    }

    pub(super) fn poll_log(&mut self) -> Result<Option<terminal_output::Output>, ()> {
        match self.reply()? {
            Some(Response::Log(output)) => Ok(Some(output)),
            None => Ok(None),
            _ => Err(()),
        }
    }

    pub fn poll(&mut self) -> Result<Option<Response>, ()> {
        if self.started.is_none() && Instant::now() >= self.next {
            self.tx.try_send(Request::Read).map_err(|_| ())?;
            self.started = Some(Instant::now());
        }
        self.reply()
    }
    fn reply(&mut self) -> Result<Option<Response>, ()> {
        match self.rx.try_recv() {
            Ok(reply) => {
                self.started = None;
                self.next = Instant::now() + Duration::from_millis(250);
                Ok(Some(reply))
            }
            Err(mpsc::TryRecvError::Empty)
                if !self
                    .started
                    .is_some_and(|s| s.elapsed() > Duration::from_secs(10)) =>
            {
                Ok(None)
            }
            _ => Err(()),
        }
    }
    pub fn write(
        &mut self,
        bytes: Vec<u8>,
        before: String,
        receipt: Option<receipt::Receipt>,
    ) -> Result<(), ()> {
        if self.started.is_some()
            || self.sending.is_some()
            || bytes.is_empty()
            || bytes.len() > 8192
        {
            return Err(());
        }
        self.tx.try_send(Request::Write(bytes)).map_err(|_| ())?;
        self.started = Some(Instant::now());
        self.sending = Some((before, receipt));
        Ok(())
    }
}
impl Drop for Link {
    fn drop(&mut self) {
        let mut process = self.pid.lock().unwrap();
        process.closed = true;
        if let Some(child) = process.child.as_mut() {
            let _ = child.kill();
        }
    }
}

// A short-lived, separate connection. Never poll for screen data on it.
// The primary PTY status line is authoritative even after the SSH reply.
pub(super) struct Navigation {
    link: Option<Link>,
    started: Instant,
}
impl Navigation {
    pub(super) fn start(
        p: &crate::Pane,
        from: u64,
        to: u64,
        wake: Option<crate::Waker>,
    ) -> Option<Self> {
        if from == to
            || !p.alive.load(Ordering::Relaxed)
            || !interactive::same_target(p, Some(from))
        {
            return None;
        }
        let link = Link::start(p.tmux_route.clone()?, to, wake);
        link.tx.try_send(Request::Select(from)).ok()?;
        Some(Self {
            link: Some(link),
            started: Instant::now(),
        })
    }

    fn waiting(&mut self) -> bool {
        if self.started.elapsed() > Duration::from_secs(10) {
            return false;
        }
        if let Some(link) = &mut self.link {
            match link.reply() {
                Ok(Some(Response::Selected)) => self.link = None,
                Ok(None) => {}
                _ => return false,
            }
        }
        true
    }
}
impl App {
    pub(crate) fn show_tmux_chat(&mut self, chat: u64) {
        let Some(panel) = self
            .rook
            .as_ref()
            .filter(|p| p.visible && p.chat_id == chat && p.project.is_none() && !p.navigating())
        else {
            return;
        };
        let Some((from, to)) = panel.viewed_from.zip(panel.tmux_id) else {
            return;
        };
        let nav = self
            .focused_pane()
            .filter(|p| p.uid == panel.uid)
            .and_then(|p| Navigation::start(p, from, to, self.waker.clone()));
        let panel = self.rook.as_mut().unwrap();
        panel.navigation_failed = nav.is_none();
        panel.navigation = nav;
    }
}
impl Panel {
    pub(crate) fn navigating(&self) -> bool {
        self.navigation.is_some()
    }

    pub(super) fn poll_navigation(&mut self) {
        if self.viewed_from.is_none() || self.project.is_some() || !self.visible {
            self.navigation = None;
            self.navigation_failed = false;
        } else if self.navigation.as_mut().is_some_and(|nav| !nav.waiting()) {
            self.navigation = None;
            self.navigation_failed = true;
        }
    }
}

impl Panel {
    // Drive only previously authorized steps. The regular PTY remains the
    // sole path for manual approval. Never fall through after a write.
    pub(super) fn drive_hidden(
        &mut self,
        p: &crate::Pane,
        broadcast: bool,
        wake: Option<crate::Waker>,
    ) -> bool {
        let Some(id) = self.tmux_id else {
            return false;
        };
        let mut link = self.bridge.take();
        let sending = link.as_ref().is_some_and(|l| l.sending.is_some());
        if self.uid != p.uid
            || !p.alive.load(Ordering::Relaxed)
            || broadcast
            || self.controls.is_none()
            || !self.task_access()
            || self.project.is_some()
            || self.bridge_failed
            || link.as_ref().is_some_and(|l| l.id != id)
        {
            if sending {
                self.pause_task(
                    "Состояние подключения изменилось после отправки. Проверьте панель tmux.",
                );
            }
            return sending;
        }
        if !sending {
            if !self.watching() && !self.auto_pending {
                if self.job.is_some() {
                    self.bridge = link;
                }
                return false;
            }
            if !interactive::tmux_id(p).is_some_and(|other| other != id && p.tmux_ready(other)) {
                return false;
            }
            if self.needs_permission() || p.tmux_route.is_none() {
                return false;
            }
            if link.is_none() {
                self.activity.push("tmux · подключаюсь к исходной панели");
                link = Some(Link::start(p.tmux_route.clone().unwrap(), id, wake.clone()));
            }
        }
        let mut link = link.unwrap();
        self.tmux_wait = None;
        match link.poll() {
            Err(()) | Ok(Some(Response::Selected | Response::Log(_))) if sending => {
                self.pause_task(
                    "Нет подтверждения ввода в tmux. Проверьте панель. Повторно ввод не отправляю.",
                );
                return true;
            }
            Err(()) | Ok(Some(Response::Selected | Response::Log(_))) => {
                self.bridge_failed = true;
                self.activity.push("tmux · фоновое чтение недоступно");
                return false;
            }
            Ok(None) => {}
            Ok(Some(Response::Screen(view))) => {
                let target = screen::Target {
                    pane: p,
                    remote: Some(&view),
                };
                if self.auto_pending {
                    if !self.policy.auto()
                        || !self.controls.as_ref().is_some_and(|s| s.policy.auto())
                        || !self.accepts_input(target, Delivery::Automatic)
                    {
                        self.pause_task("Перед фоновым вводом состояние панели tmux изменилось. Ничего не отправлено.");
                        return true;
                    }
                    let (bytes, receipt) = if let Some(action) = &self.interaction {
                        (action.bytes.clone(), None)
                    } else if let Some(cmd) = &self.proposal {
                        receipt::Receipt::prepare(
                            cmd,
                            Delivery::Automatic,
                            &view.text,
                            self.report_status,
                        )
                    } else {
                        self.pause_task("Нет команды для отправки.");
                        return true;
                    };
                    if link.write(bytes, view.text, receipt).is_err() {
                        self.pause_task("Не удалось передать ввод в панель tmux.");
                        return true;
                    }
                    self.input_generation = p.tmux_inputs.lock().unwrap().reserve(id);
                    self.activity.push("tmux · жду подтверждения ввода");
                } else if self.watch.is_some() {
                    self.observe_target(Some(target), false, wake);
                } else {
                    self.observe_control_target(Some(target), false, wake);
                }
            }
            Ok(Some(Response::Sent)) => {
                let Some((before, receipt)) = link.sending.take() else {
                    self.pause_task("Неожиданный ответ tmux.");
                    return true;
                };
                if p.tmux_inputs.lock().unwrap().generation(id) != self.input_generation {
                    self.pause_task("После отправки в tmux изменился ввод. Проверьте результат.");
                    return true;
                }
                if self.interaction.is_some() {
                    self.input_sent();
                } else {
                    self.command_sent(
                        Delivery::Automatic,
                        before,
                        self.input_generation,
                        receipt,
                        Instant::now(),
                    );
                }
            }
        }
        if self.controls.is_some() {
            self.bridge = Some(link);
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn history_frame_is_bound_to_attachment_pane_tag_and_status() {
        let parse = |s: &str| command_log(&mut s.as_bytes(), "nonce", 3, "rtABC", 1);
        let frame = |body: &str| {
            let text = format!("[rtABC]\n{body}\n[rtABC:1]");
            format!("{} nonce %3\n{text}", text.len())
        };
        let ok = frame("error: \x1b[31mнет файла\x1b[0m\n\x1b[8msecret\x1b[0m");
        assert_eq!(parse(&ok).unwrap().text, "error: нет файла");
        for bad in [
            ok.replace("nonce", "stale"),
            ok.replace("%3", "%4"),
            ok.replace("rtABC", "rtBCD"),
            ok.replace(":1]", ":0]"),
            frame("before\n[rtABC:1]\nafter"),
            frame("\x1b[2Jnew"),
            ok[..ok.len() - 1].to_owned(),
            "262145 nonce %3\n".into(),
        ] {
            assert!(parse(&bad).is_none());
        }
    }

    #[test]
    fn bound_remote_capture_redacts_hidden_cells_and_rejects_bad_frames() {
        let bytes = "Привет\x1b[8msecret\x1b[28m\nnext";
        let frame = format!("{} nonce %7 ok 20 3 2 1 1 vim\n{bytes}", bytes.len());
        let parse = |s: &str| capture(&mut s.as_bytes(), "nonce", 7);
        let view = parse(&frame).unwrap();
        assert_eq!(view.text, "Привет\nnext\n\n");
        assert_eq!(view.cursor, Position { row: 1, col: 2 });
        assert!(view.alt && view.id == Some(7));
        for invalid in [
            frame.replace("nonce", "other"),
            frame.replace("%7", "%8"),
            frame.replace(" ok ", " sync "),
            frame.replace("20 3", "20 0"),
            frame.replace("20 3", "4096 8192"),
            frame[..frame.len() - 1].to_owned(),
        ] {
            assert!(parse(&invalid).is_none());
        }
    }
}
