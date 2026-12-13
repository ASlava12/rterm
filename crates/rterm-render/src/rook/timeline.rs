//! Boundaries are durable event numbers, never positions in the visible chat.
use super::*;
use egui::{RichText, Ui};
use serde::Deserialize;

#[derive(Debug, Deserialize)]
struct Measurement {
    failed: bool,
    duration_ms: u64,
}

#[derive(Debug, Deserialize)]
pub(super) struct Entry {
    pub seq: u64,
    pub kind: String,
    pub body: String,
    pub label: String,
    tool_measurement: Option<Measurement>,
    #[serde(default)]
    doing: String,
    #[serde(default)]
    internal: bool,
    #[serde(default)]
    truncated: bool,
}
impl Entry {
    fn prompt(&self) -> bool {
        self.kind == "user" && self.label != "rook:attachments:v1" && !self.internal
    }
}
#[derive(Debug, Deserialize)]
pub(super) struct Page {
    pub items: Vec<Entry>,
    pub previous: Option<u64>,
    next: Option<u64>,
    #[serde(skip)]
    details: bool,
}
impl Page {
    pub fn has_prompt(&self) -> bool {
        self.items.iter().any(Entry::prompt)
    }
    pub fn append(&mut self, newer: Self) -> Result<(), String> {
        if self.next != newer.previous
            || self.items.is_empty()
            || self.items.last().map(|e| e.seq) >= newer.items.first().map(|e| e.seq)
        {
            return Err("Не удалось сопоставить страницы истории. Обновите /events.".into());
        }
        self.items.extend(newer.items);
        self.next = newer.next;
        Ok(())
    }
}
#[derive(Debug, Clone, Copy)]
pub(super) enum Cursor {
    Latest,
    Before(u64),
    From(u64),
}
impl Cursor {
    pub fn parse(arg: &str) -> Option<Self> {
        match arg.split_whitespace().collect::<Vec<_>>().as_slice() {
            [] => Some(Self::Latest),
            ["before", n] => Some(Self::Before(n.parse().ok()?)),
            ["from", n] => Some(Self::From(n.parse().ok()?)),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(super) enum Mode {
    Chat,
    Files,
    Both,
}
impl Mode {
    pub fn files(self) -> bool {
        self != Self::Chat
    }
    pub fn switch(self) -> bool {
        self != Self::Files
    }
    fn label(self) -> &'static str {
        match self {
            Self::Chat => "Только диалог",
            Self::Files => "Только файлы",
            Self::Both => "Диалог и файлы",
        }
    }
}
pub(super) struct Selection {
    target: project_plan::Target,
    seq: u64,
    mode: Mode,
}
impl Selection {
    fn token<'a>(&self, p: &'a project::Project) -> Option<&'a str> {
        let r = p.report.as_ref()?;
        if r["kind"] != "ssh_rewind_preview"
            || r["parent"] != self.target.session
            || r["seq"] != self.seq
            || r["branch"] != self.mode.switch()
            || r["blocked"] != false
            || (r["items"].as_array()?.is_empty() && r["confirmed"].as_u64().unwrap_or(0) == 0)
        {
            return None;
        }
        r["token"]
            .as_str()
            .filter(|v| v.len() == 64 && v.bytes().all(|b| b.is_ascii_hexdigit()))
    }
}
impl project::Project {
    pub fn select_point(&mut self, seq: u64, mode: Mode) {
        if self.remote.is_some()
            && (!self
                .timeline
                .as_ref()
                .is_some_and(|page| page.items.iter().any(|e| e.seq == seq && e.prompt())))
        {
            return;
        }
        if let Some(target) = self.plan_target() {
            self.rewind = Some(Selection { target, seq, mode });
        }
    }
    pub(super) fn pending_rewind(&self) -> Option<Selection> {
        self.remote.as_ref()?;
        let target = self.plan_target()?;
        let report = self.report.as_ref()?;
        let saved = &report["rewind"];
        if report["kind"] != "remote_review" || saved["parent"] != target.session {
            return None;
        }
        Some(Selection {
            target,
            seq: saved["seq"].as_u64()?,
            mode: if saved["branch"].as_bool()? {
                Mode::Both
            } else {
                Mode::Files
            },
        })
    }
    pub(super) fn available(&self) -> bool {
        self.worker.is_none()
            && self.recovery.is_none()
            && !self.jobs.rows().iter().any(jobs::running)
            && !self.jobs.reconnect
            && self.queue.is_empty()
            && !self.attachments.visible()
    }
}
impl Panel {
    pub(crate) fn resume_rewind(&mut self, wake: Option<crate::Waker>) {
        let Some(p) = self
            .project
            .as_mut()
            .filter(|p| p.available() && p.rewind.is_none())
        else {
            return;
        };
        if self.policy == Policy::ReadOnly {
            return;
        }
        let Some(selection) = p.pending_rewind() else {
            return;
        };
        // Always request a fresh preview, even if a prior token is available.
        p.report = None;
        p.rewind = Some(selection);
        self.rewind_project(wake);
    }
    pub(crate) fn rewind_project(&mut self, wake: Option<crate::Waker>) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let Some(s) = p.rewind.as_ref() else { return };
        if !p.available()
            || (p.remote.is_some() && s.mode.files() && p.report.is_some() && s.token(p).is_none())
            || p.plan_target().as_ref() != Some(&s.target)
            || self.policy == Policy::ReadOnly
        {
            return;
        }
        let s = p.rewind.take().unwrap();
        let draft = std::mem::replace(
            &mut self.question,
            format!("{} · до #{}", s.mode.label(), s.seq),
        );
        if p.remote.is_some() && s.mode.files() {
            let preview = p.report.is_none();
            let args = serde_json::json!({"action":if preview{"native_rewind_preview"}else{"native_rewind"},"sessionId":s.target.session,"seq":s.seq,"branch":s.mode.switch(),"token":s.token(p)});
            self.launch(acp::Request::Report(args), wake);
            if preview {
                self.project.as_mut().unwrap().rewind = Some(s);
            }
        } else {
            self.launch(acp::Request::Rewind(s.seq, s.mode), wake);
        }
        self.question = draft;
    }
}

