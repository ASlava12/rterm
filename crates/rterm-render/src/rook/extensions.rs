//! Optional Rook CLI operations. Never render a config dump or forward a
//! catalog entry to a provider without a separate user submission.
use super::*;
use serde::Deserialize;

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Control {
    Toggle(usize),
    Timeout(usize, u64),
    Preview(usize),
    Use(usize),
    Status,
    Reconnect(usize),
}

pub(super) enum Query {
    Config {
        hooks: bool,
        update: Option<(String, String)>,
    },
    Skills(String),
    Preview(String),
    Status(Option<String>),
}
#[derive(Debug, Deserialize)]
pub(super) struct Settings {
    revision: String,
    mcp: Vec<Endpoint>,
    hooks: Vec<Hook>,
}
#[derive(Debug, Deserialize)]
struct Endpoint {
    name: String,
    enabled: bool,
    transport: String,
}
#[derive(Debug, Deserialize)]
struct Hook {
    event: String,
    filtered: bool,
    timeout_secs: u64,
    ui: bool,
    ui_stream: bool,
}
#[derive(Debug, Deserialize)]
pub(super) struct Skill {
    name: String,
    version: String,
    source: String,
    description: String,
    applicable: bool,
    body_tokens: usize,
    mismatches: Vec<String>,
}
#[derive(Debug, Deserialize)]
pub(super) struct Detail {
    name: String,
    version: String,
    source: String,
    body: String,
}
#[derive(Debug, Deserialize)]
pub(super) struct Status {
    servers: Vec<Server>,
    issue: Option<String>,
}
#[derive(Debug, Deserialize)]
struct Server {
    name: String,
    transport: String,
    state: String,
    tools: usize,
    active_requests: usize,
    reconnecting: bool,
    error: Option<String>,
    last_request_error: Option<String>,
}
#[derive(Debug)]
enum Content {
    Settings(Settings, bool),
    Skills(Vec<Skill>),
    Preview(Detail),
    Status(Status),
}
#[derive(Debug)]
pub(super) struct View {
    content: Content,
    confirm: Option<Control>,
    pub title: &'static str,
}

