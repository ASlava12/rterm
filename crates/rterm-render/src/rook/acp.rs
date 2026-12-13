//! One ACP connection per operation. Rook owns the durable session and releases
//! its store between turns. Local tools never receive PTY input or output.
use super::*;
use serde_json::{json, Value};
use std::io::{BufRead, BufReader};
use std::process::{Child, ChildStdin};

pub(super) const EFFORTS: [&str; 5] = ["low", "medium", "high", "xhigh", "max"];
fn effort(result: &Value) -> Option<&str> {
    result["configOptions"]
        .as_array()?
        .iter()
        .find(|item| item["id"] == "effort")?["currentValue"]
        .as_str()
        .filter(|v| EFFORTS.contains(v))
}

pub(super) enum Request {
    Extension(extensions::Query),
    Detached(String, Policy, Vec<attachments::Attachment>),
    Prompt(String, Policy, Vec<attachments::Attachment>),
    Tracked(
        String,
        Policy,
        Vec<attachments::Attachment>,
        std::path::PathBuf,
    ),
    Watch(Value),
    Jobs(Value),
    Report(Value),
    List(sessions::Query),
    Load(String),
    Model(String, Option<u64>),
    Effort(String),
    Events(timeline::Cursor),
    Rewind(u64, timeline::Mode),
}
#[derive(Debug)]
pub(super) enum Event {
    Extension(extensions::View),
    Timeline(timeline::Page),
    JobsChanged,
    Steering(String, u64, u64),
    JobRetry(u64),
    Report(Value),
    Compaction(Value),
    Session(String),
    Model(String, u64),
    Effort(String),
    Checkpoint(Option<recovery::Recovery>),
    Text(String),
    Summary(String, bool),
    Task(tool_activity::Call),
    Replay(transcript::Replay),
    Phase(String),
    Child(String, String, Value),
    Usage(u64, u64),
    Ask(questions::Form),
    ClosedForm(u64, String),
    Permission(Value),
    Sessions(Box<sessions::Page>),
    Done(Result<(), String>),
}
pub(super) struct Worker {
    pub events: mpsc::Receiver<Event>,
    pub answers: mpsc::Sender<Value>,
}
struct Link {
    events: mpsc::SyncSender<Event>,
    answers: mpsc::Receiver<Value>,
    wake: Option<crate::Waker>,
}
pub(super) fn start(
    cwd: String,
    remote: Option<project::Remote>,
    session: Option<String>,
    request: Request,
    wake: Option<crate::Waker>,
) -> Worker {
    let (tx, events) = mpsc::sync_channel(256);
    let (answers, rx) = mpsc::channel();
    std::thread::spawn(move || {
        let link = Link {
            events: tx,
            answers: rx,
            wake,
        };
        // Retry only remote observation. Never replay a stop, prompt or
        // approval when the reply might have been lost in transit.
        let retry = match &request {
            Request::Jobs(args) if remote.is_some() && args.get("stop").is_none() => {
                Some(args.clone())
            }
            _ => None,
        };
        let mut result = link.run(cwd.clone(), remote.clone(), session.clone(), request);
        if let Some(args) = retry {
            for delay in [1, 3, 8] {
                if result.is_ok() || link.send(Event::JobRetry(delay)).is_err() {
                    break;
                }
                if !matches!(
                    link.answers.recv_timeout(Duration::from_secs(delay)),
                    Err(mpsc::RecvTimeoutError::Timeout)
                ) {
                    return;
                }
                result = link.run(
                    cwd.clone(),
                    remote.clone(),
                    session.clone(),
                    Request::Jobs(args.clone()),
                );
            }
        }
        let _ = link.send(Event::Done(result));
    });
    Worker { events, answers }
}

