use super::*;
use std::sync::atomic::AtomicU64;

pub(super) const TMUX_UNAVAILABLE: &str =
    "Панель tmux недоступна. Вернитесь в исходную панель и повторите отправку.";

pub(super) fn next_id() -> u64 {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}
impl Policy {
    pub(super) fn parse(text: &str) -> Self {
        Self::ALL
            .into_iter()
            .find(|p| p.name() == text)
            .unwrap_or_default()
    }
}
#[derive(Default)]
pub(super) struct ChatTab {
    pub id: u64,
    pub label: String,
    pub target: String,
    pub busy: bool,
    pub processes: usize,
    pub pending: bool,
    pub unread: bool,
    pub detail: String,
    pub snapshot: Option<overview::Snapshot>,
    pub goal: String,
}

impl Panel {
    // An empty composer follows a pane with no chat. It is never parked.
    pub(super) fn ensure_chat(&mut self) {
        if self.chat_id == 0 {
            self.chat_id = next_id();
            self.reveal_chat = true;
        }
    }
    // Explicitly opening a background chat should keep it visible until
    // the next real tmux focus change. A missing status line is transient.
    pub(super) fn follows(&mut self, live: Option<u64>) -> bool {
        let Some(id) = live else { return true };
        if self.project.is_some() {
            return true;
        }
        let bound = *self.tmux_id.get_or_insert(id);
        if Some(bound) == live {
            if self.chat_notice.as_deref() == Some(TMUX_UNAVAILABLE) {
                self.chat_notice = None;
            }
            self.viewed_from = None;
            return true;
        }
        self.viewed_from == live
    }
    fn take_for_pane(
        background: &mut Vec<Self>,
        uid: u64,
        live: Option<u64>,
        chat: Option<u64>,
        policy: Policy,
    ) -> Self {
        if let Some(i) = background.iter().rposition(|p| {
            p.uid == uid
                && match chat {
                    Some(id) => p.chat_id == id,
                    None => p.project.is_some() || live.is_none() || p.tmux_id == live,
                }
        }) {
            let mut next = background.remove(i);
            next.viewed_from = live.filter(|_| next.tmux_id != live);
            return next;
        }
        let mut next = Self {
            uid,
            tmux_id: live,
            policy,
            ..Default::default()
        };
        if chat == Some(0) {
            next.ensure_chat();
        }
        next
    }
    pub(crate) fn watching(&self) -> bool {
        self.watch.is_some()
            || self
                .controls
                .as_ref()
                .is_some_and(controls::Session::waiting)
    }
    pub(super) fn pending_decision(&self) -> bool {
        self.tmux_wait.is_some()
            || self.offer_screen
            || (self.proposal.is_some() && !self.auto_pending)
            || self.needs_permission()
            || self.planned.is_some()
            || self.project.as_ref().is_some_and(|p| {
                !p.forms.is_empty()
                    || !p.permissions.is_empty()
                    || p.rewind.is_some()
                    || p.worker.is_none()
                        && p.recovery.as_ref().is_some_and(|r| r.request.is_some())
            })
    }
    fn task_goal(&self) -> &str {
        if let Some(s) = &self.controls {
            return &s.goal;
        }
        if let Some(plan) = self.project.as_ref().and_then(|p| p.recovery.as_ref()) {
            return &plan.goal;
        }
        if let Some(task) = &self.paused {
            return &task.goal;
        }
        &self.sent
    }
    fn task_detail(&self) -> String {
        let project = self.project.as_ref();
        let mut detail = if let Some(id) = self.tmux_id.filter(|_| self.tmux_wait.is_some()) {
            format!("Жду панель tmux %{id}")
        } else if let Some(form) = project.and_then(|p| p.forms.front()) {
            format!("Вопрос · {}", clip(form.current(), 42))
        } else if self.pending_decision() {
            "Ждёт решения".into()
        } else if let Some(p) = project.filter(|p| p.worker.is_some()) {
            if let Some(board) = team::Board::project(p) {
                board.summary()
            } else if let Some(list) = checklist::List::latest(&p.tasks) {
                clip(&list.summary(), 55)
            } else {
                p.tasks
                    .iter()
                    .rev()
                    .find(|t| t.status == "in_progress")
                    .map(|t| clip(&t.title, 42))
                    .unwrap_or_else(|| "Ожидание ответа".into())
            }
        } else if self.watch.is_some() {
            "Жду завершения команды".into()
        } else if self.busy() {
            "В работе".into()
        } else if project.is_some_and(|p| p.recovery.is_some()) {
            "Задача на паузе".into()
        } else if let Some(p) = project.filter(|p| !p.notice.is_empty()) {
            p.notice.clone()
        } else if self.paused.is_some() || !self.interrupted.is_empty() {
            "На паузе".into()
        } else if self.unread {
            "Есть ответ".into()
        } else {
            "Чат".into()
        };
        if let Some(start) = project
            .and_then(|p| p.started)
            .or(self.activity.started.filter(|_| self.busy()))
        {
            detail.push_str(&format!(" · {} с", start.elapsed().as_secs()));
        }
        if let Some(p) = project.filter(|p| !p.agents.is_empty()) {
            let active = p.agents.iter().filter(|a| a.active()).count();
            detail.push_str(&format!(" · агентов в работе {active}/{}", p.agents.len()));
        }
        if let Some(p) = project.filter(|p| p.jobs.running() > 0) {
            detail.push_str(&format!(" · в фоне {}", p.jobs.running()));
        }
        if project.is_some_and(|p| p.aside.as_ref().is_some_and(aside::Aside::running)) {
            detail.push_str(" · отдельный вопрос");
        }
        if let Some(p) = project.filter(|p| !p.queue.is_empty()) {
            detail.push_str(&format!(
                " · {} {}",
                if p.queue_paused {
                    "на паузе"
                } else {
                    "в очереди"
                },
                p.queue.len()
            ));
        }
        detail
    }
    pub(super) fn busy(&self) -> bool {
        self.needs_permission()
            || self.job.is_some()
            || self.project_busy()
            || self.auto_pending
            || self.watching()
    }
    pub(super) fn inherit_layout(&mut self, old: &Self) {
        self.reveal_chat = true;
        self.side = old.side;
        self.width_cells = old.width_cells;
        self.height_cells = old.height_cells;
        self.visible = old.visible;
        self.focused = old.focused;
        self.focus_editor = self.focused;
        self.review_visible = false;
        self.suggestions = Default::default();
    }
    // ACP projects have no PTY authority. After their tab closes, keep the
    // project conversation reachable from another pane without rebinding a
    // terminal request or making the previous pane's context available.
    fn keep_project(&mut self, replacement: Option<u64>) -> bool {
        let Some(uid) = replacement.filter(|_| self.project.is_some()) else {
            return false;
        };
        self.uid = uid;
        self.selection = None;
        self.share_screen = false;
        self.verify_output = false;
        self.share_errors = false;
        self.paused = None;
        for t in &mut self.history {
            t.source = None;
        }
        true
    }
    pub(crate) fn reconnect_pane(&mut self, old: u64, new: u64) {
        if self.uid != old || self.keep_project(Some(new)) {
            return;
        }
        self.reset();
        self.inspector = None;
        self.uid = new;
        self.report_status = false;
        self.paused = None;
        self.interrupted.clear();
        self.share_screen = false;
        self.verify_output = false;
        self.share_errors = false;
        self.selection = None;
        self.navigation = None;
        self.navigation_failed = false;
        self.tmux_id = None;
        self.viewed_from = None;
        self.application = None;
        self.source = None;
        for t in &mut self.history {
            t.source = None;
        }
        self.chat_notice =
            Some("Новое SSH-подключение. Проверьте состояние удалённой сессии.".into());
    }
    fn tick(&mut self, app: &App) {
        if !self.check_budget() {
            return;
        }
        self.poll();
        self.poll_project(app.waker.clone());
        self.poll_browser(app.waker.clone());
        if self.tmux_id.is_some() {
            let pane = app.find_pane_by_uid(self.uid);
            if pane.is_some_and(|p| self.drive_hidden(p, app.broadcast_input, app.waker.clone()))
                || self.defer_tmux(pane)
            {
                return;
            }
        }
        if self.auto_pending {
            self.deliver(app, Delivery::Automatic);
        }
        self.observe(app);
        self.observe_controls(app);
    }
}
impl App {
    pub(super) fn activate_chat(&mut self, uid: u64, chat: Option<u64>) {
        let live = self
            .focused_pane()
            .filter(|p| p.uid == uid)
            .and_then(interactive::ready_tmux);
        let Some(old) = self.rook.as_mut() else {
            return;
        };
        if old.uid == uid
            && chat != Some(0)
            && match chat {
                Some(id) => id == old.chat_id,
                None => old.follows(live),
            }
        {
            return;
        }
        let mut next = Panel::take_for_pane(
            &mut self.rook_background,
            uid,
            live,
            chat,
            Policy::parse(&self.rook_policy),
        );
        next.inherit_layout(old);
        let mut old = self.rook.replace(next).unwrap();
        old.navigation = None;
        old.navigation_failed = false;
        old.focused = false;
        old.dragging = false;
        old.selection = None;
        old.chat_tabs.clear();
        old.overview = None;
        if old.chat_id != 0 {
            self.rook_background.push(old);
        }
        self.selection = None;
        self.ime_preedit.clear();
        self.ime_anchor = None;
    }
    pub(crate) fn select_chat(&mut self, id: u64) {
        if id == 0 {
            if let Some(uid) = self.focused_pane().map(|p| p.uid) {
                self.activate_chat(uid, Some(0));
            }
        } else if let Some(uid) = self
            .rook_background
            .iter()
            .find(|p| p.chat_id == id)
            .map(|p| p.uid)
        {
            if let Some((t, i)) = self.find_pane_indices_by_uid(uid) {
                self.select_tab(t);
                self.focus_pane_index(i);
                self.activate_chat(uid, Some(id));
                self.sync_terminal_size();
            }
        }
        self.focus_rook_panel();
    }
    pub(crate) fn stop_delegate(&mut self, chat: u64, key: u64) {
        let Some(p) = self
            .rook
            .iter_mut()
            .chain(&mut self.rook_background)
            .find(|p| p.chat_id == chat)
            .and_then(|p| p.project.as_mut())
        else {
            return;
        };
        if let Some(id) = p.agents.iter().find(|a| a.key == key).map(|a| a.id.clone()) {
            p.stop_agent(&id);
        }
    }

