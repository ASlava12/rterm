//! Live ACP calls and measured historical results. Never render raw input
//! chunks, model thoughts or tool output as executable markup.
use egui::{Color32, Label, RichText, Ui};
use serde_json::Value;
use std::time::{Duration, Instant};

#[derive(Debug)]
pub(super) enum Change {
    Local,
    Ssh(String),
}

#[derive(Debug)]
pub(super) struct Call {
    id: String,
    pub widget: u64,
    pub source: Option<(u64, String)>,
    name: String,
    pub title: String,
    pub status: String,
    pub output: Option<String>,
    pub changes: Option<Change>,
    pub facts: Option<String>,
    pub board: Option<super::team::Board>,
    pub checklist: Option<super::checklist::List>,
    started: Option<Instant>,
    elapsed: Option<Duration>,
    historical: bool,
}

fn plain(s: &str, max: usize) -> String {
    s.chars()
        .take(max)
        .filter(|c| !c.is_control() || matches!(c, '\t' | '\n'))
        .collect()
}

pub(super) fn phase(info: &Value) -> Option<String> {
    let counts = || Some((info["at"].as_u64()?, info["of"].as_u64()?));
    Some(match info["phase"].as_str()? {
        "step" => {
            let (at, of) = counts()?;
            format!("Шаг {at}/{of} · запрос к модели")
        }
        "waiting" => format!("Жду ответ модели {} с", info["seconds"].as_u64()?),
        "provider" => "Ожидание провайдера".into(),
        "delegation" => {
            let (at, of) = counts()?;
            format!("Завершено подзадач {at}/{of}")
        }
        _ => return None,
    })
}

fn facts(v: &Value) -> Option<String> {
    Some(match v["type"].as_str()? {
        "command" if v["timedOut"] == true => "Истёк срок ожидания".into(),
        "command" if v["interrupted"] == true => "Выполнение прервано".into(),
        "command" if v["running"] == true => "В момент ответа процесс работал".into(),
        "command" => {
            let code = u32::try_from(v["exitCode"].as_i64()?).ok()?;
            format!("Код выхода {code}")
        }
        "search" => {
            let suffix = if v["complete"].as_bool()? {
                ""
            } else {
                " · частично"
            };
            format!(
                "Совпадений {} · файлов {}{suffix}",
                v["matches"].as_u64()?,
                v["files"].as_u64()?
            )
        }
        "mcp" => {
            let mut labels = Vec::new();
            for (key, label) in [
                ("texts", "текст"),
                ("resources", "ресурсы"),
                ("images", "изображения"),
                ("unsupported", "не поддержано"),
            ] {
                if let Some(n) = v[key].as_u64().filter(|n| *n > 0) {
                    labels.push(format!("{label} {n}"));
                }
            }
            if labels.is_empty() {
                return None;
            }
            labels.join(" · ")
        }
        _ => return None,
    })
}