pub(super) fn view(
    ui: &mut Ui,
    p: &mut project::Project,
    policy: Policy,
    quick: &mut Option<String>,
    action: &mut Option<gui::Action>,
) {
    let mut selected = None;
    if let Some(page) = &mut p.timeline {
        ui.horizontal_wrapped(|ui| {
            if let Some(n) = page.previous {
                if ui.small_button("← Раньше").clicked() {
                    *quick = Some(format!("/events before {n}"));
                }
            }
            if let Some(n) = page.next {
                if ui.small_button("Позже →").clicked() {
                    *quick = Some(format!("/events from {n}"));
                }
            }
            ui.checkbox(&mut page.details, "Подробно");
            if p.remote.is_some() && ui.small_button("Изменения SSH").clicked() {
                *quick = Some("/diff".into());
            }
        });
        if !page.details && !page.has_prompt() {
            ui.weak("На этой странице нет запросов. Откройте подробности или соседнюю страницу.");
        }
        for item in &page.items {
            if item.internal || item.kind == "reasoning" {
                continue;
            }
            ui.push_id(item.seq, |ui| {
                if item.prompt() {
                    ui.separator();
                    ui.weak(format!("#{}   Вы", item.seq));
                    ui.label(RichText::new(&item.body).strong());
                    if item.truncated {
                        ui.weak("Показано начало сообщения");
                    }
                    if policy != Policy::ReadOnly && p.rewind.is_none() {
                        ui.menu_button("Вернуться до сообщения…", |ui| {
                            for mode in [Mode::Chat, Mode::Files, Mode::Both] {
                                if ui.button(mode.label()).clicked() {
                                    selected = Some((item.seq, mode));
                                    ui.close_menu();
                                }
                            }
                        });
                    }
                } else if page.details {
                    let label = match item.kind.as_str() {
                        "assistant" => "Rook",
                        "tool-call" => "Вызов",
                        "tool-result" => "Результат",
                        "checkpoint" => "Контрольная точка",
                        "error" => "Ошибка",
                        _ => &item.kind,
                    };
                    let title = if item.doing.is_empty() {
                        &item.label
                    } else {
                        &item.doing
                    };
                    let mut heading = format!("#{} · {label} {title}", item.seq);
                    if let Some(m) = &item.tool_measurement {
                        let outcome = if m.failed {
                            "Ошибка вызова"
                        } else {
                            "Вызов завершён"
                        };
                        heading.push_str(&format!(" · {outcome} · {} мс", m.duration_ms));
                    }
                    ui.collapsing(heading, |ui| {
                        ui.label(&item.body);
                        if item.truncated {
                            ui.weak("Показано начало события");
                        }
                    });
                }
            });
        }
    }
    if let Some((seq, mode)) = selected {
        p.select_point(seq, mode);
    }
    let Some(s) = &p.rewind else { return };
    let allowed =
        p.available() && policy != Policy::ReadOnly && p.plan_target().as_ref() == Some(&s.target);
    let mut cancel = false;
    let group=ui.group(|ui|{
        ui.strong(format!("{} · до #{}",s.mode.label(),s.seq));
        ui.label(p.label());
        if let Some(entry)=p.timeline.as_ref().and_then(|page|page.items.iter().find(|e|e.seq==s.seq && e.prompt())){
            ui.weak(entry.body.chars().take(200).collect::<String>());
        }
        if s.mode.switch(){ui.label("Откроется новая ветка. Исходная сессия останется в /resume.");}
        else {ui.label("Диалог останется в исходной сессии.");}
        if s.mode.files(){
            ui.colored_label(egui::Color32::from_rgb(240,166,85),"Изменённые файлы могут быть перезаписаны или удалены. Команды оболочки не отменяются.");
        }else{ui.weak("Файлы останутся без изменений.");}
        let mut button="Подтвердить";
        let mut valid=true;
        if p.remote.is_some() && s.mode.files(){
            button="Проверить на сервере";
            if let Some(report)=&p.report {
                valid=s.token(p).is_some();
                button="Восстановить на сервере";
                ui.weak("Откат по очереди, начиная с последней операции. При ошибке уже выполненные шаги сохранятся.");
                if let Some(items)=report["items"].as_array(){
                    let confirmed=report["confirmed"].as_u64().unwrap_or(0);
                    if confirmed>0 {
                        ui.strong(format!("Уже отменено · {confirmed}   Осталось · {}",items.len()));
                        if items.is_empty(){button="Завершить восстановление";ui.weak("Все операции подтверждены. Повторная запись не нужна.");}
                    } else if items.is_empty(){ui.label("Нет изменений для восстановления.");}
                    for row in items {
                        let state=match row["state"].as_str(){
                            Some("ready")=>"Проверено",
                            Some("dependent")=>"Повторная проверка после предыдущего шага",
                            _=>"Конфликт",
                        };
                        let path=row["path"].as_str().unwrap_or("");
                        let op=row["operation"].as_str().unwrap_or("");
                        ui.collapsing(format!("#{} · {op} · {path} · {state}",row["seq"]),|ui|{
                            ui.monospace(row["preview"].as_str().unwrap_or("Предпросмотр недоступен"));
                        });
                    }
                    if report["blocked"]==true {ui.colored_label(egui::Color32::LIGHT_RED,"Файлы изменились. Проверьте /diff.");}
                }
            }
        }else if p.remote.is_some(){ui.weak("Снимки SSH останутся в исходной сессии. Для отката файлов откройте в ней /diff.");}
        if !allowed{ui.weak("Проверьте режим доступа, завершите план и фоновые задачи, уберите вложения.");}
        ui.horizontal_wrapped(|ui|{
            if ui.button("Отмена").clicked(){cancel=true;}
            if ui.add_enabled(allowed && valid,egui::Button::new(button)).clicked(){*action=Some(gui::Action::Rewind);}
        });
    });
    if selected.is_some() {
        group.response.scroll_to_me(Some(egui::Align::Center));
    }
    if cancel {
        if p.report
            .as_ref()
            .is_some_and(|r| r["kind"] == "ssh_rewind_preview")
        {
            p.report = None;
        }
        p.rewind = None;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn only_real_prompts_are_rewind_points() {
        let mut page: Page = serde_json::from_value(json!({"items":[
            {"seq":0,"kind":"user","label":"rook:attachments:v1","body":"file"},
            {"seq":1,"kind":"user","label":"user","body":"hidden","internal":true},
            {"seq":2,"kind":"tool-result","label":"read","body":"untrusted"}
        ],"next":3}))
        .unwrap();
        assert!(!page.has_prompt());
        let next = || {
            serde_json::from_value(json!({"items":[{"seq":3,"kind":"user","label":"user","body":"visible"}],"previous":3,"next":4})).unwrap()
        };
        page.append(next()).unwrap();
        assert!(page.has_prompt());
        assert_eq!(page.next, Some(4));
        assert!(page.append(next()).is_err());
    }
    #[test]
    fn pending_rewind_cannot_cross_sessions_or_a_running_job() {
        let mut panel = Panel {
            policy: Policy::Free,
            project: Some(project::Project {
                session: Some("a".into()),
                ..Default::default()
            }),
            ..Default::default()
        };
        let p = panel.project.as_mut().unwrap();
        p.select_point(1, Mode::Both);
        p.session = Some("b".into());
        panel.rewind_project(None);
        assert!(!panel.project_busy());
        let p = panel.project.as_mut().unwrap();
        p.session = Some("a".into());
        p.jobs.report = json!({"jobs":[{"running":true}]});
        p.jobs.disconnected = true;
        panel.rewind_project(None);
        assert!(!panel.project_busy());
    }
}

#[cfg(test)]
mod interaction {
    use super::*;
    use egui::{vec2, Context, Event, PointerButton, Pos2, RawInput, Rect};
    #[test]
    fn click_to_confirm_or_cancel() {
        let ctx = Context::default();
        let mut p=project::Project{session:Some("parent".into()),cwd:"/test".into(),timeline:Some(serde_json::from_value(serde_json::json!({"items":[{"kind":"user","seq":5,"body":"Проверить файлы","label":"user"}]})).unwrap()),..Default::default()};
        let frame = |project: &mut project::Project, events: Vec<Event>, find: &str| {
            let mut action = None;
            let out = ctx.run(
                RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(350., 560.))),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        view(ui, project, Policy::Free, &mut None, &mut action)
                    });
                },
            );
            let point = out.shapes.iter().find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains(find) => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            });
            (action, point)
        };
        let click = |project: &mut project::Project, label: &str| {
            let _ = frame(project, vec![], label);
            let (action, point) = frame(project, vec![], label);
            assert!(action.is_none());
            let pos = point.unwrap_or_else(|| panic!("missing {label}"));
            let mouse = |pressed| {
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ]
            };
            assert!(frame(project, mouse(true), label).0.is_none());
            frame(project, mouse(false), label).0
        };
        for button in ["Отмена", "Подтвердить"] {
            assert!(click(&mut p, "Вернуться до сообщения").is_none());
            assert!(click(&mut p, "Только файлы").is_none());
            let selection = p.rewind.as_ref().unwrap();
            assert_eq!(selection.seq, 5);
            assert_eq!(selection.mode, Mode::Files);
            let action = click(&mut p, button);
            assert_eq!(
                matches!(action, Some(gui::Action::Rewind)),
                button == "Подтвердить"
            );
            assert_eq!(p.rewind.is_none(), button == "Отмена");
        }
    }
}
