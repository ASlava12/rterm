//! A plan is inert text. Approval starts a new task in the pinned pane and
//! goes through the usual policy and permission checks for every action.
use super::*;

pub(super) struct Draft {
    pub goal: String,
    pub items: Vec<String>,
    pub done: Vec<String>,
    pub target: Option<project_plan::Target>,
    pub editing: bool,
}

impl Panel {
    pub(super) fn prepare_plan(&mut self, p: &crate::Pane, wake: Option<crate::Waker>) {
        self.begin_turn();
        let goal = self
            .sent
            .trim()
            .strip_prefix("/plan")
            .unwrap_or("")
            .trim()
            .to_owned();
        if goal.is_empty() {
            self.answer="Опишите задачу после `/plan`. До одобрения плана агент сможет только читать разрешённый контекст.".into();
            return;
        }
        self.application = interactive::detect(p);
        self.start_terminal_task(p, wake, Policy::ReadOnly, goal, true, Vec::new());
    }

    pub(super) fn review_plan(&mut self, goal: String, items: Vec<String>) {
        let text = items
            .iter()
            .enumerate()
            .map(|(i, item)| format!("{}. {}", i + 1, item))
            .collect::<Vec<_>>()
            .join("\n");
        self.end_controls(&text);
        self.planned = Some(Draft {
            goal,
            items,
            done: vec![],
            target: None,
            editing: false,
        });
    }

    pub(super) fn edit_plan(&mut self) {
        if !self.question.is_empty() {
            return;
        }
        if let Some(plan) = self.planned.take() {
            self.question = format!(
                "/plan {}\n\nИзмени план с учётом моих правок.\n{}",
                plan.goal,
                plan.items.join("\n")
            );
            self.focus_editor = true;
        }
    }
}

impl App {
    pub(crate) fn approve_rook_plan(&mut self) {
        if let Some(panel) = self.rook.as_mut().filter(|panel| panel.project.is_some()) {
            if self.window_focused && panel.visible {
                panel.approve_project_plan(self.waker.clone());
            }
            return;
        }
        let Some(pane) = self
            .tabs
            .get(self.active_tab)
            .and_then(|t| t.focused_pane())
        else {
            return;
        };
        let Some(panel) = self.rook.as_mut() else {
            return;
        };
        if panel.busy()
            || panel.policy == Policy::ReadOnly
            || panel
                .planned
                .as_ref()
                .is_some_and(|plan| plan.target.is_some())
            || panel.uid != pane.uid
            || !self.window_focused
            || !panel.visible
            || self.broadcast_input
        {
            return;
        }
        let Some(plan) = panel.planned.take() else {
            return;
        };
        if !interactive::same_target(pane, panel.tmux_id)
            || pane.rook_generation() != panel.input_generation
            || pane.io.foreground_pgid() != panel.foreground
            || interactive::detect(pane) != panel.application
            || !pane.alive.load(Ordering::Relaxed)
        {
            panel.answer =
                "Терминал изменился после составления плана. Запросите новый план.".into();
            return;
        }
        panel.finish_turn("План одобрен");
        panel.sent = format!("Выполнить план · {}", plan.goal);
        panel.start_terminal_task(
            pane,
            self.waker.clone(),
            panel.policy,
            plan.goal,
            false,
            plan.items,
        );
    }
}