    pub(crate) fn stop_chat(&mut self, id: u64) {
        if let Some(p) = self
            .rook
            .iter_mut()
            .chain(&mut self.rook_background)
            .find(|p| p.chat_id == id && p.busy())
        {
            p.cancel_request();
        }
    }

    pub(crate) fn close_chat(&mut self, id: u64) {
        if id == 0 {
            return;
        }
        let live = self.focused_pane().and_then(interactive::ready_tmux);
        if let Some(active) = &mut self.rook {
            if active.chat_id == id {
                let mut next = Panel::take_for_pane(
                    &mut self.rook_background,
                    active.uid,
                    live,
                    None,
                    Policy::parse(&self.rook_policy),
                );
                next.inherit_layout(active);
                *active = next;
                self.ime_preedit.clear();
                self.ime_anchor = None;
            } else {
                self.rook_background.retain(|p| p.chat_id != id);
            }
            if active.chat_id == 0 && self.rook_background.is_empty() {
                active.focused = false;
                active.visible = false;
                self.sync_terminal_size();
            }
        }
    }

    pub(crate) fn start_chat_rename(&mut self, id: u64) {
        let Some(tab) = self
            .rook
            .as_ref()
            .and_then(|p| p.chat_tabs.iter().find(|t| t.id == id))
        else {
            return;
        };
        self.rename_tab = Some(crate::RenameTabState {
            target: crate::RenameTarget::Rook(id),
            buffer: tab.label.clone(),
            pristine: true,
        });
    }