impl Call {
    pub fn parse(u: &Value) -> Option<Self> {
        let id = u["toolCallId"].as_str()?;
        let status = u["status"].as_str()?;
        if id.is_empty()
            || id.len() > 512
            || !matches!(status, "pending" | "in_progress" | "completed" | "failed")
        {
            return None;
        }
        let meta = &u["_meta"]["rook"];
        let source = meta["resultSeq"].as_u64().zip(
            meta["resultObject"]
                .as_str()
                .filter(|s| s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .map(str::to_owned),
        );
        let board = if status == "completed" && source.is_some() {
            super::team::Board::parse(&meta["teamBoard"])
        } else {
            None
        };
        let checklist = if status == "completed" && source.is_some() {
            super::checklist::List::parse(&meta["checklist"])
        } else {
            None
        };
        let historical = meta["historical"] == true;
        Some(Self {
            id: id.into(),
            widget: super::chats::next_id(),
            source,
            name: plain(u["name"].as_str().unwrap_or_default(), 256),
            title: plain(u["title"].as_str().unwrap_or_default(), 1024),
            status: status.into(),
            output: meta["resultPreview"]
                .as_str()
                .filter(|_| matches!(status, "completed" | "failed"))
                .map(|s| plain(s, 4096)),
            started: (!historical && status == "in_progress").then(Instant::now),
            changes: if !matches!(status, "completed" | "failed") {
                None
            } else if meta["savedChanges"] == true {
                Some(Change::Local)
            } else {
                meta["nativeChange"]
                    .as_str()
                    .filter(|s| s.len() == 26 && s.bytes().all(|b| b.is_ascii_alphanumeric()))
                    .map(|s| Change::Ssh(s.to_owned()))
            },
            facts: facts(&meta["facts"]),
            checklist,
            board,
            elapsed: meta["durationMs"].as_u64().map(Duration::from_millis),
            historical,
        })
    }

    pub fn merge(self, calls: &mut Vec<Self>, limit: usize) {
        // Preserve statuses for plan verification even in long replays,
        // but only keep output for the most recent 256 calls.
        const KEEP: usize = 256;
        if let Some(index) = calls.iter().rposition(|c| c.id == self.id) {
            let recent = index >= calls.len().saturating_sub(KEEP);
            let old = &mut calls[index];
            if matches!(old.status.as_str(), "completed" | "failed") {
                return;
            }
            if !self.title.is_empty() {
                old.title = self.title;
            }
            if !self.name.is_empty() {
                old.name = self.name;
            }
            old.status = self.status;
            old.source = self.source;
            old.facts = self.facts;
            old.board = self.board;
            old.checklist = self.checklist;
            old.changes = self.changes;
            if recent {
                old.output = self.output;
            }
            if matches!(old.status.as_str(), "completed" | "failed") {
                old.elapsed = self
                    .elapsed
                    .or_else(|| old.started.take().map(|t| t.elapsed()));
            } else if !old.historical && old.started.is_none() {
                old.started = self.started;
            }
        } else if calls.len() < limit {
            if let Some(i) = calls.len().checked_sub(KEEP) {
                calls[i].output = None;
            }
            calls.push(self);
        }
    }

    pub fn view(
        &self,
        ui: &mut Ui,
        active: bool,
        linked: bool,
        accent: Color32,
        muted: Color32,
        action: &mut Option<super::gui::Action>,
    ) {
        let failed = self.status == "failed";
        let (mark, color) = match self.status.as_str() {
            "completed" => ("✓", accent),
            "failed" => ("×", Color32::LIGHT_RED),
            _ if active && !self.historical => ("…", muted),
            _ => ("?", muted),
        };
        let duration = self
            .elapsed
            .or_else(|| self.started.filter(|_| active).map(|t| t.elapsed()));
        let time = duration
            .map(|d| format!(" · {:.1} с", d.as_secs_f32()))
            .unwrap_or_default();
        let title = if self.title.is_empty() {
            &self.name
        } else {
            &self.title
        };
        let short = title.lines().next().unwrap_or_default();
        let n = (ui.available_width() / 8.).clamp(10., 90.) as usize;
        let mut summary = short.chars().take(n.saturating_sub(9)).collect::<String>();
        if summary.len() < title.len() {
            summary.push('…');
        }
        let badge = match &self.facts {
            _ if self.changes.is_some() => " · Diff".into(),
            Some(label) if label.chars().count() <= 22 => format!(" · {label}"),
            _ => String::new(),
        };
        ui.push_id(self.widget, |ui| {
            egui::CollapsingHeader::new(
                RichText::new(format!("{mark} {summary}{badge}{time}"))
                    .small()
                    .color(color),
            )
            .id_salt(("call", failed))
            .default_open(failed && !self.historical)
            .show(ui, |ui| {
                if self.historical {
                    ui.weak("История");
                }
                if !self.name.is_empty() && self.name != *title {
                    ui.weak(&self.name);
                }
                ui.add(
                    Label::new(RichText::new(title).monospace())
                        .selectable(true)
                        .wrap(),
                );
                if let Some(facts) = &self.facts {
                    ui.strong(facts);
                }
                if self.changes.is_some()
                    && self.source.is_some()
                    && ui
                        .add_enabled(
                            linked,
                            egui::Button::new(if matches!(self.changes, Some(Change::Ssh(_))) {
                                "Загрузить правку по SSH"
                            } else {
                                "Показать правку"
                            })
                            .small(),
                        )
                        .on_disabled_hover_text("Откройте исходную сессию через /resume")
                        .on_hover_text("Сохранённый фрагмент на момент вызова")
                        .clicked()
                {
                    *action = Some(super::gui::Action::ToolOutput(self.widget, true));
                }
                if self.source.is_some()
                    && ui
                        .add_enabled(linked, egui::Button::new("Открыть полный вывод").small())
                        .on_disabled_hover_text("Откройте исходную сессию через /resume")
                        .clicked()
                {
                    *action = Some(super::gui::Action::ToolOutput(self.widget, false));
                }
                if let Some(text) = &self.output {
                    if text.is_empty() {
                        ui.weak("Пустой вывод");
                        return;
                    }
                    let summary = if self.name == "ask" {
                        super::questions::summary(text)
                    } else {
                        None
                    };
                    let text = summary.as_ref().unwrap_or(text);
                    if ui.small_button("Копировать фрагмент").clicked() {
                        ui.ctx().copy_text(text.clone());
                    }
                    egui::ScrollArea::vertical()
                        .max_height(180.)
                        .show(ui, |ui| {
                            ui.add(
                                Label::new(RichText::new(text).monospace().small())
                                    .selectable(true)
                                    .wrap(),
                            );
                        });
                } else {
                    ui.weak(match self.status.as_str() {
                        "completed" => "Завершено · вывод недоступен",
                        "failed" => "Ошибка · вывод недоступен",
                        _ if self.historical || !active => "Результат неизвестен",
                        _ => "Выполняется…",
                    });
                }
            });
        });
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn result_facts_do_not_infer_exit_from_output_or_background_start() {
        let mut rows = vec![];
        for update in [
            json!({"toolCallId":"a","status":"pending","_meta":{"rook":{"historical":true}}}),
            json!({"toolCallId":"a","status":"failed","_meta":{"rook":{"durationMs":1234,"resultPreview":"exit 0","facts":{"type":"command","exitCode":23}}}}),
        ] {
            Call::parse(&update).unwrap().merge(&mut rows, 2);
        }
        assert_eq!(rows[0].facts.as_deref(), Some("Код выхода 23"));
        assert_eq!(rows[0].elapsed, Some(Duration::from_millis(1234)));
        assert!(facts(&json!({"type":"command","exitCode":-1})).is_none());
        for key in ["running", "timedOut", "interrupted"] {
            let label = facts(&json!({"type":"command","exitCode":0,(key):true})).unwrap();
            assert!(!label.contains("Код выхода"));
        }
        assert!(
            facts(&json!({"type":"search","matches":1,"files":4,"complete":false}))
                .unwrap()
                .contains("частично")
        );
        assert_eq!(
            facts(&json!({"type":"mcp","texts":2,"images":1,"server":"s"})).unwrap(),
            "текст 2 · изображения 1"
        );
    }

    #[test]
    fn old_failures_stay_visible_after_output_eviction() {
        let mut rows = vec![];
        for id in 0..257 {
            Call::parse(&json!({"toolCallId":id.to_string(),"status":"failed","_meta":{"rook":{"resultPreview":"diagnostic"}}})).unwrap().merge(&mut rows,usize::MAX);
        }
        assert_eq!(rows.len(), 257);
        assert!(rows[0].output.is_none() && rows[0].status == "failed");
        assert_eq!(rows[1].output.as_deref(), Some("diagnostic"));
    }
    #[test]
    fn progress_accepts_only_known_structured_counters() {
        assert_eq!(
            phase(&json!({"phase":"step","at":3,"of":9,"text":"hidden"})).as_deref(),
            Some("Шаг 3/9 · запрос к модели")
        );
        assert!(phase(&json!({"phase":"thought","text":"hidden"})).is_none());
    }
    #[test]
    fn interleaved_calls_keep_title_and_frozen_time() {
        let mut rows = vec![];
        for id in ["a", "b"] {
            Call::parse(&json!({"toolCallId":id,"title":id,"status":"in_progress"}))
                .unwrap()
                .merge(&mut rows, 2);
        }
        for state in ["failed", "in_progress"] {
            Call::parse(&json!({"toolCallId":"b","status":state,"_meta":{"rook":{"resultPreview":"ошибка"}}})).unwrap().merge(&mut rows,2);
        }
        assert_eq!(rows[1].title, "b");
        assert_eq!(rows[1].status, "failed");
        assert_eq!(rows[1].output.as_deref(), Some("ошибка"));
        assert!(rows[1].elapsed.is_some() && rows[0].started.is_some() && rows[0].output.is_none());
    }
    #[test]
    fn replay_ignores_argument_chunks_and_does_not_invent_time() {
        let mut rows = vec![];
        Call::parse(
            &json!({"toolCallId":"t","status":"pending","_meta":{"rook":{"historical":true}}}),
        )
        .unwrap()
        .merge(&mut rows, 3);
        assert!(Call::parse(&json!({"toolCallId":"t","content":[{"text":"private"}]})).is_none());
        Call::parse(&json!({"toolCallId":"t","status":"completed","_meta":{"rook":{"resultPreview":"я".repeat(9000)}}})).unwrap().merge(&mut rows,3);
        assert!(rows[0].historical && rows[0].elapsed.is_none());
        assert_eq!(rows[0].output.as_ref().unwrap().chars().count(), 4096);
    }
}