struct Process(Child);
impl Drop for Process {
    fn drop(&mut self) {
        self.0.stdin.take();
        let start = Instant::now();
        while matches!(self.0.try_wait(), Ok(None)) && start.elapsed() < Duration::from_secs(2) {
            std::thread::sleep(Duration::from_millis(20));
        }
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}
fn write(pipe: &mut ChildStdin, value: Value) -> Result<(), String> {
    writeln!(pipe, "{value}").map_err(|e| e.to_string())
}
pub(super) fn update(u: &Value) -> Option<Event> {
    match u["sessionUpdate"].as_str()? {
        "compaction_update" => Some(Event::Compaction(u.clone())),
        "agent_message_chunk" if u["_meta"]["rook"]["turnSummary"] == true => Some(Event::Summary(
            u["content"]["text"].as_str()?.into(),
            u["_meta"]["rook"]["openQuestions"] != 0,
        )),
        "agent_message_chunk" => Some(Event::Text(u["content"]["text"].as_str()?.into())),
        "user_message_chunk" => Some(Event::Text(format!(
            "\n\n### Вы\n{}\n\n",
            u["content"]["text"].as_str()?
        ))),
        "tool_call" | "tool_call_update" => tool_activity::Call::parse(u).map(Event::Task),
        "usage_update" => Some(Event::Usage(u["used"].as_u64()?, u["size"].as_u64()?)),
        _ => None,
    }
}
impl Link {
    fn send(&self, event: Event) -> Result<(), String> {
        self.events.send(event).map_err(|_| "Отменено")?;
        if let Some(w) = &self.wake {
            w.wake();
        }
        Ok(())
    }
    fn run(
        &self,
        cwd: String,
        remote: Option<project::Remote>,
        session: Option<String>,
        request: Request,
    ) -> Result<(), String> {
        let Request::Events(mut cursor) = request else {
            return self.exchange(cwd, remote, session, request, &mut None);
        };
        // One turn can fill a whole page with tool output. Look back at most
        // four pages without dropping the detail entries or the forward cursor.
        let mut history = None;
        for _ in 0..4 {
            self.exchange(
                cwd.clone(),
                remote.clone(),
                session.clone(),
                Request::Events(cursor),
                &mut history,
            )?;
            let page = history.as_ref().ok_or("История не получена")?;
            if matches!(cursor, timeline::Cursor::From(_)) || page.has_prompt() {
                break;
            }
            let Some(n) = page.previous else { break };
            cursor = timeline::Cursor::Before(n);
        }
        self.send(Event::Timeline(history.ok_or("История не получена")?))
    }
    fn history_reply(
        &self,
        request: &Request,
        session: Option<&str>,
        result: Value,
        history: &mut Option<timeline::Page>,
    ) -> Result<(), String> {
        if matches!(request, Request::Events(_)) {
            let mut page: timeline::Page = serde_json::from_value(result)
                .map_err(|e| format!("Ошибка чтения истории · {e}"))?;
            if let Some(newer) = history.take() {
                page.append(newer)?;
            }
            *history = Some(page);
            return Ok(());
        }
        if let Request::Rewind(_, mode) = request {
            let report = result;
            let id = report["session"].as_str().ok_or("Нет новой сессии")?;
            let parent = session.ok_or("Нет исходной сессии")?;
            if report["parent"] != parent || id == parent || id.is_empty() {
                return Err("Проверьте сессию через /resume".into());
            }
            let mut result = if mode.switch() {
                self.send(Event::Session(id.into()))?;
                format!("Открыта ветка `{id}`\n\nИсходный диалог · `/resume {parent}`")
            } else {
                format!("Текущий диалог сохранён. Ветка восстановления · `{id}`")
            };
            if mode.files() {
                result.push_str(&format!(
                    "\n\nВосстановлено · {}. Удалено · {}.",
                    report["files_restored"], report["files_removed"]
                ));
            } else {
                result.push_str("\n\nФайлы не изменены.");
            }
            return self.send(Event::Text(result));
        }
        Err("Неизвестный запрос истории".into())
    }
    fn exchange(
        &self,
        cwd: String,
        remote: Option<project::Remote>,
        mut session: Option<String>,
        request: Request,
        history: &mut Option<timeline::Page>,
    ) -> Result<(), String> {
        let (request, record) = match request {
            Request::Tracked(text, policy, files, dir) => {
                (Request::Prompt(text, policy, files), Some(dir))
            }
            other => (other, None),
        };
        let program = rook_program();
        let mut cmd = Command::new(program);
        if remote.is_none() {
            cmd.current_dir(&cwd);
        } else if !matches!(
            request,
            Request::Report(_)
                | Request::Effort(_)
                | Request::Model(..)
                | Request::Events(_)
                | Request::Rewind(_, timeline::Mode::Chat)
                | Request::Detached(..)
                | Request::Prompt(..)
                | Request::List(_)
                | Request::Load(..)
                | Request::Watch(_)
                | Request::Jobs(_)
        ) {
            return Err("Эта операция недоступна через SSH".into());
        }
        cmd.env("NO_COLOR", "1")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        match &request {
            Request::Extension(q) => q.args(&mut cmd),
            Request::Events(cursor) if remote.is_none() => {
                cmd.args([
                    "session",
                    "history",
                    session.as_deref().ok_or("Сначала откройте сессию")?,
                    "--json",
                    "--limit",
                    "48",
                ]);
                match cursor {
                    timeline::Cursor::Before(n) => {
                        cmd.arg("--before").arg(n.to_string());
                    }
                    timeline::Cursor::From(n) => {
                        cmd.arg("--from").arg(n.to_string());
                    }
                    timeline::Cursor::Latest => {}
                }
            }
            Request::Rewind(n, mode) if remote.is_none() => {
                cmd.args([
                    "session",
                    "rewind",
                    session.as_deref().ok_or("Сначала откройте сессию")?,
                    "--to",
                    &n.to_string(),
                    "--json",
                ]);
                if !mode.files() {
                    cmd.arg("--keep-files");
                }
            }
            _ => {
                cmd.args(["acp", "--shared"]);
                if let Some(remote) = &remote {
                    cmd.args(["--ssh-profile", &remote.name, "--profile-id", &remote.id]);
                } else {
                    cmd.arg("--local-workspace");
                }
            }
        }
        let mut child = Process(cmd.spawn().map_err(|e| format!("Rook · {e}"))?);
        let stderr = child.0.stderr.take().unwrap();
        let errors = std::thread::spawn(move || {
            let mut out = Vec::new();
            for byte in BufReader::new(stderr).bytes().map_while(Result::ok) {
                if out.len() < 4096 {
                    out.push(byte);
                }
            }
            String::from_utf8_lossy(&out).into_owned()
        });
        let stdout = child.0.stdout.take().unwrap();
        let (tx, rx) = mpsc::sync_channel(32);
        std::thread::spawn(move || {
            const LIMIT: u64 = 16 * 1024 * 1024;
            let mut reader = BufReader::new(stdout);
            loop {
                let mut line = String::new();
                match reader.by_ref().take(LIMIT + 1).read_line(&mut line) {
                    Ok(n) if n > 0 && n <= LIMIT as usize => {
                        if tx.send(line).is_err() {
                            break;
                        }
                    }
                    _ => break,
                }
            }
        });
        let pipe = child.0.stdin.as_mut().unwrap();
        let plain = remote.is_none()
            && matches!(
                request,
                Request::Extension(_) | Request::Events(_) | Request::Rewind(..)
            );
        let mut output = String::new();
        let mut expected = 1;
        let mut routes = agents::Routes::default();
        let mut skipped = Vec::new();
        let mut replay = transcript::Replay::default();
        if !plain {
            write(
                pipe,
                json!({"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":1,"clientCapabilities":{"subagents":{},"_meta":{"rook":{"retainJobs":true,"cancelChild":true,"messageChild":true,"toolPreviews":true,"questions":true,"steering":true,"childResults":true}},"session":{"compaction":{}}}}}),
            )?;
        }
        let reading_output =
            matches!(&request, Request::Report(args) if args["action"]=="tool_output");
        let mut size = 0;
        let mut last = Instant::now();
        let mut form_deadline: Option<Instant> = None;
        loop {
            match self.answers.try_recv() {
                Ok(reply) => write(pipe, reply)?,
                Err(mpsc::TryRecvError::Disconnected) => {
                    if (expected == 4
                        && !matches!(
                            request,
                            Request::Watch(_) | Request::Jobs(_) | Request::List(_)
                        ))
                        || (expected == 2
                            && matches!(&request, Request::Report(args) if args["action"]=="compact"))
                    {
                        let _ = write(
                            pipe,
                            json!({"jsonrpc":"2.0","method":"session/cancel","params":{"sessionId":session}}),
                        );
                    }
                    return Err("Отменено".into());
                }
                _ => {}
            }
            let line = match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(l) => l,
                Err(mpsc::RecvTimeoutError::Timeout)
                    if form_deadline.is_some_and(|t| t > Instant::now())
                        || last.elapsed()
                            < Duration::from_secs(
                                if matches!(request, Request::Watch(_) | Request::Jobs(_)) {
                                    15
                                } else {
                                    1800
                                },
                            ) =>
                {
                    continue
                }
                Err(mpsc::RecvTimeoutError::Timeout) => return Err("Rook не отвечает".into()),
                Err(_) => {
                    let status = child.0.try_wait().ok().flatten().or_else(|| {
                        let start = Instant::now();
                        while start.elapsed() < Duration::from_secs(1) {
                            if let Ok(Some(status)) = child.0.try_wait() {
                                return Some(status);
                            }
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        None
                    });
                    drop(child);
                    if plain && status.is_some_and(|s| s.success()) {
                        if let Request::Extension(q) = &request {
                            return self.send(Event::Extension(q.decode(&output)?));
                        }
                        if matches!(request, Request::Events(_) | Request::Rewind(..)) {
                            let data = serde_json::from_str(&output)
                                .map_err(|e| format!("Ошибка чтения истории · {e}"))?;
                            return self.history_reply(&request, session.as_deref(), data, history);
                        }
                        return self.send(Event::Text(if output.is_empty() {
                            "Нет данных".into()
                        } else {
                            format!("```text\n{output}\n```")
                        }));
                    }
                    if let Request::Extension(q) = &request {
                        return Err(q.error());
                    }
                    let err = if errors.is_finished() {
                        errors.join().unwrap_or_default()
                    } else {
                        String::new()
                    };
                    return Err(if err.trim().is_empty() {
                        "Rook завершил соединение".into()
                    } else {
                        err
                    });
                }
            };
            last = Instant::now();
            size += line.len();
            if size
                > if reading_output {
                    112 * 1024 * 1024
                } else {
                    32 * 1024 * 1024
                }
            {
                return Err("Превышен лимит потока Rook".into());
            }
            if plain {
                if matches!(request, Request::Extension(_) | Request::Events(_))
                    || output.len() < 256 * 1024
                {
                    static ANSI: std::sync::LazyLock<regex::Regex> =
                        std::sync::LazyLock::new(|| regex::Regex::new(r"\x1b\[[0-9;]*m").unwrap());
                    output.push_str(&ANSI.replace_all(&line, ""));
                }
                continue;
            }
            let v: Value = serde_json::from_str(&line).map_err(|e| format!("ACP · {e}"))?;
            if let Some(method) = v["method"].as_str() {
                let p = &v["params"];
                let source = p["sessionId"].as_str().unwrap_or_default();
                if reading_output && method == "_rook/tool_output" && expected == 2 {
                    tool_output::append(&mut output, p)?;
                    continue;
                }
                if method == "_rook/progress" && expected == 4 && session.as_deref() == Some(source)
                {
                    if let Some(phase) = tool_activity::phase(&p["info"]) {
                        self.send(Event::Phase(phase))?;
                    }
                } else if method == "_rook/steering"
                    && expected == 4
                    && session.as_deref() == Some(source)
                {
                    if let (Some(token), Some(queued), Some(received)) = (
                        p["turn"].as_str(),
                        p["queued"].as_u64(),
                        p["received"].as_u64(),
                    ) {
                        if !token.is_empty()
                            && token.len() <= 64
                            && received <= queued
                            && queued <= 32
                        {
                            self.send(Event::Steering(token.into(), queued, received))?;
                        }
                    }
                } else if method == "session/update" {
                    if session.as_deref() == Some(source)
                        && p["update"]["_meta"]["rook"]["jobsChanged"] == true
                    {
                        self.send(Event::JobsChanged)?;
                    }
                    if matches!(request, Request::Load(_))
                        && session.as_deref() == Some(source)
                        && replay.collect(&p["update"])
                    {
                        continue;
                    }
                    if let Some(event) = routes.route(session.as_deref(), source, &p["update"]) {
                        self.send(event)?;
                    }
                } else if expected == 4
                    && method == "_rook/ask"
                    && routes.owns(session.as_deref(), source)
                {
                    if let Some(form) = questions::Form::parse(&v) {
                        // Allow the server to close the form before the normal transport idle limit.
                        let grace = Duration::from_secs(
                            p["timeoutSeconds"].as_u64().unwrap_or(1800).min(86400) + 30,
                        );
                        form_deadline = Instant::now().checked_add(grace);
                        self.send(Event::Ask(form))?;
                    } else if v.get("id").is_some() {
                        write(
                            pipe,
                            json!({"jsonrpc":"2.0","id":v["id"],"error":{"code":-32602,"message":"Invalid questions"}}),
                        )?;
                    }
                } else if expected == 4
                    && method == "_rook/ask_closed"
                    && routes.owns(session.as_deref(), source)
                {
                    if let Some(id) = p["requestId"].as_u64() {
                        form_deadline = None;
                        self.send(Event::ClosedForm(id, source.into()))?;
                    }
                } else if method == "session/request_permission"
                    && expected == 4
                    && routes.owns(session.as_deref(), source)
                {
                    self.send(Event::Permission(v))?;
                } else if v.get("id").is_some() {
                    write(
                        pipe,
                        json!({"jsonrpc":"2.0","id":v["id"],"error":{"code":-32601,"message":"Unsupported request"}}),
                    )?;
                }
                continue;
            }
            if v["id"] != expected {
                return Err("Неверный номер ответа ACP".into());
            }
            if let Some(error) = v.get("error") {
                let message = error["message"].as_str().unwrap_or("Ошибка ACP");
                if message.starts_with("SSH restore stopped at ") {
                    return Err(format!("Откат SSH прерван. Откройте /diff и выберите «Проверить и продолжить…».\n\n{message}"));
                }
                return Err(match message {
                    "detached turn cannot be continued" => {
                        "Состояние задачи изменилось. Проверьте /background."
                    }
                    "SSH receipt predates history tracking. Use /diff." => {
                        "Старые снимки SSH не привязаны к сообщениям. Проверьте их через /diff."
                    }
                    "SSH history changed. Reopen /events." => {
                        "История SSH изменилась. Выберите сообщение заново через /events."
                    }
                    "SSH files changed. No files restored. Refresh /events." => {
                        "Файлы SSH изменились после проверки. Откат отменён. Обновите /events."
                    }
                    "Unconfirmed SSH operation. Check /jobs and /diff." => {
                        "Не все операции SSH завершены. Проверьте /jobs и /diff."
                    }
                    "SSH checkpoint changed. Refresh /diff." => {
                        "Состояние на сервере изменилось. Откат отменён. Обновите `/diff`."
                    }
                    "File changed or already reviewed. Refresh /diff."
                    | "File changed. Refresh /diff."
                    | "Review expired. Refresh /diff." => {
                        "Версия файла изменилась или уже проверена. Обновите `/diff`."
                    }
                    _ => message,
                }
                .into());
            }
            let result = v.get("result").ok_or("Пустой ответ ACP")?;
            if expected >= 2 {
                if let Request::List(query) = &request {
                    let page = sessions::Page::parse(query, result, &skipped)?;
                    if let Some(cursor) = page.skip().filter(|_| skipped.len() < 15) {
                        skipped.push(cursor.to_owned());
                        expected += 1;
                        write(
                            pipe,
                            json!({"jsonrpc":"2.0","id":expected,"method":"session/list","params":query.params(&cwd,Some(cursor))}),
                        )?;
                        continue;
                    }
                    return self.send(Event::Sessions(Box::new(page)));
                }
                if let Request::Jobs(args) | Request::Watch(args) = &request {
                    let watching = matches!(request, Request::Watch(_));
                    if watching
                        && (result["kind"] != "detached" || result["session"] != args["sessionId"])
                    {
                        return Err("Не удалось проверить сессию фоновой задачи".into());
                    }
                    self.send(Event::Report(result.clone()))?;
                    if watching {
                        if !matches!(result["status"].as_str(), Some("running" | "stopping")) {
                            return Ok(());
                        }
                    } else if !result["jobs"]
                        .as_array()
                        .is_some_and(|rows| rows.iter().any(jobs::running))
                    {
                        return Ok(());
                    }
                    match self
                        .answers
                        .recv_timeout(Duration::from_millis(if remote.is_some() {
                            2000
                        } else {
                            900
                        })) {
                        Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
                        Err(mpsc::RecvTimeoutError::Timeout) => {}
                        Ok(_) => return Err("Неожиданный ответ".into()),
                    }
                    let mut refresh = args.clone();
                    refresh.as_object_mut().unwrap().remove("stop");
                    expected += 1;
                    size = 0;
                    write(
                        pipe,
                        json!({"jsonrpc":"2.0","id":expected,"method":if watching {"_rook/project"}else{"_rook/jobs"},"params":refresh}),
                    )?;
                    continue;
                }
            }
            let (method, mut params) = match expected {
                1 => {
                    if result["protocolVersion"] != 1 {
                        return Err("Требуется ACP v1".into());
                    }
                    if matches!(&request, Request::Prompt(text,..) | Request::Detached(text,..) if team::role(text).is_some())
                        && result["agentCapabilities"]["_meta"]["rook"]["directRoles"] != true
                    {
                        return Err("Для прямого назначения роли обновите rook и rookd. Запрос не отправлен.".into());
                    }
                    if matches!(&request, Request::Detached(goal,..) if team::name(goal).is_some())
                        && result["agentCapabilities"]["_meta"]["rook"]["detachedTeams"] != true
                    {
                        return Err("Для фоновых команд с доской обновите rook и rookd.".into());
                    }
                    if matches!(request, Request::Detached(..))
                        && result["agentCapabilities"]["_meta"]["rook"]["detachedTurns"] != true
                    {
                        return Err("Для фоновых задач обновите rook и rookd.".into());
                    }
                    if matches!(&request, Request::Prompt(text,..) if team::name(text).is_some())
                        && result["agentCapabilities"]["_meta"]["rook"]["savedTeams"] != true
                    {
                        return Err(
                            "Для именованных досок обновите rook и rookd. Запрос не отправлен."
                                .into(),
                        );
                    }
                    if matches!(&request, Request::Prompt(text,..) if team::goal(text).is_some())
                        && result["agentCapabilities"]["_meta"]["rook"]["teamTasks"] != true
                    {
                        return Err("Для /team обновите rook и rookd. Запрос не отправлен.".into());
                    }
                    if matches!(&request, Request::Prompt(text,..) if checklist::goal(text).is_some())
                        && result["agentCapabilities"]["_meta"]["rook"]["turnChecklist"] != true
                    {
                        return Err("Для /todo обновите rook и rookd. Запрос не отправлен.".into());
                    }
                    match &request {
                        Request::Jobs(args) => ("_rook/jobs", args.clone()),
                        Request::Watch(args) | Request::Report(args) => {
                            ("_rook/project", args.clone())
                        }
                        Request::Events(cursor) => {
                            let owner = session.as_deref().ok_or("Сначала откройте сессию")?;
                            let mut page = json!({"limit":48});
                            match cursor {
                                timeline::Cursor::From(n) => page["from"] = json!(n),
                                timeline::Cursor::Before(n) => page["before"] = json!(n),
                                timeline::Cursor::Latest => {}
                            }
                            (
                                "_rook/project",
                                json!({"action":"history","sessionId":owner,"page":page}),
                            )
                        }
                        Request::Rewind(seq, timeline::Mode::Chat) => {
                            let owner = session.as_deref().ok_or("Сначала откройте сессию")?;
                            (
                                "_rook/project",
                                json!({"action":"branch_before","sessionId":owner,"seq":seq}),
                            )
                        }
                        Request::List(query) => ("session/list", query.params(&cwd, None)),
                        Request::Load(id) => {
                            session = Some(id.clone());
                            (
                                "session/load",
                                json!({"cwd":cwd,"sessionId":id,"mcpServers":[]}),
                            )
                        }
                        _ if session.is_some() => (
                            "session/resume",
                            json!({"cwd":cwd,"sessionId":session,"mcpServers":[]}),
                        ),
                        _ => ("session/new", json!({"cwd":cwd,"mcpServers":[]})),
                    }
                }
                2 => {
                    if matches!(request, Request::Events(_) | Request::Rewind(..)) {
                        return self.history_reply(
                            &request,
                            session.as_deref(),
                            result.clone(),
                            history,
                        );
                    }
                    if let Request::Report(args) = &request {
                        if reading_output {
                            if result["kind"] != "tool_output"
                                || result["bytes"] != output.len()
                                || args["part"] != result["part"]
                            {
                                return Err("Получен неполный вывод".into());
                            }
                            return self.send(Event::Text(output));
                        }
                        if args["action"] == "native_rewind" {
                            let parent = session.as_deref().ok_or("Нет исходной сессии")?;
                            let id = result["session"]
                                .as_str()
                                .ok_or("Проверьте состояние SSH через /diff")?;
                            if result["kind"] != "ssh_rewind_done"
                                || result["parent"] != parent
                                || id.is_empty()
                                || (id != parent) != (args["branch"] == true)
                            {
                                return Err("Проверьте сессию через /resume и /diff".into());
                            }
                            let count = result["journals"]
                                .as_array()
                                .ok_or("Проверьте /diff")?
                                .len();
                            let prior = result["confirmed"].as_u64().unwrap_or(0);
                            let mut message = format!(
                                "Отменено операций SSH · {}",
                                prior.saturating_add(count as u64)
                            );
                            if id != parent {
                                self.send(Event::Session(id.into()))?;
                                message.push_str(&format!("\n\nОткрыта ветка `{id}`\n\nИсходный диалог · `/resume {parent}`"));
                            }
                            return self.send(Event::Text(message));
                        }
                        return self.send(Event::Report(result.clone()));
                    }
                    if session.is_none() {
                        session = Some(result["sessionId"].as_str().ok_or("Нет ID сессии")?.into());
                    }
                    self.send(Event::Session(session.clone().unwrap()))?;
                    if let Some(level) = effort(result) {
                        self.send(Event::Effort(level.to_owned()))?;
                    }
                    let metadata = &result["_meta"]["rook"]["model"];
                    if let (Some(name), Some(revision)) =
                        (metadata["selected"].as_str(), metadata["revision"].as_u64())
                    {
                        self.send(Event::Model(name.to_string(), revision))?;
                    }
                    if matches!(request, Request::Load(_)) {
                        self.send(Event::Replay(std::mem::take(&mut replay)))?;
                        let background = &result["_meta"]["rook"]["detached"];
                        if background["kind"] == "detached"
                            && background["session"].as_str() == session.as_deref()
                        {
                            self.send(Event::Report(background.clone()))?;
                        }
                    }
                    if matches!(request, Request::Load(_))
                        && result["_meta"]["rook"]["recovery"]["truncated"] == true
                    {
                        self.send(Event::Text(
                            "\n\nПоказана только часть истории агентов и сводок.".into(),
                        ))?;
                    }
                    if matches!(request, Request::Load(_)) {
                        self.send(Event::JobsChanged)?;
                    }
                    match &request {
                        Request::Detached(_, policy, _) | Request::Prompt(_, policy, _) => (
                            "session/set_mode",
                            json!({"sessionId":session,"modeId":policy.name()}),
                        ),
                        Request::Effort(level) => (
                            "session/set_config_option",
                            json!({"sessionId":session,"configId":"effort","value":level}),
                        ),
                        Request::Model(name, revision) => {
                            let current = metadata["revision"]
                                .as_u64()
                                .ok_or("Обновите Rook для выбора модели через ACP")?;
                            if revision.is_some_and(|v| v != current) {
                                return Err(
                                    "Модель сессии уже изменилась. Обновите список через /model."
                                        .into(),
                                );
                            }
                            (
                                "_rook/project",
                                json!({"action":"set_model","sessionId":session,"model":name,"revision":current}),
                            )
                        }
                        _ => return Ok(()),
                    }
                }
                3 if matches!(request, Request::Effort(_)) => {
                    let Request::Effort(level) = &request else {
                        unreachable!()
                    };
                    if effort(result) != Some(level.as_str()) {
                        return Err("Rook не подтвердил уровень рассуждения".into());
                    }
                    self.send(Event::Effort(level.to_owned()))?;
                    return self.send(Event::Text(format!(
                        "Уровень рассуждения для сессии · {level}"
                    )));
                }
                3 if matches!(request, Request::Model(..)) => {
                    let Request::Model(name, _) = &request else {
                        unreachable!()
                    };
                    if result["kind"] != "models"
                        || result["selected"].as_str() != Some(name)
                        || !result["revision"].is_u64()
                    {
                        return Err("Выбор модели не подтверждён. Проверьте /model.".into());
                    }
                    return self.send(Event::Report(result.clone()));
                }
                3 if matches!(request, Request::Detached(..)) => {
                    let Request::Detached(goal, _, files) = &request else {
                        unreachable!()
                    };
                    let mut meta = json!({"detached":true});
                    let text = if let Some(name) = team::name(goal) {
                        meta["teamTasks"] = true.into();
                        meta["teamName"] = json!(name);
                        if let Some(role) = team::role(goal) {
                            meta["teamRole"] = json!(role);
                        }
                        team::goal(goal).unwrap()
                    } else {
                        goal
                    };
                    (
                        "session/prompt",
                        json!({"sessionId":session,"prompt":attachments::prompt(text,files),"_meta":{"rook":meta}}),
                    )
                }
                4 if matches!(request, Request::Detached(..)) => {
                    let report = &result["_meta"]["rook"]["detached"];
                    if report["kind"] != "detached"
                        || report["session"].as_str() != session.as_deref()
                        || report["status"] != "running"
                    {
                        return Err(
                            "Запуск не подтверждён. Проверьте /background перед повтором.".into(),
                        );
                    }
                    return self.send(Event::Report(report.clone()));
                }
                3 => {
                    let Request::Prompt(text, policy, files) = &request else {
                        unreachable!()
                    };
                    if let Some(dir) = &record {
                        let target = project_plan::Target {
                            cwd: cwd.clone(),
                            remote: remote.clone(),
                            session: session.clone().unwrap(),
                        };
                        let saved = recovery::Recovery::record_request(
                            dir,
                            target,
                            text,
                            *policy,
                            files.len(),
                        )
                        .map_err(|e| tracing::warn!("saving Rook request failed: {e}"))
                        .ok();
                        self.send(Event::Checkpoint(saved))?;
                    }
                    let goal = checklist::goal(text);
                    let mut params = json!({"sessionId":session,"prompt":attachments::prompt(goal.or_else(||team::goal(text)).unwrap_or(text),files)});
                    if team::goal(text).is_some() {
                        params["_meta"]["rook"]["teamTasks"] = true.into();
                        if let Some(name) = team::name(text) {
                            params["_meta"]["rook"]["teamName"] = json!(name);
                            if let Some(role) = team::role(text) {
                                params["_meta"]["rook"]["teamRole"] = json!(role);
                            }
                        }
                    }
                    if goal.is_some() {
                        params["_meta"]["rook"]["turnChecklist"] = true.into();
                    }
                    ("session/prompt", params)
                }
                _ => {
                    return match result["stopReason"].as_str() {
                        Some("end_turn") => Ok(()),
                        other => Err(format!("Остановка · {}", other.unwrap_or("нет статуса"))),
                    }
                }
            };
            if matches!(method, "session/load" | "session/new" | "session/resume") {
                params["_meta"]["rook"]["sessionModel"] = json!(true);
            }
            expected += 1;
            write(
                pipe,
                json!({"jsonrpc":"2.0","id":expected,"method":method,"params":params}),
            )?;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn compaction_is_a_distinct_event() {
        assert!(matches!(
            update(&json!({"sessionUpdate":"compaction_update","status":"completed"})),
            Some(Event::Compaction(_))
        ));
    }
    #[test]
    fn only_display_user_facing_chunks() {
        let u = json!({"sessionUpdate":"agent_message_chunk","content":{"text":"Hello"}});
        assert!(matches!(update(&u),Some(Event::Text(t)) if t=="Hello"));
        assert!(update(
            &json!({"sessionUpdate":"agent_thought_chunk","content":{"text":"private"}})
        )
        .is_none());
        assert!(matches!(
            update(&json!({"sessionUpdate":"usage_update","used":3,"size":9})),
            Some(Event::Usage(3, 9))
        ));
    }
}
