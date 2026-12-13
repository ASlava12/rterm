//! Keep work and approvals in view while the conversation scrolls.
use super::*;
use egui::{pos2, vec2, Align2, Color32, FontId, Id, Rect, Sense, Ui};

pub(super) const HEIGHT: f32 = 29.;
pub(super) struct Strip {
    decision: bool,
    label: String,
    destination: String,
    detail: String,
    started: Option<Instant>,
    running: bool,
}

impl Panel {
    pub(super) fn status_strip(&self, target: &str, reading: bool) -> Option<Strip> {
        let project = self.project.as_ref();
        let decision = self.pending_decision();
        let running = self.busy() && !decision;
        if !decision && !running && !reading {
            return None;
        }
        let label = if self.tmux_wait.is_some() {
            "Вернитесь в панель tmux"
        } else if self.needs_permission() || self.offer_screen {
            "Доступ к экрану"
        } else if self.planned.is_some() {
            "Проверьте план"
        } else if self.proposal.is_some() && !self.auto_pending {
            if self.interaction.is_some() {
                "Подтвердите ввод"
            } else {
                "Проверьте команду"
            }
        } else if project.is_some_and(|p| !p.forms.is_empty()) {
            "Нужен ответ"
        } else if project.is_some_and(|p| !p.permissions.is_empty()) {
            "Нужно разрешение"
        } else if decision {
            "Нужно решение"
        } else if !running {
            "К последнему ответу"
        } else if let Some(p) = project {
            p.tasks
                .iter()
                .rev()
                .find(|t| t.status == "in_progress")
                .map(|t| t.title.as_str())
                .filter(|s| !s.is_empty())
                .or_else(|| (!p.notice.is_empty()).then_some(p.notice.as_str()))
                .unwrap_or("В работе")
        } else if self.bridge.is_some() && self.watching() {
            "Проверяю панель в фоне"
        } else if self.watch.is_some() {
            "Жду завершения команды"
        } else if self.auto_pending {
            "Отправляю ввод"
        } else {
            self.activity
                .entries
                .last()
                .map(|(_, s)| s.split_once(" · ").map_or(*s, |(_, label)| label))
                .unwrap_or("Жду ответа")
        };
        let started = project
            .and_then(|p| p.started)
            .or_else(|| self.controls.as_ref()?.run.started)
            .or_else(|| self.watch.as_ref().map(|w| w.started))
            .or(self.activity.started);
        let (destination, detail) = if let Some(p) = project {
            (
                p.remote
                    .as_ref()
                    .map(|r| format!("SSH · {}", r.name))
                    .unwrap_or_else(|| {
                        std::path::Path::new(&p.cwd)
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("Проект")
                            .to_owned()
                    }),
                p.label(),
            )
        } else {
            let pane = target
                .split('·')
                .next()
                .unwrap_or(target)
                .split_whitespace()
                .filter(|s| *s != "Панель")
                .collect::<String>();
            let title = self
                .application
                .as_deref()
                .or_else(|| {
                    target
                        .split_once('·')
                        .map(|(_, name)| name.trim())
                        .filter(|s| !s.is_empty())
                })
                .map_or_else(|| pane.clone(), |a| format!("{pane} · {a}"));
            (title, target.to_owned())
        };
        let destination = if let Some(id) = self.tmux_id.filter(|_| project.is_none()) {
            if self.viewed_from.is_some() {
                format!("tmux %{id}")
            } else {
                format!("%{id} · {destination}")
            }
        } else {
            destination
        };
        Some(Strip {
            decision,
            label: clip(label, 120),
            destination: clip(&destination, 40),
            detail,
            started,
            running,
        })
    }
}

pub(super) fn warning(ui: &Ui) -> Color32 {
    if ui.visuals().dark_mode {
        Color32::from_rgb(255, 191, 110)
    } else {
        Color32::from_rgb(151, 79, 8)
    }
}

