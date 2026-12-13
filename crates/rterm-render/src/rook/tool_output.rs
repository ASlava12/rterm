//! Read a single immutable ACP result over a separate, cancellable connection.
use super::{acp, tool_activity::Change, Panel};
use egui::{Color32, Key, Label, RichText, Ui};
use serde_json::{json, Value};

const LIMIT: usize = 16 * 1024 * 1024;
const PAGE: usize = 8192;

pub(super) fn append(out: &mut String, frame: &Value) -> Result<(), String> {
    let part = frame["text"].as_str().ok_or("Нет текста результата")?;
    if frame["offset"] != out.len()
        || part.is_empty()
        || part.len() > 32768
        || out.len() + part.len() > LIMIT
    {
        return Err("Нарушена последовательность или размер вывода".into());
    }
    out.push_str(part);
    Ok(())
}

#[derive(Default)]
pub(super) struct Viewer {
    pub(super) question: Option<super::terminal_output::Question>,
    worker: Option<acp::Worker>,
    title: String,
    changes: bool,
    receipt: Option<String>,
    pub text: String,
    pub error: Option<String>,
    query: String,
    hit: Option<usize>,
    errors: Vec<std::ops::Range<usize>>,
    start: usize,
    reset: bool,
    focus: bool,
}

impl Panel {
    pub(crate) fn open_output(&mut self, widget: u64, changes: bool, wake: Option<crate::Waker>) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        let Some(root) = p.session.as_deref() else {
            return;
        };
        let target = p.plan_target();
        let past = self
            .history
            .iter()
            .filter_map(|t| t.journal.as_ref())
            .filter(|j| Some(&j.target) == target.as_ref())
            .flat_map(|j| j.calls.iter())
            .map(|c| (root, c));
        let Some((owner, call)) = p
            .tasks
            .iter()
            .map(|c| (root, c))
            .chain(
                p.agents
                    .iter()
                    .flat_map(|a| a.calls.iter().map(|c| (a.id.as_str(), c))),
            )
            .chain(past)
            .find(|(_, c)| c.widget == widget)
        else {
            return;
        };
        let Some((seq, object)) = &call.source else {
            return;
        };
        let mut params = json!({"action":"tool_output","sessionId":root,"owner":owner,"seq":seq,"object":object});
        let mut receipt = None;
        if changes {
            match &call.changes {
                Some(Change::Local) => params["part"] = "changes".into(),
                Some(Change::Ssh(id)) if p.remote.is_some() && owner == root => {
                    params = json!({"action":"native_inspect","sessionId":root,"receipt":id});
                    receipt = Some(id.clone());
                }
                _ => return,
            }
        }
        p.viewer = Some(Viewer {
            changes,
            receipt,
            worker: Some(acp::start(
                p.cwd.clone(),
                p.remote.clone(),
                p.session.clone(),
                acp::Request::Report(params),
                wake,
            )),
            title: call.title.clone(),
            focus: true,
            reset: true,
            ..Viewer::default()
        });
    }
}

fn floor(text: &str, mut n: usize) -> usize {
    n = n.min(text.len());
    while !text.is_char_boundary(n) {
        n -= 1;
    }
    n
}

fn match_button(ui: &mut Ui, previous: bool, enabled: bool) -> bool {
    let response = ui
        .add_enabled(
            enabled,
            egui::Button::new("").min_size(egui::vec2(24., 20.)),
        )
        .on_hover_text(if previous {
            "Предыдущее совпадение · Shift+Enter"
        } else {
            "Следующее совпадение · Enter"
        });
    let c = response.rect.center();
    let y = if previous { 2. } else { -2. };
    let stroke = egui::Stroke::new(
        1.5_f32,
        ui.visuals()
            .text_color()
            .gamma_multiply(if enabled { 1. } else { 0.45 }),
    );
    for x in [-4., 4.] {
        ui.painter()
            .line_segment([c + egui::vec2(x, y), c - egui::vec2(0., y)], stroke);
    }
    response.clicked()
}