impl Query {
    pub fn args(&self, cmd: &mut Command) {
        cmd.arg("--json");
        match self {
            Self::Config { update, .. } => {
                cmd.args(["config", "extensions"]);
                if let Some((revision, field)) = update {
                    cmd.args(["--revision", revision, "--set", field]);
                }
            }
            Self::Skills(_) => {
                cmd.args(["skills", "ls", "--all"]);
            }
            Self::Preview(name) => {
                cmd.args(["skills", "show", "--", name]);
            }
            Self::Status(None) => {
                cmd.args(["mcp", "status"]);
            }
            Self::Status(Some(name)) => {
                cmd.args(["mcp", "reconnect", "--", name]);
            }
        }
    }
    pub fn error(&self) -> String {
        match self{
            Self::Config{update:Some(_),..}=>"Не удалось подтвердить изменение. Обновите список и проверьте config.toml.",
            Self::Config{..}=>"Не удалось прочитать расширения. Проверьте config.toml и поддержку rook config extensions.",
            Self::Status(_)=>"Не удалось получить состояние MCP. Проверьте rook daemon status и конфигурацию сервера.",
            _=>"Не удалось прочитать навыки проекта. Проверьте rook skills ls.",
        }.into()
    }
    pub fn decode(&self, text: &str) -> Result<View, String> {
        let bad = |_: serde_json::Error| self.error();
        let (title, content) = match self {
            Self::Config { hooks, update } => {
                let config: Settings = serde_json::from_str(text).map_err(bad)?;
                if config.revision.len() != 64
                    || !config.revision.bytes().all(|c| c.is_ascii_hexdigit())
                {
                    return Err(self.error());
                }
                let title = if update.is_some() {
                    "Изменения записаны в config.toml"
                } else if *hooks {
                    "Хуки Rook"
                } else {
                    "Серверы MCP"
                };
                (title, Content::Settings(config, *hooks))
            }
            Self::Skills(filter) => {
                let mut skills: Vec<Skill> = serde_json::from_str(text).map_err(bad)?;
                let q = filter.to_lowercase();
                skills.retain(|s| {
                    s.name.to_lowercase().contains(&q) || s.description.to_lowercase().contains(&q)
                });
                ("Навыки проекта", Content::Skills(skills))
            }
            Self::Preview(name) => {
                let skill: Detail = serde_json::from_str(text).map_err(bad)?;
                if skill.name != *name {
                    return Err(self.error());
                }
                ("Описание навыка", Content::Preview(skill))
            }
            Self::Status(_) => (
                "Подключения MCP · rookd",
                Content::Status(serde_json::from_str(text).map_err(bad)?),
            ),
        };
        Ok(View {
            title,
            content,
            confirm: None,
        })
    }
}
impl View {
    fn skill(&self, index: usize) -> Option<&str> {
        let name = match &self.content {
            Content::Skills(rows) => &rows.get(index).filter(|s| s.applicable)?.name,
            Content::Preview(s) if index == 0 => &s.name,
            _ => return None,
        };
        (!name.is_empty()
            && name.len() <= 128
            && name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.')))
        .then_some(name)
    }
    fn query(&self, control: Control, policy: Policy) -> Option<Query> {
        match control {
            Control::Preview(i) => return Some(Query::Preview(self.skill(i)?.into())),
            _ if policy == Policy::ReadOnly || self.confirm != Some(control) => return None,
            _ => {}
        }
        match (&self.content, control) {
            (Content::Settings(_, false) | Content::Status(_), Control::Status) => {
                Some(Query::Status(None))
            }
            (Content::Settings(c, false), Control::Toggle(i)) => Some(Query::Config {
                hooks: false,
                update: Some((
                    c.revision.clone(),
                    format!("mcp.{i}.enabled={}", !c.mcp.get(i)?.enabled),
                )),
            }),
            (Content::Settings(c, true), Control::Timeout(i, n))
                if i < c.hooks.len() && (1..=3600).contains(&n) =>
            {
                Some(Query::Config {
                    hooks: true,
                    update: Some((c.revision.clone(), format!("hooks.{i}.timeout_secs={n}"))),
                })
            }
            (Content::Status(report), Control::Reconnect(i)) => {
                Some(Query::Status(Some(report.servers.get(i)?.name.clone())))
            }
            _ => None,
        }
    }
}
impl Panel {
    pub(crate) fn extension(&mut self, control: Control, wake: Option<crate::Waker>) {
        if self.busy() {
            return;
        }
        let Some(view) = self
            .project
            .as_ref()
            .filter(|p| p.remote.is_none())
            .and_then(|p| p.extensions.as_ref())
        else {
            return;
        };
        if let Control::Use(i) = control {
            let Some(name) = view.skill(i) else { return };
            if self.question.trim_start().starts_with(['/', '@']) {
                self.chat_notice = Some("Завершите команду перед выбором навыка.".into());
                return;
            }
            let instruction = format!("Используй навык `{name}` через load_skill.");
            if !self.question.lines().any(|line| line == instruction) {
                if self.question.is_empty() {
                    self.question = format!("{instruction}\n");
                } else {
                    self.question.push_str(&format!("\n{instruction}"));
                }
            }
            self.focus_editor = true;
            self.revision = self.revision.wrapping_add(1);
            return;
        }
        let Some(q) = view.query(control, self.policy) else {
            return;
        };
        let draft = std::mem::replace(&mut self.question, view.title.into());
        self.launch(acp::Request::Extension(q), wake);
        self.question = draft;
    }
}

fn confirm(
    ui: &mut egui::Ui,
    pending: &mut Option<Control>,
    op: Control,
    action: &mut Option<gui::Action>,
    warning: &str,
) {
    if *pending != Some(op) {
        return;
    }
    ui.group(|ui| {
        ui.label(warning);
        ui.horizontal_wrapped(|ui| {
            if ui.button("Отмена").clicked() {
                *pending = None;
            }
            if ui.button("Подтвердить").clicked() {
                *action = Some(gui::Action::Extension(op));
            }
        });
    });
}

fn status_button(
    ui: &mut egui::Ui,
    pending: &mut Option<Control>,
    action: &mut Option<gui::Action>,
    label: &str,
) {
    if ui.button(label).clicked() {
        *pending = Some(Control::Status);
    }
    confirm(ui,pending,Control::Status,action,"Получить статус? При первом обращении rookd может запустить настроенные серверы MCP для этой папки.");
}

pub(super) fn view(
    ui: &mut egui::Ui,
    v: &mut View,
    policy: Policy,
    quick: &mut Option<String>,
    action: &mut Option<gui::Action>,
) {
    let editable = policy != Policy::ReadOnly;
    ui.horizontal_wrapped(|ui| {
        for (cmd, label) in [("/skills", "Навыки"), ("/mcp", "MCP"), ("/hooks", "Хуки")] {
            if ui.small_button(label).clicked() {
                *quick = Some(cmd.into());
            }
        }
    });
    let pending = &mut v.confirm;
    match &v.content {
        Content::Settings(settings, hooks) => {
            ui.weak("Личный config.toml · изменения действуют для всех проектов после загрузки настроек Rook.");
            if !editable {
                ui.weak("Только чтение");
            }
            if *hooks {
                if settings.hooks.is_empty() {
                    ui.label("Хуки не настроены.");
                }
                for (i, h) in settings.hooks.iter().enumerate() {
                    ui.push_id(i,|ui|{
                        ui.separator();
                        ui.strong(format!("{} · {}",i+1,h.event));
                        ui.weak(format!("{} с · {}{}",h.timeout_secs,if h.filtered{"с фильтром"}else{"без фильтра"},if h.ui_stream{" · UI stream"}else if h.ui{" · UI"}else{""}));
                        if editable {
                            ui.menu_button("Изменить тайм-аут",|ui|{
                                for n in [5,10,30,60,120,300,600]{
                                    if ui.selectable_label(n==h.timeout_secs,format!("{n} с")).clicked(){
                                        *pending=Some(Control::Timeout(i,n));ui.close_menu();
                                    }
                                }
                            });
                            if let Some(Control::Timeout(index,n))=*pending{
                                if index==i{confirm(ui,pending,Control::Timeout(i,n),action,&format!("Хук №{} · {}. Изменить ожидание с {} до {n} с? Истечение времени может прервать запрос.",i+1,h.event,h.timeout_secs));}
                            }
                        }
                    });
                }
            } else {
                if editable {
                    status_button(ui, pending, action, "Подключения rookd…");
                }
                if settings.mcp.is_empty() {
                    ui.label("В личном файле нет серверов MCP.");
                }
                for (i, s) in settings.mcp.iter().enumerate() {
                    ui.push_id(i,|ui|{
                        ui.separator();
                        ui.strong(&s.name);
                        ui.weak(format!("{} · {}",s.transport,if s.enabled{"Включён"}else{"Выключен"}));
                        if editable{
                            if ui.small_button(if s.enabled{"Выключить…"}else{"Включить…"}).clicked(){*pending=Some(Control::Toggle(i));}
                            let warning=if s.enabled{"Выключить сервер для всех проектов? Открытые подключения могут продолжить работу."}else{"Включить сервер для всех проектов? Rook сможет запускать настроенную программу или обращаться к серверу. Проверьте конфигурацию."};
                            confirm(ui,pending,Control::Toggle(i),action,warning);
                        }
                    });
                }
            }
        }
        Content::Status(report) => {
            ui.weak("Состояние сервера rookd для этой папки. У чатов ACP свои подключения.");
            if editable {
                status_button(ui, pending, action, "Обновить…");
            }
            if let Some(issue) = &report.issue {
                ui.label(issue);
            }
            if report.servers.is_empty() {
                ui.label("Нет подключений.");
            }
            for (i, s) in report.servers.iter().enumerate() {
                ui.push_id(i,|ui|{
                    ui.separator();
                    ui.strong(&s.name);
                    ui.weak(format!("{} · {} · инструментов {} · активных запросов {}",s.transport,s.state,s.tools,s.active_requests));
                    if let Some(error)=s.error.as_ref().or(s.last_request_error.as_ref()){ui.label(error);}
                    if editable && !s.reconnecting && s.state!="disabled"{
                        if ui.small_button("Переподключить…").clicked(){*pending=Some(Control::Reconnect(i));}
                        confirm(ui,pending,Control::Reconnect(i),action,"Обновить соединение rookd по текущей конфигурации? Это может запустить программу сервера.");
                    }
                });
            }
        }
        Content::Skills(rows) => {
            ui.weak("Поиск по названию и описанию · /skills текст");
            if rows.is_empty() {
                ui.label("Нет подходящих навыков.");
            }
            for (i, s) in rows.iter().enumerate() {
                ui.push_id(i, |ui| {
                    ui.separator();
                    ui.strong(&s.name);
                    ui.weak(format!(
                        "{} · {} · ~{} токенов",
                        s.version, s.source, s.body_tokens
                    ));
                    ui.label(&s.description);
                    if !s.applicable {
                        ui.weak(format!("Недоступен · {}", s.mismatches.join(", ")));
                    } else if v.skill(i).is_some() {
                        ui.horizontal_wrapped(|ui| {
                            if ui.small_button("Открыть").clicked() {
                                *action = Some(gui::Action::Extension(Control::Preview(i)));
                            }
                            if ui.small_button("В черновик").clicked() {
                                *action = Some(gui::Action::Extension(Control::Use(i)));
                            }
                        });
                    }
                });
            }
        }
        Content::Preview(s) => {
            ui.strong(&s.name);
            ui.weak(format!("{} · {}", s.version, s.source));
            if ui.button("В черновик").clicked() {
                *action = Some(gui::Action::Extension(Control::Use(0)));
            }
            ui.label(&s.body);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait(p: &mut Panel) {
        let now = Instant::now();
        while p.busy() {
            p.poll_project(None);
            assert!(now.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    fn view(p: &mut Panel) -> &mut View {
        let answer = &p.answer;
        p.project
            .as_mut()
            .unwrap()
            .extensions
            .as_mut()
            .unwrap_or_else(|| panic!("{answer}"))
    }
    fn open(p: &mut Panel, cmd: &str) {
        p.question = cmd.into();
        assert!(p.local(None));
        p.question = "Draft".into();
        wait(p);
        assert_eq!(p.question, "Draft");
    }
    #[test]
    fn selected_skills_keep_questions_in_read_only() {
        let text = "Используй навык `faq` через load_skill.";
        assert_eq!(
            request_policy(Policy::Free, &format!("{text}\nПочему произошла ошибка?")),
            Policy::ReadOnly
        );
        assert_eq!(
            request_policy(Policy::Free, &format!("Как обновить систему?\n{text}")),
            Policy::ReadOnly
        );
        assert_eq!(
            request_policy(Policy::Free, &format!("{text}\nОбнови систему")),
            Policy::Free
        );
    }
    #[test]
    fn only_a_reviewed_visible_setting_can_be_changed() {
        let text = serde_json::json!({"revision":"0".repeat(64),"mcp":[{"name":"lab","transport":"stdio","enabled":false}],"hooks":[]});
        let mut v = Query::Config {
            hooks: false,
            update: None,
        }
        .decode(&text.to_string())
        .unwrap();
        let change = Control::Toggle(0);
        assert!(v.query(change, Policy::Free).is_none());
        v.confirm = Some(change);
        assert!(v.query(change, Policy::ReadOnly).is_none());
        assert!(v.query(Control::Toggle(1), Policy::Free).is_none());
        assert!(
            matches!(v.query(change,Policy::Assist),Some(Query::Config{update:Some((_,value)),..}) if value=="mcp.0.enabled=true")
        );
    }
    #[test]
    #[ignore = "run with tests/rook_extensions.py"]
    fn extensions_round_trip() {
        let mut p = Panel {
            policy: Policy::Assist,
            project: Some(project::Project {
                cwd: std::env::var("RTERM_TEST_PROJECT").unwrap(),
                ..Default::default()
            }),
            ..Default::default()
        };
        open(&mut p, "/skills fixture");
        assert_eq!(view(&mut p).skill(0), Some("fixture-skill"));
        p.extension(Control::Preview(0), None);
        wait(&mut p);
        assert!(
            matches!(&view(&mut p).content,Content::Preview(s) if s.body.contains("fixture body"))
        );
        p.extension(Control::Use(0), None);
        assert!(
            p.question.contains("fixture-skill") && p.question.starts_with("Draft") && !p.busy()
        );
        open(&mut p, "/hooks");
        assert!(!format!("{:?}", view(&mut p)).contains("private"));
        let change = Control::Timeout(0, 60);
        view(&mut p).confirm = Some(change);
        p.extension(change, None);
        wait(&mut p);
        assert!(
            matches!(&view(&mut p).content,Content::Settings(c,true) if c.hooks[0].timeout_secs==60)
        );
        open(&mut p, "/mcp");
        assert!(!format!("{:?}", view(&mut p)).contains("private"));
        p.extension(Control::Status, None);
        assert!(!p.busy());
        view(&mut p).confirm = Some(Control::Status);
        p.extension(Control::Status, None);
        wait(&mut p);
        let Content::Status(status) = &view(&mut p).content else {
            panic!()
        };
        assert!(
            status
                .servers
                .iter()
                .any(|s| s.name == "fixture" && s.tools == 1),
            "{status:?}"
        );
        let change = Control::Reconnect(0);
        view(&mut p).confirm = Some(change);
        p.extension(change, None);
        wait(&mut p);
        assert!(
            matches!(&view(&mut p).content,Content::Status(status) if status.servers[0].state=="connected")
        );
        open(&mut p, "/mcp");
        let change = Control::Toggle(0);
        view(&mut p).confirm = Some(change);
        p.extension(change, None);
        wait(&mut p);
        assert!(matches!(&view(&mut p).content,Content::Settings(c,false) if !c.mcp[0].enabled));
        assert_eq!(p.question, "Draft");
    }
}
