//! A temporary loopback view of one project chat. Only the UI thread may
//! resolve the target, take a snapshot or launch a new ACP turn.
use super::{project::Project, project_plan::Target, request_policy, Panel, Policy};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    body::{Bytes, Incoming},
    header,
    server::conn::http1,
    service::service_fn,
    Request, Response, StatusCode,
};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{
    convert::Infallible,
    net::TcpListener,
    sync::{mpsc, Arc},
    time::{Duration, Instant},
};
use subtle::ConstantTimeEq;
use tokio::sync::oneshot;

const LIFETIME: Duration = Duration::from_secs(30 * 60);
type Reply = Result<Value, StatusCode>;
#[derive(Deserialize)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
enum Command {
    State {},
    Send { version: u64, text: String },
    Stop { version: u64 },
}
struct Pending {
    command: Command,
    answer: oneshot::Sender<Reply>,
}
struct Server {
    host: String,
    token: String,
    tx: mpsc::SyncSender<Pending>,
    wake: Option<crate::Waker>,
}
pub(super) struct Link {
    target: Target,
    port: u16,
    token: String,
    end: Instant,
    requests: mpsc::Receiver<Pending>,
    close: oneshot::Sender<()>,
    version: u64,
    sent: bool,
    allow: bool,
}

fn response(status: StatusCode, kind: &str, data: impl Into<Bytes>) -> Response<Full<Bytes>> {
    const CSP:&str="default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; base-uri 'none'; frame-ancestors 'none'; form-action 'none'";
    Response::builder()
        .status(status)
        .header(header::CONTENT_TYPE, kind)
        .header(header::CACHE_CONTROL, "no-store")
        .header("referrer-policy", "no-referrer")
        .header("x-content-type-options", "nosniff")
        .header("cross-origin-resource-policy", "same-origin")
        .header("content-security-policy", CSP)
        .body(Full::new(data.into()))
        .unwrap()
}
async fn route(
    server: &Server,
    req: Request<Incoming>,
) -> Result<Response<Full<Bytes>>, StatusCode> {
    let headers = req.headers();
    if headers.get(header::HOST).and_then(|v| v.to_str().ok()) != Some(&server.host)
        || req.uri().authority().is_some()
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let path = req.uri().path();
    if req.method() == "GET" {
        return match path {
            "/" => Ok(response(
                StatusCode::OK,
                "text/html; charset=utf-8",
                include_str!("companion.html"),
            )),
            "/app.js" => Ok(response(
                StatusCode::OK,
                "text/javascript; charset=utf-8",
                include_str!("companion.js"),
            )),
            "/app.css" => Ok(response(
                StatusCode::OK,
                "text/css; charset=utf-8",
                include_str!("companion.css"),
            )),
            _ => Err(StatusCode::NOT_FOUND),
        };
    }
    if req.method() != "POST" || path != "/api" {
        return Err(StatusCode::NOT_FOUND);
    }
    if headers.get(header::ORIGIN).and_then(|v| v.to_str().ok())
        != Some(&format!("http://{}", server.host))
        || !headers
            .get("x-rterm-key")
            .is_some_and(|v| bool::from(v.as_bytes().ct_eq(server.token.as_bytes())))
    {
        return Err(StatusCode::FORBIDDEN);
    }
    let body = Limited::new(req.into_body(), 16384)
        .collect()
        .await
        .map_err(|_| StatusCode::PAYLOAD_TOO_LARGE)?
        .to_bytes();
    let command = serde_json::from_slice(&body).map_err(|_| StatusCode::BAD_REQUEST)?;
    let (answer, rx) = oneshot::channel();
    server
        .tx
        .try_send(Pending { command, answer })
        .map_err(|_| StatusCode::SERVICE_UNAVAILABLE)?;
    if let Some(w) = &server.wake {
        let _ = w.proxy.send_event(crate::UserEvent::RookBrowser);
    }
    let data = rx.await.map_err(|_| StatusCode::GONE)??;
    Ok(response(
        StatusCode::OK,
        "application/json",
        data.to_string(),
    ))
}