impl Viewer {
    pub(super) fn terminal(
        title: String,
        text: String,
        exit: Option<i32>,
        scope: &'static str,
    ) -> Self {
        let mut question = super::terminal_output::Question::default();
        question.exit = exit;
        question.scope = scope;
        let errors = super::terminal_output::errors(&text)
            .map(|(i, line)| i..i + line.len())
            .collect();
        Self {
            errors,
            title,
            text,
            question: Some(question),
            focus: true,
            reset: true,
            ..Default::default()
        }
    }

    pub(super) fn locate(&mut self, query: &str) {
        let query: String = query.chars().take(256).collect();
        if query.is_empty() {
            return;
        }
        if let Ok(pattern) = regex::RegexBuilder::new(&regex::escape(&query))
            .case_insensitive(true)
            .build()
        {
            if let Some(m) = pattern.find(&self.text) {
                self.query = m.as_str().to_string();
                self.find(false);
            }
        }
    }

    #[cfg(test)]
    pub(super) fn test_question(&mut self) {
        self.question.as_mut().unwrap().test_round_trip(
            &self.title,
            &self.text[self.start..floor(&self.text, self.start + PAGE)],
        );
    }

    pub fn loading(&self) -> bool {
        self.worker.is_some()
    }
    pub fn poll(&mut self) {
        let Some(worker) = &self.worker else { return };
        match worker.events.try_recv() {
            Ok(acp::Event::Report(report)) if self.receipt.is_some() => {
                let details = &report["details"];
                if report["kind"] != "remote_review"
                    || details["call"].as_str() != self.receipt.as_deref()
                {
                    self.error = Some("Не удалось подтвердить операцию SSH".into());
                } else if let Some(text) = details["preview"].as_str() {
                    self.text = text.to_owned();
                } else {
                    self.error =
                        Some("Фрагмент недоступен. Проверьте запись операции через /diff.".into());
                }
            }
            Ok(acp::Event::Text(text)) if self.receipt.is_none() => {
                self.text = text;
            }
            Ok(acp::Event::Done(Err(e))) => self.error = Some(e),
            Err(std::sync::mpsc::TryRecvError::Empty) => return,
            _ => self.error = Some("Не удалось получить результат".into()),
        }
        self.text
            .retain(|c| !c.is_control() || matches!(c, '\n' | '\t'));
        self.worker = None;
    }
    fn find(&mut self, back: bool) {
        if self.query.is_empty() {
            self.hit = None;
            return;
        }
        let s = &self.text;
        self.hit = if back {
            s[..self.hit.unwrap_or(s.len())]
                .rfind(&self.query)
                .or_else(|| s.rfind(&self.query))
        } else {
            let from = self.hit.map_or(0, |i| i + self.query.len());
            s[from..]
                .find(&self.query)
                .map(|pos| pos + from)
                .or_else(|| s.find(&self.query))
        };
        self.reveal_hit();
    }
    fn jump_error(&mut self, index: usize) {
        let span = self.errors[index].clone();
        self.hit = Some(span.start);
        self.query = self.text[span].to_owned();
        self.reveal_hit();
    }
    fn reveal_hit(&mut self) {
        if let Some(i) = self.hit {
            let s = &self.text;
            let context = floor(s, i.saturating_sub(100));
            self.start = if i < 100 && s[..i].lines().count() < 3 {
                0
            } else {
                s[context..i]
                    .rfind('\n')
                    .map_or(context, |j| context + j + 1)
            };
            self.reset = true;
        }
    }