// Reserve the timer and arrow first. Long model, path or tool names should
// never push the click target beyond the pane.
fn text(ui: &Ui, rect: Rect, value: &str, color: Color32) {
    let mut job =
        egui::text::LayoutJob::simple_singleline(value.into(), FontId::proportional(12.), color);
    job.wrap.max_width = rect.width().max(1.);
    job.wrap.max_rows = 1;
    job.wrap.break_anywhere = true;
    let galley = ui.fonts(|f| f.layout_job(job));
    ui.painter().with_clip_rect(rect).galley(
        pos2(rect.left(), rect.center().y - galley.size().y * 0.5),
        galley,
        color,
    );
}

impl Strip {
    pub fn draw(
        &self,
        ui: &Ui,
        rect: Rect,
        id: Id,
        accent: Color32,
        fg: Color32,
        reading: bool,
    ) -> bool {
        let response = ui
            .interact(rect, id, Sense::click())
            .on_hover_cursor(egui::CursorIcon::PointingHand)
            .on_hover_text(format!(
                "{}\n{}\nПерейти к концу чата",
                self.detail, self.label
            ));
        let color = if self.decision { warning(ui) } else { accent };
        let paint = ui.painter();
        paint.rect_filled(
            rect,
            6.,
            color.gamma_multiply(if response.hovered() { 0.16 } else { 0.075 }),
        );
        let y = rect.center().y;
        let marker = pos2(rect.left() + 12., y);
        if self.running {
            egui::Spinner::new()
                .color(color)
                .paint_at(ui, Rect::from_center_size(marker, vec2(12., 12.)));
        } else if self.decision {
            paint.circle_filled(marker, 7., color);
            paint.text(
                marker,
                Align2::CENTER_CENTER,
                "!",
                FontId::proportional(12.),
                super::gui::color(palette::default_bg()),
            );
        } else {
            paint.circle_filled(marker, 3., color);
        }
        let mut right = rect.right() - 8.;
        if reading {
            let v = pos2(right - 5., y);
            for end in [vec2(0., -5.), vec2(-4., 0.), vec2(4., 0.)] {
                paint.line_segment(
                    [v + vec2(0., 4.), v + end],
                    egui::Stroke::new(1.45_f32, color),
                );
            }
            right -= 20.;
        }
        if let Some(start) = self.started.filter(|_| self.running) {
            let elapsed = start.elapsed().as_secs();
            let timer = paint.text(
                pos2(right, y),
                Align2::RIGHT_CENTER,
                format!("{:02}:{:02}", elapsed / 60, elapsed % 60),
                FontId::monospace(11.5),
                color,
            );
            right = timer.left() - 9.;
        }
        let left = rect.left() + 24.;
        if right - left > 157. && !self.destination.is_empty() {
            let size = paint
                .layout_no_wrap(self.destination.clone(), FontId::proportional(12.), color)
                .size()
                .x
                .min((right - left) * 0.36);
            text(
                ui,
                Rect::from_min_max(
                    pos2(right - size - 1., rect.top()),
                    pos2(right, rect.bottom()),
                ),
                &self.destination,
                color,
            );
            right -= size + 11.;
        }
        text(
            ui,
            Rect::from_min_max(pos2(left, rect.top()), pos2(right.max(left), rect.bottom())),
            &self.label,
            if self.decision { color } else { fg },
        );
        response.clicked()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn screen_offer_requires_attention_but_automatic_dispatch_does_not() {
        let mut p = Panel::default();
        assert!(p.status_strip("1", false).is_none());
        p.offer_screen = true;
        assert!(p.pending_decision());
        let access = p.status_strip("1", false).unwrap();
        assert!(access.decision && !access.running);
        p.offer_screen = false;
        p.proposal = Some("pwd".into());
        p.auto_pending = true;
        assert!(!p.pending_decision());
        let sending = p
            .status_strip("1  /  Панель 2   ·   root@web", false)
            .unwrap();
        assert!(sending.running && !sending.decision);
        assert_eq!(sending.destination, "1/2 · root@web");
    }
}
