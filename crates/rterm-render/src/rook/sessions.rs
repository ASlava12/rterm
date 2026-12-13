//! Workspace-scoped ACP session discovery. Cursors stay opaque on the client.
use super::{acp, gui::Action, Panel};
use egui::{Color32, Key, RichText, Ui};
use serde_json::{json, Value};
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) enum Control {
    Search,
    Next,
    Previous,
    Close,
    Open(usize),
}

#[derive(Clone, Debug, Default)]
pub(super) struct Query {
    text: String,
    cursors: Vec<String>,
}

impl Query {
    pub fn params(&self, cwd: &str, cursor: Option<&str>) -> Value {
        let mut p = json!({"cwd":cwd,"_meta":{"rook":{"browse":true,"query":self.text}}});
        if let Some(key) = cursor.or_else(|| self.cursors.last().map(String::as_str)) {
            p["cursor"] = key.into();
        }
        p
    }
}

#[derive(Default, Debug)]
pub(super) struct Page {
    query: Query,
    next: Option<String>,
    pub(super) details: HashMap<String, String>,
    pub rows: Vec<(String, String)>,
}
fn age(timestamp: u64) -> String {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
        .saturating_sub(timestamp);
    match secs {
        0..=59 => "только что".into(),
        60..=3599 => format!("{} мин назад", secs / 60),
        3600..=86399 => format!("{} ч назад", secs / 3600),
        _ => format!("{} дн. назад", secs / 86400),
    }
}
impl Page {
    pub fn parse(query: &Query, result: &Value, skipped: &[String]) -> Result<Self, String> {
        let sessions = result["sessions"]
            .as_array()
            .filter(|s| s.len() <= 256)
            .ok_or("Некорректный список сессий")?;
        let mut page = Self {
            query: query.clone(),
            ..Default::default()
        };
        if !result["nextCursor"].is_null() {
            let cursor = result["nextCursor"]
                .as_str()
                .filter(|s| !s.is_empty() && s.len() <= 256)
                .ok_or("Некорректный курсор истории")?;
            if skipped.iter().chain(&query.cursors).any(|s| s == cursor) {
                return Err("Rook вернул повторную страницу".into());
            }
            page.next = Some(cursor.into());
        }
        let extended = result["_meta"]["rook"]["browse"] == true;
        let needle = query.text.to_lowercase();
        for row in sessions {
            let id = row["sessionId"]
                .as_str()
                .filter(|s| {
                    !s.is_empty()
                        && s.len() <= 64
                        && s.bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
                })
                .ok_or("Некорректный ID сессии")?;
            let title = row["title"].as_str().unwrap_or("").trim();
            if !extended
                && !title.to_lowercase().contains(&needle)
                && !id.to_lowercase().contains(&needle)
            {
                continue;
            }
            let info = &row["_meta"]["rook"];
            let mut fields = Vec::new();
            match info["detached"].as_str() {
                Some("running") => fields.push("В фоне".into()),
                Some("stopping") => fields.push("Остановка".into()),
                Some("check") => fields.push("Проверить задачу".into()),
                _ => {}
            }
            if let Some(t) = info["updated"].as_u64() {
                fields.push(age(t));
            }
            if let Some(m) = info["model"].as_str().filter(|s| !s.is_empty()) {
                fields.push(m.chars().take(80).collect());
            }
            fields.push(id[id.len().saturating_sub(8)..].to_string());
            if page.details.insert(id.into(), fields.join(" · ")).is_none() {
                page.rows
                    .push((id.into(), title.chars().take(1200).collect()));
            }
        }
        if !extended {
            page.rows.reverse();
        }
        Ok(page)
    }
    pub fn skip(&self) -> Option<&str> {
        if self.rows.is_empty() {
            self.next.as_deref()
        } else {
            None
        }
    }
}
#[derive(Default)]
pub(super) struct Browser {
    pub draft: String,
    pub page: Page,
    pub error: Option<String>,
    pub focus: bool,
    selected: usize,
}
impl Browser {
    pub fn new(query: &str) -> Self {
        Self {
            draft: query.chars().take(256).collect(),
            ..Default::default()
        }
    }
    fn query(&self, op: Control) -> Option<Query> {
        let mut q = self.page.query.clone();
        match op {
            Control::Search => {
                return Some(Query {
                    text: self.draft.trim().into(),
                    cursors: vec![],
                })
            }
            Control::Next => q.cursors.push(self.page.next.clone()?),
            Control::Previous => {
                q.cursors.pop()?;
            }
            _ => return None,
        }
        Some(q)
    }
    pub fn replace(&mut self, mut page: Page) -> Vec<(String, String)> {
        self.selected = 0;
        self.focus = true;
        self.error = None;
        let rows = std::mem::take(&mut page.rows);
        self.page = page;
        rows
    }
}
impl Panel {
    pub(crate) fn browse_sessions(&mut self, op: Control, wake: Option<crate::Waker>) {
        let Some(p) = &mut self.project else { return };
        let Some(browser) = &mut p.browser else {
            return;
        };
        if op == Control::Close {
            p.worker = None;
            p.browser = None;
            p.sessions.clear();
            self.focus_editor = true;
            return;
        }
        if p.worker.is_some() {
            return;
        }
        if let Control::Open(i) = op {
            let Some((id, _)) = p.sessions.get(i) else {
                return;
            };
            let id = id.clone();
            let draft = std::mem::replace(&mut self.question, format!("/resume {id}"));
            self.launch(acp::Request::Load(id), wake);
            self.question = draft;
            return;
        }
        let Some(query) = browser.query(op) else {
            return;
        };
        browser.error = None;
        p.worker = Some(acp::start(
            p.cwd.clone(),
            p.remote.clone(),
            p.session.clone(),
            acp::Request::List(query),
            wake,
        ));
    }