    pub fn show(&mut self, ui: &mut Ui, active: bool, accent: Color32) -> bool {
        let mut close = active && ui.input(|i| i.key_pressed(Key::Escape));
        ui.horizontal(|ui| {
            close |= ui.button("‹ Назад").clicked();
            ui.add(Label::new(RichText::new(&self.title).strong()).truncate())
                .on_hover_text(&self.title);
        });
        if self.changes {
            ui.weak("Фрагмент на момент правки · текущее состояние в /diff");
        }
        if self.loading() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak("Загружаю вывод…");
            });
            ui.ctx()
                .request_repaint_after(std::time::Duration::from_millis(150));
            return close;
        }
        if let Some(e) = &self.error {
            ui.colored_label(Color32::LIGHT_RED, e);
            return close;
        }
        if self.text.is_empty() {
            ui.weak("Пустой вывод");
            return close;
        }
        ui.horizontal(|ui| {
            let field = ui.add(
                egui::TextEdit::singleline(&mut self.query)
                    .char_limit(256)
                    .hint_text("Найти в выводе")
                    .desired_width((ui.available_width() - 80.).max(40.)),
            );
            if active && (self.focus || ui.input(|i| i.modifiers.command && i.key_pressed(Key::F)))
            {
                field.request_focus();
                self.focus = false;
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            let prev = match_button(ui, true, !self.query.is_empty());
            let next = match_button(ui, false, !self.query.is_empty());
            if field.changed() {
                self.hit = None;
                self.find(false);
            } else if enter || prev || next {
                self.find(prev || (enter && ui.input(|i| i.modifiers.shift)));
                field.request_focus();
            }
        });
        if !self.query.is_empty() && self.hit.is_none() {
            ui.weak("Совпадений нет");
        }
        if !self.errors.is_empty() {
            ui.horizontal_wrapped(|ui| {
                let current = self
                    .hit
                    .and_then(|i| self.errors.binary_search_by_key(&i, |r| r.start).ok());
                let n = self.errors.len();
                if let Some(i) = current {
                    ui.weak(format!("Возможная ошибка {} из {n}", i + 1));
                    if n > 1 {
                        if match_button(ui, true, true) {
                            self.jump_error((i + n - 1) % n);
                        }
                        if match_button(ui, false, true) {
                            self.jump_error((i + 1) % n);
                        }
                    }
                } else if ui.small_button(format!("К первой ошибке · {n}")).clicked()
                {
                    self.jump_error(0);
                }
            });
        }
        let mut end = floor(&self.text, self.start + PAGE);
        ui.horizontal_wrapped(|ui| {
            if self.start > 0 || end < self.text.len() {
                let before = ui
                    .add_enabled(self.start > 0, egui::Button::new("‹"))
                    .clicked();
                let after = ui
                    .add_enabled(end < self.text.len(), egui::Button::new("›"))
                    .clicked();
                if before || after {
                    self.start = if before {
                        let mut first = self.start.saturating_sub(PAGE);
                        while !self.text.is_char_boundary(first) {
                            first += 1;
                        }
                        first
                    } else {
                        end
                    };
                    end = floor(&self.text, self.start + PAGE);
                    self.hit = None;
                    self.query.clear();
                    self.reset = true;
                }
                ui.weak(format!(
                    "{}–{} / {} Б",
                    self.start + 1,
                    end,
                    self.text.len()
                ));
                if ui.small_button("Копировать страницу").clicked() {
                    ui.ctx().copy_text(self.text[self.start..end].to_owned());
                }
            }
            if ui.small_button("Копировать всё").clicked() {
                ui.ctx().copy_text(self.text.clone());
            }
        });
        if let Some(q) = &mut self.question {
            q.show(
                ui,
                &self.title,
                &self.text[self.start..end],
                self.start,
                active,
            );
        }
        ui.separator();
        let mut job = egui::text::LayoutJob::default();
        let normal = egui::TextFormat {
            font_id: egui::FontId::monospace(13.),
            color: ui.visuals().text_color(),
            ..Default::default()
        };
        let append = |job: &mut egui::text::LayoutJob, from: usize, to: usize| {
            let mut format = normal.clone();
            if !self.changes {
                job.append(&self.text[from..to], 0., format);
                return;
            }
            let mut pos = from;
            for line in self.text[from..to].split_inclusive('\n') {
                let start = self.text[..pos].rfind('\n').map_or(0, |i| i + 1);
                format.color = match self.text.as_bytes().get(start) {
                    Some(b'+') => accent,
                    Some(b'-') => Color32::LIGHT_RED,
                    Some(b'@') => Color32::LIGHT_BLUE,
                    _ => normal.color,
                };
                job.append(line, 0., format.clone());
                pos += line.len();
            }
        };
        if let Some(i) = self.hit {
            let stop = i + self.query.len();
            append(&mut job, self.start, i);
            job.append(
                &self.text[i..stop],
                0.,
                egui::TextFormat {
                    background: accent,
                    color: Color32::BLACK,
                    ..normal.clone()
                },
            );
            append(&mut job, stop, end);
        } else {
            append(&mut job, self.start, end);
        }
        let mut scroll = egui::ScrollArea::vertical().id_salt("tool-result");
        if std::mem::take(&mut self.reset) {
            scroll = scroll.vertical_scroll_offset(0.);
        }
        scroll.show(ui, |ui| {
            ui.add(Label::new(job).wrap().selectable(true));
        });
        close
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn ssh_view_requires_matching_receipt() {
        let (tx, rx) = std::sync::mpsc::channel();
        tx.send(acp::Event::Report(
            json!({"kind":"remote_review","details":{"call":"other","preview":"wrong"}}),
        ))
        .unwrap();
        let mut v = Viewer {
            worker: Some(acp::Worker {
                events: rx,
                answers: std::sync::mpsc::channel().0,
            }),
            receipt: Some("expected".into()),
            changes: true,
            ..Default::default()
        };
        v.poll();
        assert!(v.text.is_empty() && v.error.is_some() && !v.loading());
    }

    #[test]
    fn search_editor_keeps_chat_draft_and_escape_returns_to_chat() {
        let mut panel = Panel {
            question: "черновик".into(),
            project: Some(super::super::project::Project {
                viewer: Some(Viewer {
                    text: format!("{}нужная строка", "a".repeat(9000)),
                    focus: true,
                    ..Default::default()
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let ctx = egui::Context::default();
        let frame = |p: &mut Panel, events| {
            let rect = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(360., 540.));
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(rect),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    assert!(p.widgets(ctx, rect, "pane", true, false).is_none());
                },
            )
        };
        frame(&mut panel, vec![]);
        let rendered = frame(&mut panel, vec![egui::Event::Text("нужная".into())]);
        assert!(rendered.shapes.iter().any(
            |s| matches!(&s.shape,egui::Shape::Text(t) if t.galley.text().contains("нужная строка"))
        ));
        let v = panel.project.as_ref().unwrap().viewer.as_ref().unwrap();
        assert_eq!(v.hit, Some(9000));
        frame(
            &mut panel,
            vec![egui::Event::Key {
                key: Key::Escape,
                physical_key: None,
                pressed: true,
                repeat: false,
                modifiers: Default::default(),
            }],
        );
        assert!(panel.project.as_ref().unwrap().viewer.is_none());
        assert_eq!(panel.question, "черновик");
    }
    #[test]
    fn checks_order_and_byte_offsets() {
        let mut out = String::new();
        append(&mut out, &json!({"offset":0,"text":"я"})).unwrap();
        assert!(append(&mut out, &json!({"offset":1,"text":"duplicate"})).is_err());
        append(&mut out, &json!({"offset":2,"text":"!"})).unwrap();
        assert_eq!(out, "я!");
    }
    #[test]
    fn jump_to_duplicate_diagnostics_in_separate_pages() {
        let line = "ошибка: нет файла";
        let text = format!("{line}\n{}\n{line}", "я".repeat(PAGE));
        let mut viewer = Viewer::terminal("build".into(), text, Some(1), "log");
        assert_eq!(viewer.errors.len(), 2);
        viewer.jump_error(1);
        assert!(viewer.start > PAGE);
        assert_eq!(&viewer.text[viewer.hit.unwrap()..], line);
        viewer.jump_error(0);
        assert_eq!(viewer.start, 0);
        assert_eq!(viewer.query, line);
    }

    #[test]
    fn search_across_pages_wraps_in_both_directions() {
        let mut viewer = Viewer {
            text: format!("{}needle{}needle", "я".repeat(4095), "ю".repeat(8192)),
            query: "needle".into(),
            ..Default::default()
        };
        viewer.find(false);
        assert_eq!(viewer.hit, Some(8190));
        viewer.find(true);
        assert_eq!(viewer.hit, Some(viewer.text.len() - 6));
        assert!(viewer.text.is_char_boundary(viewer.start));
        viewer.find(false);
        assert_eq!(viewer.hit, Some(8190));
    }
}
