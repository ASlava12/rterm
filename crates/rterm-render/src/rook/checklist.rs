//! A model's progress report is display-only, separate from a user-approved plan.
use super::tool_activity::Call;
use egui::{Color32, Label, RichText, Ui};
use serde::Deserialize;

pub fn goal(input: &str) -> Option<&str> {
    let rest = input.trim_start().strip_prefix("/todo")?;
    rest.starts_with(char::is_whitespace)
        .then(|| rest.trim())
        .filter(|s| !s.is_empty())
}

#[derive(Debug, Deserialize)]
struct Item {
    done: bool,
    step: String,
}

#[derive(Debug)]
pub(super) struct List(Vec<Item>);

impl List {
    pub fn parse(raw: &serde_json::Value) -> Option<Self> {
        let rows = raw.as_array()?;
        if !(1..=32).contains(&rows.len()) {
            return None;
        }
        let mut budget = 4096usize;
        for row in rows {
            let text = row["step"].as_str()?;
            if text.trim().is_empty() || text.chars().any(|c| c.is_control() && c != '\t') {
                return None;
            }
            budget = budget.checked_sub(text.len())?;
        }
        Vec::<Item>::deserialize(raw).ok().map(Self)
    }
    pub fn latest(calls: &[Call]) -> Option<&Self> {
        calls.iter().rev().find_map(|c| c.checklist.as_ref())
    }
    fn done(&self) -> usize {
        self.0.iter().filter(|s| s.done).count()
    }
    pub fn remaining(&self) -> usize {
        self.0.len() - self.done()
    }
    pub fn summary(&self) -> String {
        let count = format!("{}/{}", self.done(), self.0.len());
        self.0.iter().find(|s| !s.done).map_or_else(
            || format!("{count} · все пункты отмечены"),
            |s| format!("{count} · {}", s.step),
        )
    }
    pub fn view(&self, ui: &mut Ui, key: u64, live: bool, accent: Color32) {
        let number = self.done();
        let total = self.0.len();
        let color = if !live && number < total {
            Color32::from_rgb(241, 173, 100)
        } else {
            accent
        };
        let title = if !live && number < total {
            "Остались шаги"
        } else {
            "Шаги Rook"
        };
        egui::CollapsingHeader::new(
            RichText::new(format!("{title} · {number}/{total}")).color(color),
        )
        .id_salt(("checklist", key))
        .default_open(live)
        .show(ui, |ui| {
            ui.add(
                egui::ProgressBar::new(number as f32 / total as f32)
                    .desired_height(3.)
                    .fill(color),
            );
            for (n, item) in self.0.iter().enumerate() {
                ui.horizontal_top(|ui| {
                    if item.done {
                        ui.colored_label(accent, "✓");
                    } else {
                        ui.weak(format!("{}.", n + 1));
                    }
                    let text = RichText::new(&item.step);
                    ui.add(
                        Label::new(if item.done { text.weak() } else { text })
                            .selectable(true)
                            .wrap(),
                    );
                });
            }
            ui.weak("Отметки агента · результаты в действиях");
        });
    }
}

#[cfg(test)]
mod tests {
    use super::super::{
        project::{Project, Remote},
        Panel, Policy,
    };
    use super::*;
    use serde_json::json;
    use std::{
        sync::mpsc,
        time::{Duration, Instant},
    };

    #[test]
    fn checklist_requires_a_completed_saved_result() {
        let item = json!({"step":"Тесты","done":false});
        assert!(List::parse(&json!([{"step":"a\nb","done":true}])).is_none());
        assert!(List::parse(&json!(vec![item.clone(); 33])).is_none());
        let mut update = json!({"toolCallId":"a","status":"failed","_meta":{"rook":{"checklist":[item],"resultSeq":22,"resultObject":"a".repeat(64)}}});
        let mut calls = vec![];
        assert!(Call::parse(&update).unwrap().checklist.is_none());
        update["status"] = json!("in_progress");
        Call::parse(&update).unwrap().merge(&mut calls, 8);
        assert!(List::latest(&calls).is_none());
        update["status"] = json!("completed");
        Call::parse(&update).unwrap().merge(&mut calls, 8);
        assert_eq!(List::latest(&calls).unwrap().summary(), "0/1 · Тесты");
        update["_meta"]["rook"]["resultObject"] = json!("bad");
        assert!(Call::parse(&update).unwrap().checklist.is_none());
    }

    #[test]
    #[ignore = "tests/rook_checklist.py"]
    fn checklist_round_trip() {
        let root = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let (_tx, cancel) = mpsc::channel();
        let profiles: Vec<Remote> = serde_json::from_str(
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
            p.set_policy(if remote { Policy::Free } else { Policy::Assist });
            let mut session = String::new();
            let mut observed = false;
            for turn in 0..3 {
                p.question = match turn {
                    0 => "/todo fixture multi".into(),
                    1 => "plain next".into(),
                    _ => format!("/resume {session}"),
                };
                assert!(p.local(None));
                p.question = "DRAFT_ONLY".into();
                let start = Instant::now();
                while p.project_busy() {
                    assert!(start.elapsed() < Duration::from_secs(30), "{}", p.answer);
                    p.poll_project(None);
                    let state = p.project.as_ref().unwrap();
                    if turn == 0 && !observed {
                        if let Some(list) = List::latest(&state.tasks) {
                            assert_eq!(list.summary(), "1/2 · Тесты");
                            std::fs::write(format!("{root}/release-{}", u8::from(remote)), [])
                                .unwrap();
                            observed = true;
                        }
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                let state = p.project.as_ref().unwrap();
                if turn == 0 {
                    assert!(
                        observed && p.answer.contains("confirmed"),
                        "{} {}",
                        p.answer,
                        state.notice
                    );
                    assert_eq!(p.question, "DRAFT_ONLY");
                    session = state.session.clone().unwrap();
                    assert_eq!(
                        state.notice.contains("осталось шагов"),
                        remote,
                        "{}",
                        state.notice
                    );
                } else if turn == 1 {
                    assert!(p.answer.contains("confirmed"), "{}", p.answer);
                    assert!(List::latest(&state.tasks).is_none());
                }
                let current = if turn == 0 {
                    List::latest(&state.tasks)
                } else {
                    p.history
                        .iter()
                        .rev()
                        .filter_map(|t| t.journal.as_ref())
                        .find_map(|j| List::latest(&j.calls))
                };
                assert_eq!(
                    current
                        .unwrap_or_else(|| panic!("turn {turn} {}", p.answer))
                        .remaining(),
                    usize::from(remote)
                );
            }
        }
    }
}