    pub(crate) fn rename_chat(&mut self, id: u64, title: Option<String>) {
        if let Some(p) = self
            .rook
            .iter_mut()
            .chain(&mut self.rook_background)
            .find(|p| p.chat_id == id)
        {
            p.chat_title = title;
        }
    }
    pub(crate) fn save_rook_policy(&mut self) {
        if let Some(p) = &mut self.rook {
            if std::mem::take(&mut p.changed_policy) {
                self.rook_policy = p.policy.name().into();
                if let Some(save) = &self.on_rook_policy_change {
                    save(&self.rook_policy);
                }
            }
        }
    }
    pub(super) fn drive_chats(&mut self) {
        let uid = self.focused_pane().map(|p| p.uid);
        let visible = self.rook_layout().is_some();
        if let Some(uid) = uid {
            if visible && !self.mouse_dragging {
                self.activate_chat(uid, None);
            }
        }
        let mut chats = std::mem::take(&mut self.rook_background);
        let mut active = self.rook.take().unwrap();
        active.poll_navigation();
        if !visible {
            active.focused = false;
        }
        if active
            .selection
            .as_ref()
            .is_some_and(|(s, _)| Some(*s) != self.selection)
        {
            active.selection = None;
        }
        chats.retain_mut(|p| self.find_pane_indices_by_uid(p.uid).is_some() || p.keep_project(uid));
        if self.find_pane_indices_by_uid(active.uid).is_none() {
            active.keep_project(uid);
        }
        let plan_dir = self.chat_dir();
        let mut labels = Vec::new();
        let current = active.chat_id;
        let overview_open = active.overview.is_some() && visible;
        for chat in chats.iter_mut().chain(std::iter::once(&mut active)) {
            chat.plan_dir = plan_dir.clone();
            let running = chat.busy();
            chat.tick(self);
            if visible && !overview_open && self.window_focused && chat.chat_id == current {
                chat.unread = false;
            } else if running && !chat.busy() {
                chat.unread = true;
            }
            if chat.chat_id == 0 {
                continue;
            }
            if let Some((ti, pi)) = self.find_pane_indices_by_uid(chat.uid) {
                let tab = &self.tabs[ti];
                let name = tab
                    .custom_title
                    .clone()
                    .or_else(|| tab.pane_at(pi).map(|p| p.display_title()))
                    .unwrap_or_default();
                let name = name.rsplit('/').next().unwrap_or(&name);
                let label = if tab.panes().len() > 1 {
                    format!("{}.{} · {}", ti + 1, pi + 1, name)
                } else {
                    name.to_owned()
                };
                let label = match chat.tmux_id.filter(|_| chat.project.is_none()) {
                    Some(id) => format!("%{id} · {label}"),
                    None => label,
                };
                labels.push(ChatTab {
                    id: chat.chat_id,
                    target: chat.project.as_ref().map(|p| p.label()).unwrap_or_else(|| {
                        format!("Вкладка {} · панель {} · {label}", ti + 1, pi + 1)
                    }),
                    label: chat.chat_title.clone().unwrap_or(label),
                    detail: chat.task_detail(),
                    snapshot: overview_open.then(|| overview::Snapshot::capture(chat)),
                    goal: clip(chat.task_goal(), 100),
                    unread: chat.unread,
                    busy: chat.busy(),
                    processes: chat.project.as_ref().map_or(0, |p| p.jobs.running()),
                    pending: chat.pending_decision(),
                });
            }
        }
        labels.sort_by_key(|row| row.id);
        active.chat_tabs = labels;
        self.rook = Some(active);
        self.rook_background = chats;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reconnect_preserves_chat_and_draft_without_old_pty_authority() {
        let mut p = Panel {
            uid: 7,
            question: "Draft".into(),
            sent: "Prior task".into(),
            share_screen: true,
            verify_output: true,
            auto_pending: true,
            proposal: Some("pwd".into()),
            controls: Some(controls::Session::default()),
            ..Default::default()
        };
        p.reconnect_pane(4, 8);
        assert!(p.auto_pending && p.share_screen);
        p.reconnect_pane(7, 8);
        assert_eq!(p.uid, 8);
        assert_eq!(p.question, "Draft");
        assert_eq!(p.history.back().unwrap().question, "Prior task");
        assert!(!p.busy() && !p.task_access() && p.proposal.is_none() && p.paused.is_none());
    }
    #[test]
    fn only_a_project_can_survive_closing_its_pty() {
        let mut p = Panel {
            uid: 7,
            share_screen: true,
            ..Default::default()
        };
        assert!(!p.keep_project(Some(9)));
        assert_eq!(p.uid, 7);
        p.project = Some(project::Project {
            session: Some("session".into()),
            ..Default::default()
        });
        assert!(p.keep_project(Some(9)));
        assert_eq!(p.uid, 9);
        assert_eq!(p.project.unwrap().session.as_deref(), Some("session"));
        assert!(!p.share_screen);
    }
    #[test]
    fn header_prioritizes_background_decisions_and_unread_results() {
        let mut p = Panel::default();
        p.chat_tabs.push(ChatTab {
            id: 7,
            busy: true,
            ..Default::default()
        });
        assert_eq!(p.header(), "  Rook …");
        p.chat_tabs[0].pending = true;
        assert_eq!(p.header(), "  Rook !");
        p.chat_tabs[0] = ChatTab {
            id: 7,
            unread: true,
            ..Default::default()
        };
        assert_eq!(p.header(), "  Rook •");
    }
    #[test]
    fn tmux_chats_isolate_drafts_and_grants_and_allow_manual_review() {
        let mut parked = Vec::new();
        let take = |pool: &mut Vec<Panel>, live, chat| {
            Panel::take_for_pane(pool, 1, Some(live), chat, Policy::default())
        };
        let mut first = take(&mut parked, 0, Some(0));
        let id = first.chat_id;
        first.question = "первый".into();
        first.share_screen = true;
        assert!(first.follows(None));
        assert!(!first.follows(Some(1)));
        parked.push(first);
        let mut second = take(&mut parked, 1, None);
        assert!(second.question.is_empty() && !second.share_screen);
        assert_eq!(second.chat_id, 0);
        second.ensure_chat();
        second.question = "второй".into();
        parked.push(second);
        let mut review = take(&mut parked, 1, Some(id));
        assert!(review.follows(Some(1)));
        assert_eq!(review.tmux_id, Some(0));
        assert!(!review.follows(Some(2)));
        parked.push(review);
        assert_eq!(take(&mut parked, 1, None).question, "второй");
        let mut restored = take(&mut parked, 0, None);
        assert!(restored.share_screen);
        assert_eq!(restored.question, "первый");
        assert!(!restored.follows(Some(1)));
    }
    #[test]
    fn switching_panes_does_not_replace_closed_chats() {
        let mut parked = Vec::new();
        let other = Panel::take_for_pane(&mut parked, 2, None, Some(0), Policy::default());
        let id = other.chat_id;
        parked.push(other);
        for _ in 0..3 {
            let empty = Panel::take_for_pane(&mut parked, 1, None, None, Policy::default());
            assert_eq!(empty.chat_id, 0);
            assert_eq!(parked[0].chat_id, id);
        }
        let mut draft = Panel::take_for_pane(&mut parked, 1, None, None, Policy::default());
        draft.ensure_chat();
        let new_id = draft.chat_id;
        assert_ne!(new_id, 0);
        draft.ensure_chat();
        assert_eq!(draft.chat_id, new_id);
        draft.chat_title = Some("Логи".into());
        parked.push(draft);
        let restored = Panel::take_for_pane(&mut parked, 1, None, None, Policy::default());
        assert_eq!(restored.chat_title.as_deref(), Some("Логи"));
        assert_eq!(parked[0].chat_id, id);
    }
}