async fn connection(stream: tokio::net::TcpStream, server: Arc<Server>) {
    let service = service_fn(move |req| {
        let server = server.clone();
        async move {
            let res = route(&server, req)
                .await
                .unwrap_or_else(|status| response(status, "text/plain", ""));
            Ok::<_, Infallible>(res)
        }
    });
    let conn = http1::Builder::new()
        .keep_alive(false)
        .max_buf_size(32768)
        .serve_connection(TokioIo::new(stream), service);
    let _ = tokio::time::timeout(Duration::from_secs(6), conn).await;
}

async fn serve(
    socket: TcpListener,
    server: Arc<Server>,
    mut stop: oneshot::Receiver<()>,
    end: Instant,
) {
    let Ok(listener) = tokio::net::TcpListener::from_std(socket) else {
        return;
    };
    let mut connections = tokio::task::JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = &mut stop => break,
            _ = tokio::time::sleep_until(end.into()) => break,
            Some(_) = connections.join_next(), if !connections.is_empty() => {},
            accepted = listener.accept(), if connections.len() < 16 => {
                let Ok((stream, _)) = accepted else { break };
                connections.spawn(connection(stream, server.clone()));
            }
        }
    }
}

impl Link {
    fn start(target: Target, allow: bool, wake: Option<crate::Waker>) -> Result<Self, String> {
        let mut random = [0u8; 32];
        getrandom::fill(&mut random).map_err(|e| e.to_string())?;
        let token = random
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect::<String>();
        let socket = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        socket.set_nonblocking(true).map_err(|e| e.to_string())?;
        let addr = socket.local_addr().map_err(|e| e.to_string())?;
        let (tx, requests) = mpsc::sync_channel(8);
        let (close, stop) = oneshot::channel();
        let server = Arc::new(Server {
            host: addr.to_string(),
            token: token.clone(),
            tx,
            wake,
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| e.to_string())?;
        let end = Instant::now() + LIFETIME;
        std::thread::Builder::new()
            .name("rterm-link".into())
            .spawn(move || {
                runtime.block_on(serve(socket, server.clone(), stop, end));
                if let Some(w) = &server.wake {
                    let _ = w.proxy.send_event(crate::UserEvent::RookBrowser);
                }
            })
            .map_err(|e| e.to_string())?;
        Ok(Self {
            target,
            port: addr.port(),
            token,
            end,
            requests,
            close,
            version: 0,
            sent: false,
            allow,
        })
    }
    fn url(&self) -> String {
        format!("http://127.0.0.1:{}/#{}", self.port, self.token)
    }
    pub fn advance(&mut self) {
        self.sent = false;
        self.version = self.version.wrapping_add(1);
    }
}
fn tail(text: &str, limit: usize) -> &str {
    let mut i = text.len().saturating_sub(limit);
    while !text.is_char_boundary(i) {
        i += 1;
    }
    &text[i..]
}
impl crate::App {
    pub(crate) fn poll_linked_chats(&mut self) {
        for panel in self.rook.iter_mut().chain(self.rook_background.iter_mut()) {
            if panel.project.as_ref().is_some_and(|p| p.link.is_some()) {
                panel.poll_project(self.waker.clone());
                panel.poll_browser(self.waker.clone());
            }
        }
    }
}

impl Panel {
    fn handle_browser(&mut self, cmd: Command, wake: Option<crate::Waker>) -> Reply {
        let p = self.project.as_ref().ok_or(StatusCode::GONE)?;
        let link = p.link.as_ref().ok_or(StatusCode::GONE)?;
        if p.plan_target().as_ref() != Some(&link.target) || link.end <= Instant::now() || p.loading
        {
            return Err(StatusCode::GONE);
        }
        let can_send = link.allow
            && !self.busy()
            && !self.pending_decision()
            && self.planned.is_none()
            && p.available()
            && !p.queue_paused
            && p.execution.is_none()
            && p.planning.is_none()
            && p.browser.is_none();
        let can_stop = link.sent
            && p.accepting
            && p.worker.is_some()
            && p.queue.is_empty()
            && p.steering.pending.is_none();
        let policy = if self.policy == Policy::ReadOnly {
            Policy::ReadOnly
        } else {
            Policy::Assist
        };
        match cmd {
            Command::State {} => {
                let mut turns: Vec<_> = self.history.iter().rev()
                    .filter(|t| t.journal.as_ref().is_some_and(|j|j.target==link.target))
                    .take(5)
                    .map(|t|json!({"question":tail(&t.question,4096),"answer":tail(&t.answer,12000)}))
                    .collect();
                turns.reverse();
                if p.prompt_log {
                    turns.push(
                        json!({"question":tail(&self.sent,8192),"answer":tail(&self.answer,48000)}),
                    );
                }
                let actions: Vec<_> = p
                    .tasks
                    .iter()
                    .rev()
                    .take(12)
                    .rev()
                    .map(|t| json!({"title":tail(&t.title,220),"status":t.status}))
                    .collect();
                let agents: Vec<_> = p
                    .agents
                    .iter()
                    .skip(p.team_start)
                    .take(16)
                    .map(|a| json!({"title":tail(&a.title,120),"status":a.label()}))
                    .collect();
                Ok(
                    json!({"turns":turns,"actions":actions,"agents":agents,"busy":self.busy(),
                    "pending":self.pending_decision(),"version":link.version,"send":can_send,"stop":can_stop,
                    "mode":if link.allow{policy.title()}else{"Просмотр"},"seconds":link.end.saturating_duration_since(Instant::now()).as_secs()}),
                )
            }
            Command::Send { version, text } if can_send && version == link.version => {
                let text = text.trim();
                if text.is_empty()
                    || text.len() > 8192
                    || text.starts_with(['/', '@'])
                    || text.contains('\0')
                {
                    return Err(StatusCode::BAD_REQUEST);
                }
                let request = self.user_prompt(text.into(), request_policy(policy, text), vec![]);
                let draft = std::mem::replace(&mut self.question, text.into());
                let focus = self.focus_editor;
                self.launch(request, wake);
                self.focus_editor = focus;
                self.question = draft;
                if let Some(link) = self.project.as_mut().and_then(|p| p.link.as_mut()) {
                    link.sent = true;
                }
                Ok(json!({"accepted":true}))
            }
            Command::Stop { version } if can_stop && version == link.version => {
                let p = self.project.as_mut().unwrap();
                p.stop();
                p.notice = "Остановлено из браузера".into();
                p.link.as_mut().unwrap().advance();
                Ok(json!({"accepted":true}))
            }
            _ => Err(StatusCode::CONFLICT),
        }
    }
    pub(super) fn poll_browser(&mut self, wake: Option<crate::Waker>) {
        for _ in 0..8 {
            let Some(p) = self.project.as_mut() else {
                return;
            };
            let Some(link) = p.link.as_ref() else { return };
            if link.end <= Instant::now()
                || p.plan_target().as_ref() != Some(&link.target)
                || link.close.is_closed()
            {
                p.link = None;
                return;
            }
            let Ok(message) = link.requests.try_recv() else {
                return;
            };
            if !message.answer.is_closed() {
                let reply = self.handle_browser(message.command, wake.clone());
                let _ = message.answer.send(reply);
            }
        }
    }
}
impl Panel {
    pub(crate) fn start_link(&mut self, allow: bool, wake: Option<crate::Waker>) {
        let Some(p) = self
            .project
            .as_mut()
            .filter(|p| p.link_panel && !p.loading && p.link.is_none())
        else {
            return;
        };
        let Some(target) = p.plan_target() else {
            return;
        };
        match Link::start(target, allow, wake) {
            Ok(link) => {
                p.link = Some(link);
                p.link_panel = false;
            }
            Err(e) => self.chat_notice = Some(format!("Не удалось создать ссылку · {e}")),
        }
    }
}

pub(super) fn view(
    ui: &mut egui::Ui,
    p: &mut Project,
    action: &mut Option<super::gui::Action>,
    accent: egui::Color32,
) {
    if let Some(link) = &p.link {
        let mut revoke = false;
        ui.horizontal_wrapped(|ui| {
            ui.ctx().request_repaint_after(Duration::from_secs(30));
            let remaining = link.end.saturating_duration_since(Instant::now()).as_secs();
            let kind = if link.allow {
                "Чат"
            } else {
                "Просмотр"
            };
            ui.colored_label(accent, format!("{kind} · {} мин", remaining.div_ceil(60)))
                .on_hover_text(format!(
                    "SSH-туннель на порт {} с одинаковым номером на обоих устройствах",
                    link.port
                ));
            if ui
                .small_button("Открыть")
                .on_hover_text("Открыть чат в браузере на этом компьютере")
                .clicked()
            {
                let _ = open::that_detached(link.url());
            }
            if ui.small_button("Копировать ссылку").clicked() {
                ui.ctx().copy_text(link.url());
            }
            revoke = ui.small_button("Отключить").clicked();
            if link.sent && p.accepting {
                ui.weak("Запрос из браузера");
            }
        });
        if revoke {
            p.link = None;
            p.link_panel = false;
        }
    } else if p.link_panel {
        if p.session.is_none() || p.loading {
            ui.label("Начните диалог или откройте сессию через /resume.");
        } else {
            ui.label("Ссылка на 30 минут. Любой, у кого она есть, увидит последние сообщения и действия. Для другого устройства нужен SSH-туннель.");
            ui.weak(
                "В чате можно отправлять запросы до уровня Assist. Подтверждения остаются в rterm.",
            );
            ui.horizontal_wrapped(|ui| {
                for (title, allow) in [("Только просмотр", false), ("Разрешить чат", true)]
                {
                    if ui.button(title).clicked() {
                        *action = Some(super::gui::Action::Link(allow));
                    }
                }
            });
        }
        if ui.small_button("Закрыть").clicked() {
            p.link_panel = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        io::{Read, Write},
        net::TcpStream,
    };

    fn panel(allow: bool) -> Panel {
        let mut p = Panel {
            project: Some(Project {
                cwd: "project".into(),
                session: Some("one".into()),
                link_panel: true,
                ..Default::default()
            }),
            question: "LOCAL_DRAFT".into(),
            ..Default::default()
        };
        p.start_link(allow, None);
        p
    }
    #[test]
    fn rejects_other_origins_wrong_keys_and_stale_requests() {
        let mut p = panel(false);
        let link = p.project.as_ref().unwrap().link.as_ref().unwrap();
        let host = format!("127.0.0.1:{}", link.port);
        let token = link.token.clone();
        let post = |authority: &str, origin: &str, key: &str| {
            let mut socket = TcpStream::connect(&host).unwrap();
            socket
                .set_read_timeout(Some(Duration::from_secs(3)))
                .unwrap();
            write!(socket,"POST /api HTTP/1.1\r\nHost: {authority}\r\nOrigin: http://{origin}\r\nX-Rterm-Key: {key}\r\nContent-Length: 2\r\n\r\n{{}}").unwrap();
            let mut result = String::new();
            socket.read_to_string(&mut result).unwrap();
            result.starts_with("HTTP/1.1 403")
        };
        assert!(post("invalid", &host, &token));
        assert!(post(&host, "other.invalid", &token));
        assert!(post(&host, &host, "wrong"));
        let send = || Command::Send {
            version: 0,
            text: "question".into(),
        };
        assert_eq!(p.handle_browser(send(), None), Err(StatusCode::CONFLICT));
        assert!(!p
            .handle_browser(Command::State {}, None)
            .unwrap()
            .to_string()
            .contains("LOCAL_DRAFT"));
        let link = p.project.as_mut().unwrap().link.as_mut().unwrap();
        link.allow = true;
        link.advance();
        assert_eq!(p.handle_browser(send(), None), Err(StatusCode::CONFLICT));
        assert_eq!(
            p.handle_browser(Command::Stop { version: 1 }, None),
            Err(StatusCode::CONFLICT)
        );
        assert_eq!(
            p.handle_browser(
                Command::Send {
                    version: 1,
                    text: "/terminal".into()
                },
                None
            ),
            Err(StatusCode::BAD_REQUEST)
        );
        p.project.as_mut().unwrap().session = Some("other".into());
        assert_eq!(
            p.handle_browser(Command::State {}, None),
            Err(StatusCode::GONE)
        );
        p.poll_browser(None);
        assert!(p.project.as_ref().unwrap().link.is_none());
        let start = Instant::now();
        while TcpStream::connect(&host).is_ok() {
            assert!(start.elapsed() < Duration::from_secs(2));
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    #[test]
    fn expired_links_drop_pending_commands_before_launch() {
        let mut p = panel(true);
        p.project.as_mut().unwrap().link.as_mut().unwrap().end = Instant::now();
        assert_eq!(
            p.handle_browser(
                Command::Send {
                    version: 0,
                    text: "question".into()
                },
                None
            ),
            Err(StatusCode::GONE)
        );
        p.poll_browser(None);
        assert!(p.project.as_ref().unwrap().link.is_none());
        assert!(!p.busy());
    }
    #[test]
    #[ignore = "tests/rook_browser.py"]
    fn companion_round_trip() {
        let root = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let (_tx, cancel) = mpsc::channel();
        let profiles: Vec<super::super::project::Remote> = serde_json::from_str(
            &super::super::call(&["acp", "--ssh-profiles"], vec![], &cancel).unwrap(),
        )
        .unwrap();
        for remote in [false, true] {
            let mut p = Panel::default();
            if remote {
                p.select_remote("lab", profiles.clone());
            } else {
                p.project = Some(Project {
                    cwd: root.clone(),
                    ..Default::default()
                });
            }
            p.policy = Policy::Free;
            p.question = "START_BROWSER".into();
            assert!(p.local(None));
            let start = Instant::now();
            while p.project_busy() {
                assert!(start.elapsed() < Duration::from_secs(30));
                p.poll_project(None);
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(p.answer.contains("READY_BROWSER"), "{}", p.answer);
            p.question = "/remote".into();
            assert!(p.local(None));
            p.start_link(true, None);
            p.question = "LOCAL_DRAFT".into();
            let link = p.project.as_ref().unwrap().link.as_ref().unwrap();
            let session = link.target.session.clone();
            let mut child = std::process::Command::new("node")
                .arg(
                    std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                        .join("../../tests/rook_browser.mjs"),
                )
                .stdin(std::process::Stdio::piped())
                .spawn()
                .unwrap();
            writeln!(child.stdin.take().unwrap(), "{}", link.url()).unwrap();
            let mut decision = false;
            loop {
                if start.elapsed() > Duration::from_secs(55) {
                    let _ = child.kill();
                    panic!("browser timeout");
                }
                p.poll_project(None);
                p.poll_browser(None);
                let project = p.project.as_mut().unwrap();
                if !project.permissions.is_empty() && p.sent == "MOBILE_MESSAGE" {
                    decision = true;
                    project.answer(None);
                }
                if let Some(status) = child.try_wait().unwrap() {
                    assert!(status.success(), "{}", p.answer);
                    break;
                }
                std::thread::sleep(Duration::from_millis(10));
            }
            assert!(decision);
            assert_eq!(p.question, "LOCAL_DRAFT");
            assert_eq!(p.project.as_ref().unwrap().session.as_ref(), Some(&session));
            assert!(p.history.iter().any(|t| t.answer.contains("END_BROWSER")));
            assert_eq!(
                p.project.as_ref().unwrap().notice,
                "Остановлено из браузера"
            );
            assert!(!p.project_busy());
            assert_eq!(p.policy, Policy::Free);
        }
    }
}