    pub(super) fn session_view(
        &mut self,
        ui: &mut Ui,
        active: bool,
        accent: Color32,
    ) -> Option<Action> {
        let p = self.project.as_mut()?;
        let label = p.label();
        let b = p.browser.as_mut()?;
        let busy = p.worker.is_some();
        let mut op = None;
        ui.horizontal(|ui| {
            if ui.button("‹ Назад").clicked() {
                op = Some(Control::Close);
            }
            ui.strong("Сессии");
            if busy {
                ui.spinner();
            }
        });
        ui.add(egui::Label::new(RichText::new(&label).weak().small()).truncate())
            .on_hover_text(label);
        let mut move_to = false;
        if active && !busy {
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowDown)) {
                b.selected = (b.selected + 1).min(p.sessions.len().saturating_sub(1));
                move_to = true;
            }
            if ui.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::ArrowUp)) {
                b.selected = b.selected.saturating_sub(1);
                move_to = true;
            }
        }
        let enter = active && !busy && super::gui::plain_enter(ui);
        let editor = ui.make_persistent_id("session-search");
        if active
            && !busy
            && (b.focus
                || ui.input(|i| {
                    i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Ime(_)
                        )
                    })
                }))
        {
            ui.memory_mut(|m| m.request_focus(editor));
            b.focus = false;
        }
        ui.horizontal(|ui| {
            ui.add_enabled(
                !busy,
                egui::TextEdit::singleline(&mut b.draft)
                    .id(editor)
                    .char_limit(256)
                    .hint_text("Название или ID")
                    .desired_width((ui.available_width() - 76.).max(40.)),
            );
            if ui.add_enabled(!busy, egui::Button::new("Найти")).clicked() {
                op = Some(Control::Search);
            }
        });
        let changed = b.page.query.text != b.draft.trim();
        if enter {
            op = Some(if changed || p.sessions.is_empty() || b.error.is_some() {
                Control::Search
            } else {
                Control::Open(b.selected)
            });
        }
        ui.horizontal_wrapped(|ui| {
            if ui
                .add_enabled(
                    !busy && !changed && !b.page.query.cursors.is_empty(),
                    egui::Button::new("‹"),
                )
                .clicked()
            {
                op = Some(Control::Previous);
            }
            ui.weak(format!(
                "Стр. {} · {}",
                1 + b.page.query.cursors.len(),
                p.sessions.len()
            ));
            if ui
                .add_enabled(
                    !busy && !changed && b.page.next.is_some(),
                    egui::Button::new("›"),
                )
                .clicked()
            {
                op = Some(Control::Next);
            }
        });
        if let Some(e) = &b.error {
            ui.colored_label(Color32::LIGHT_RED, e);
        }
        if changed {
            ui.weak("Enter · искать во всех сессиях проекта");
        } else if p.sessions.is_empty() && !busy && b.error.is_none() {
            ui.weak(if b.page.next.is_some() {
                "Нет совпадений на странице. Перейдите дальше."
            } else {
                "Сессии не найдены"
            });
        }
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("sessions", &b.page.query.text, b.page.query.cursors.last()))
            .show(ui, |ui| {
                for (i, (id, title)) in p.sessions.iter().enumerate() {
                    let name = if title.is_empty() {
                        "Без названия"
                    } else {
                        title
                    };
                    let selected = i == b.selected;
                    let text = RichText::new(name).color(if selected {
                        accent
                    } else {
                        ui.visuals().text_color()
                    });
                    let row = ui
                        .add_enabled(
                            !busy && !changed,
                            egui::Button::new(text)
                                .selected(selected)
                                .truncate()
                                .min_size(egui::vec2(ui.available_width(), 24.)),
                        )
                        .on_hover_text(format!("{name}\n{id}"));
                    if selected && move_to {
                        row.scroll_to_me(Some(egui::Align::Center));
                    }
                    if row.clicked() {
                        op = Some(Control::Open(i));
                    }
                    let current = if p.session.as_ref() == Some(id) {
                        "Открыта · "
                    } else {
                        ""
                    };
                    ui.add(
                        egui::Label::new(
                            RichText::new(format!(
                                "{current}{}",
                                b.page.details.get(id).unwrap_or(id)
                            ))
                            .weak()
                            .small(),
                        )
                        .truncate(),
                    );
                }
            });
        if active && ui.input(|i| i.key_pressed(Key::Escape)) {
            op = Some(Control::Close);
        }
        op.map(Action::Browse)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::rook::project::Project;
    use egui::{Context, Event, RawInput};
    #[test]
    fn cursor_navigation_skips_empty_pages_without_looping() {
        let mut b = Browser::new("клиент");
        let q = b.query(Control::Search).unwrap();
        let skipped = Page::parse(
            &q,
            &json!({"sessions":[{"sessionId":"1","title":"other"}],"nextCursor":"opaque"}),
            &[],
        )
        .unwrap();
        assert_eq!(skipped.skip(), Some("opaque"));
        let response =
            json!({"sessions":[{"sessionId":"2","title":"Клиент SSH"}],"nextCursor":"older"});
        let page = Page::parse(&q, &response, &["opaque".into()]).unwrap();
        assert_eq!(b.replace(page)[0].0, "2");
        let next = b.query(Control::Next).unwrap();
        assert_eq!(next.params("/root", None)["cursor"], "older");
        assert!(Page::parse(&next, &response, &[]).is_err());
        b.replace(Page::parse(&next, &json!({"sessions":[]}), &[]).unwrap());
        assert!(b.query(Control::Previous).unwrap().cursors.is_empty());
        b.draft.clear();
        assert!(b.query(Control::Search).unwrap().cursors.is_empty());
    }
    #[test]
    fn keyboard_search_and_open_leave_draft_alone() {
        let mut b = Browser::new("");
        let rows=b.replace(Page::parse(&Query::default(),&json!({"sessions":[{"sessionId":"t","title":"Старая"},{"sessionId":"s","title":"Новая"}]}),&[]).unwrap());
        let mut p = Panel {
            question: "черновик".into(),
            project: Some(Project {
                browser: Some(b),
                sessions: rows,
                ..Default::default()
            }),
            ..Default::default()
        };
        let ctx = Context::default();
        let mut frame = |events| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(320., 480.));
            let mut action = None;
            let _ = ctx.run(
                RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    action = p.widgets(ctx, rect, "pane", true, false).or(action);
                },
            );
            action
        };
        let key = |key| Event::Key {
            key,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Default::default(),
        };
        frame(vec![]);
        frame(vec![key(Key::ArrowDown)]);
        assert_eq!(
            frame(vec![key(Key::Enter)]),
            Some(Action::Browse(Control::Open(1)))
        );
        let mut release = key(Key::Enter);
        if let Event::Key { pressed, .. } = &mut release {
            *pressed = false;
        }
        frame(vec![release]);
        assert_eq!(
            frame(vec![Event::Text("поиск".into()), key(Key::Enter)]),
            Some(Action::Browse(Control::Search))
        );
        assert_eq!(
            frame(vec![key(Key::Escape)]),
            Some(Action::Browse(Control::Close))
        );
        p.browse_sessions(Control::Close, None);
        assert!(p.project.unwrap().browser.is_none());
        assert_eq!(p.question, "черновик");
    }
}
