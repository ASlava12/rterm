//! A read-only session snapshot, independently refreshable while a turn is active.
use super::{
    acp::{self, Event, Request},
    Panel,
};
use egui::Ui;
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::mpsc::TryRecvError;

#[derive(Deserialize)]
struct Report {
    before: u64,
    branch: bool,
    input: u64,
    output: u64,
    known_response_usd: Option<f64>,
    coverage: Option<Coverage>,
    breakdown: Vec<Row>,
}
#[derive(Deserialize)]
struct Row {
    purpose: String,
    calls: u64,
    reported: u64,
    input: u64,
    output: u64,
    cache_read: u64,
    cache_write: u64,
    priced: u64,
    known_usd: Option<f64>,
}
#[derive(Deserialize)]
struct Coverage {
    priced_receipts: u64,
    unpriced_receipts: u64,
    usage_events_without_receipt: u64,
    known_subtotal_usd: Option<f64>,
    attempts_started: u64,
    attempts_failed: u64,
    attempts_incomplete: u64,
    attempts_interrupted: u64,
    attempts_pending: u64,
    priced_attempts: u64,
    attempt_known_subtotal_usd: Option<f64>,
    delegated: Delegated,
}
#[derive(Deserialize)]
struct Delegated {
    started: u64,
    pending: u64,
    captured_sessions: u64,
    missing_snapshots: u64,
    unfinished_descendants: u64,
    priced_receipts: u64,
    unpriced_receipts: u64,
    usage_events_without_receipt: u64,
    known_receipt_subtotal_usd: Option<f64>,
}

fn amount(value: Option<f64>) -> String {
    match value {
        Some(0.) => "$0".into(),
        Some(n) if n > 0. && n < 0.000001 => "< $0.000001".into(),
        Some(n) if n.is_finite() && n > 0. => format!("${n:.6}"),
        _ => "нет оценки".into(),
    }
}
fn purpose(key: &str) -> &str {
    match key {
        "main" => "Диалог",
        "checking" => "Проверка",
        "completion_check" => "Проверка завершения",
        "output_repair" => "Исправление вывода",
        "compaction" => "Сжатие",
        "aside" => "Отдельные вопросы",
        "final_answer" => "Итоговый ответ",
        "branch_summary" => "Сводка ветки",
        "learning" => "Память",
        _ => "Другое",
    }
}

impl Report {
    fn decode(mut value: Value, session: &str) -> Result<Self, String> {
        if value["kind"] != "cost" || value["sessionId"] != session {
            return Err("Не удалось подтвердить сессию отчёта".into());
        }
        serde_json::from_value(value["costs"].take()).map_err(|_| "Неполный отчёт Rook".into())
    }

    fn details(&self) -> String {
        let mut lines = vec![format!(
            "Токены сессии · вход {} · выход {}",
            self.input, self.output
        )];
        if self.branch {
            lines.push(
                "Включена история исходной ветки. Её стоимость уже учитывалась ранее.".into(),
            );
        }
        let Some(c) = &self.coverage else {
            lines.push("Нет сохранённых данных для оценки стоимости.".into());
            return lines.join("\n");
        };
        lines.push(format!(
            "Сессия · {}\nПо тарифу {} · без оценки {} · без детализации {}",
            amount(c.known_subtotal_usd),
            c.priced_receipts,
            c.unpriced_receipts,
            c.usage_events_without_receipt
        ));
        for row in &self.breakdown {
            lines.push(format!(
                "{} · {}\nРасход известен для {} из {} · по тарифу {}",
                purpose(&row.purpose),
                amount(row.known_usd),
                row.reported,
                row.calls,
                row.priced
            ));
            if row.reported > 0 {
                lines.push(format!("Вход {} · выход {}", row.input, row.output));
                if row.cache_read > 0 || row.cache_write > 0 {
                    lines.push(format!(
                        "Кэш · чтение {} · запись {}",
                        row.cache_read, row.cache_write
                    ));
                }
            }
        }
        let d = &c.delegated;
        if d.started > 0 {
            lines.push(format!("Подзадачи · {}\nЗапущено {} · без итога {} · учтено сессий {}\nПо тарифу {} · без оценки {} · без детализации {}",amount(d.known_receipt_subtotal_usd),d.started,d.pending,d.captured_sessions,d.priced_receipts,d.unpriced_receipts,d.usage_events_without_receipt));
            if d.missing_snapshots > 0 || d.unfinished_descendants > 0 {
                lines.push(format!(
                    "Нет отчётов {} · незаконченных вложенных задач {}",
                    d.missing_snapshots, d.unfinished_descendants
                ));
            }
        }
        if c.attempts_started > 0 {
            lines.push(format!("Попытки запросов сессии · {}\nПо тарифу {} из {} · ошибки {} · неполные {} · прерваны {} · без завершения {}\nПопытки пересекаются с ответами. Их стоимость показана отдельно.",amount(c.attempt_known_subtotal_usd),c.priced_attempts,c.attempts_started,c.attempts_failed,c.attempts_incomplete,c.attempts_interrupted,c.attempts_pending));
        }
        lines.push(
            "Оценка по сохранённым тарифам и доступным данным. Фактический счёт может отличаться."
                .into(),
        );
        lines.join("\n\n")
    }
}

pub(super) struct Card {
    session: String,
    worker: Option<acp::Worker>,
    result: Option<Result<Report, String>>,
}
impl Card {
    pub fn poll(&mut self) {
        let Some(worker) = &self.worker else { return };
        let result = match worker.events.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Event::Report(value)) => Report::decode(value, &self.session),
            Ok(Event::Done(Err(error))) => Err(error),
            _ => Err("Не удалось получить расход сессии".into()),
        };
        self.worker = None;
        self.result = Some(result);
    }
    pub fn view(&self, ui: &mut Ui, quick: &mut Option<String>) -> bool {
        let mut close = false;
        ui.group(|ui| {
            ui.horizontal_wrapped(|ui| {
                ui.strong("Расход сессии");
                if self.worker.is_some() {
                    ui.spinner();
                } else if ui.small_button("Обновить").clicked() {
                    *quick = Some("/cost".into());
                }
                close = ui
                    .small_button("×")
                    .on_hover_text("Закрыть · Esc")
                    .clicked();
            });
            match &self.result {
                Some(Ok(report)) => {
                    ui.strong(format!(
                        "Известная стоимость ответов и подзадач · {}",
                        amount(report.known_response_usd)
                    ));
                    ui.weak(format!("Граница журнала · до #{}", report.before));
                    egui::ScrollArea::vertical()
                        .id_salt(("cost", &self.session))
                        .max_height(225.)
                        .show(ui, |ui| {
                            ui.add(egui::Label::new(report.details()).wrap().selectable(true));
                        });
                }
                Some(Err(message)) => {
                    ui.colored_label(ui.visuals().warn_fg_color, message);
                }
                None => {
                    ui.weak("Собираю данные из журнала Rook…");
                }
            }
        });
        close
    }
}
impl Panel {
    pub(super) fn project_cost(&mut self, wake: Option<crate::Waker>) {
        let Some(p) = self.project.as_mut() else {
            return;
        };
        if self.question.trim() == "/cost" {
            self.question.clear();
        }
        self.suggestions = Default::default();
        let Some(session) = p.session.clone().filter(|_| !p.loading) else {
            self.chat_notice =
                Some("Сначала начните диалог или откройте сессию через /resume.".into());
            return;
        };
        if p.cost.as_ref().is_some_and(|c| c.worker.is_some()) {
            return;
        }
        let worker = acp::start(
            p.cwd.clone(),
            p.remote.clone(),
            Some(session.clone()),
            Request::Report(json!({"action":"cost","sessionId":session})),
            wake,
        );
        p.cost = Some(Card {
            session,
            worker: Some(worker),
            result: None,
        });
    }
}

#[cfg(test)]
pub(super) fn snapshot(panel: &mut Panel) -> String {
    let start = std::time::Instant::now();
    panel.project_cost(None);
    loop {
        panel.poll_project(None);
        let card = panel.project.as_ref().unwrap().cost.as_ref().unwrap();
        if let Some(result) = &card.result {
            let report = result.as_ref().unwrap();
            return format!(
                "{}\n{}",
                amount(report.known_response_usd),
                report.details()
            );
        }
        assert!(start.elapsed().as_secs() < 15);
        std::thread::sleep(std::time::Duration::from_millis(10));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn unknown_and_free_are_distinct_and_reports_cannot_cross_sessions() {
        assert_eq!(amount(None), "нет оценки");
        assert_eq!(amount(Some(0.0)), "$0");
        assert_eq!(amount(Some(0.0000001)), "< $0.000001");
        let body = json!({"kind":"cost","sessionId":"a","costs":{"before":42,"branch":true,"input":211,"output":8,"breakdown":[]}});
        assert!(Report::decode(body.clone(), "b").is_err());
        let report = Report::decode(body, "a").unwrap();
        assert!(report.details().contains("история исходной ветки"));
        assert!(!report.details().contains("$0"));
    }
}
