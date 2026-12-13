//! An in-memory view over live chats. Never copy a permission or a worker into
//! the overview. Actions are dispatched using chat and child identities.
use super::{chats::ChatTab, gui::Action, *};
use egui::{Color32, Label, RichText, Ui};

#[derive(Default, Clone, Copy, PartialEq, Debug)]
pub(super) enum Filter {
    #[default]
    All,
    Waiting,
    Active,
    Unread,
    Problems,
}
impl Filter {
    fn matches(self, tab: &ChatTab) -> bool {
        match self {
            Self::All => true,
            Self::Waiting => tab.pending,
            Self::Active => tab.busy || tab.processes > 0,
            Self::Unread => tab.unread,
            Self::Problems => tab.snapshot.as_ref().is_some_and(|s| s.problem),
        }
    }
}

fn excerpt(text: &str, limit: usize) -> String {
    let mut chars = text.chars();
    let mut preview: String = chars
        .by_ref()
        .take(limit)
        .map(|c| if c.is_control() && c != '\n' { ' ' } else { c })
        .collect();
    if chars.next().is_some() {
        preview.push('…');
    }
    preview
}

struct Child {
    key: u64,
    number: usize,
    parent: Option<usize>,
    title: String,
    state: &'static str,
    active: bool,
    can_stop: bool,
    waiting: bool,
    failed: bool,
    observed: Option<(Instant, Option<Instant>)>,
    detail: String,
    output: String,
}
#[derive(Default)]
pub(super) struct Snapshot {
    children: Vec<Child>,
    jobs: Vec<(String, String)>,
    problem: bool,
    progress: Option<(usize, usize, String)>,
    result: String,
}
impl Snapshot {
    pub fn capture(p: &Panel) -> Self {
        let mut result = Self::default();
        if !p.busy() && !p.answer.is_empty() {
            result.result = excerpt(&p.answer, 220);
        }
        if let Some(s) = p.controls.as_ref().filter(|s| !s.run.plan.is_empty()) {
            result.progress = Some((
                s.run.done,
                s.run.plan.len(),
                s.run
                    .plan
                    .get(s.run.done)
                    .map_or(String::new(), |step| clip(step, 95)),
            ));
        }
        let Some(project) = &p.project else {
            return result;
        };
        result.problem = project.jobs.disconnected
            || project.notice == "Ошибка"
            || project.tasks.iter().any(|t| t.status == "failed");
        if let Some(run) = &project.execution {
            let done = run.draft.done.len();
            result.progress = Some((
                done + run.step,
                done + run.draft.items.len(),
                clip(&run.draft.items[run.step], 95),
            ));
        } else if let Some(plan) = project.recovery.as_ref().filter(|r| r.request.is_none()) {
            let done = plan.done.len();
            result.progress = Some((
                done,
                done + plan.remaining.len(),
                plan.remaining
                    .first()
                    .map_or(String::new(), |s| clip(s, 95)),
            ));
        }
        let index: std::collections::HashMap<_, _> = project
            .agents
            .iter()
            .enumerate()
            .map(|(i, a)| (a.id.as_str(), i + 1))
            .collect();
        for (i, a) in project.agents.iter().enumerate() {
            let waiting = a.state == "requires_action"
                || project.forms.iter().any(|f| f.owner == a.id)
                || project
                    .permissions
                    .iter()
                    .any(|v| v["params"]["sessionId"] == a.id);
            let name = if a.title.is_empty() {
                &a.assignment
            } else {
                &a.title
            };
            let mut detail = String::new();
            if let Some(call) = a.calls.last() {
                let (title, status) = (&call.title, &call.status);
                let mark = match status.as_str() {
                    "failed" => "Ошибка",
                    "completed" => "Готово",
                    _ if a.active() => "Вызов",
                    _ => "Последний вызов",
                };
                detail = format!("{mark} · {}", clip(title, 120));
            }
            result.children.push(Child {
                key: a.key,
                number: i + 1,
                parent: index.get(a.parent.as_str()).copied(),
                title: clip(name, 150),
                state: if waiting && !a.stopping {
                    "Ждёт решения"
                } else {
                    a.label()
                },
                active: a.active(),
                can_stop: a.can_stop && a.active() && !a.stopping,
                failed: matches!(
                    a.state.as_str(),
                    "error" | "max_tokens" | "max_turn_requests"
                ),
                waiting,
                observed: a.observed,
                detail,
                output: excerpt(&a.output, 400),
            });
        }
        result.problem |= result.children.iter().any(|c| c.failed);
        for row in project.jobs.rows().iter().rev() {
            result.problem |= row["timed_out"] == true
                || row["interrupted"] == true
                || row["exit_code"].as_i64().is_some_and(|code| code != 0);
            let label = row["label"]
                .as_str()
                .or_else(|| row["id"].as_str())
                .unwrap_or("Процесс");
            let state = if jobs::running(row) {
                if project.jobs.disconnected {
                    "Нет связи".into()
                } else {
                    "Работает".into()
                }
            } else if row["timed_out"] == true {
                "Истёк лимит".into()
            } else if row["interrupted"] == true {
                "Прерван".into()
            } else if let Some(n) = row["exit_code"].as_i64() {
                format!("Код {n}")
            } else {
                "Нет кода выхода".into()
            };
            if let Some(id) = row["id"].as_str() {
                result
                    .jobs
                    .push((id.to_string(), format!("{state} · {}", clip(label, 120))));
            }
        }
        result
    }
    fn range(&self, now: Instant) -> Option<(Instant, Instant)> {
        let mut times = self
            .children
            .iter()
            .filter_map(|a| a.observed)
            .map(|(a, b)| (a, b.unwrap_or(now)));
        let first = times.next()?;
        Some(times.fold(first, |(a, b), (c, d)| (a.min(c), b.max(d))))
    }
}
fn stop(ui: &mut Ui, label: &str, cmd: Action, action: &mut Option<Action>) {
    ui.menu_button("Стоп", |ui| {
        ui.set_max_width(208.);
        ui.label("Уже запущенные команды могут продолжить работу.");
        if ui.button(label).clicked() {
            *action = Some(cmd);
            ui.close_menu();
        }
    });
}
fn child(
    ui: &mut Ui,
    c: &Child,
    chat: u64,
    range: Option<(Instant, Instant)>,
    now: Instant,
    accent: Color32,
    action: &mut Option<Action>,
) {
    let color = if c.waiting {
        Color32::from_rgb(240, 175, 97)
    } else if c.failed {
        Color32::LIGHT_RED
    } else if c.active {
        accent
    } else {
        ui.visuals().weak_text_color()
    };
    let id = match c.parent {
        Some(n) => format!("#{n} → #{}", c.number),
        None => format!("#{}", c.number),
    };
    ui.horizontal_wrapped(|ui| {
        ui.weak(id);
        if c.active {
            ui.add(egui::Spinner::new().size(10.).color(color));
        }
        ui.colored_label(color, c.state);
        if let Some((start, end)) = c.observed {
            let t = end.unwrap_or(now).saturating_duration_since(start);
            ui.weak(format!("{:.1} с", t.as_secs_f32()));
        }
        if c.can_stop {
            stop(
                ui,
                "Остановить только этого агента",
                Action::StopDelegate(chat, c.key),
                action,
            );
        }
    });
    if let (Some((origin, limit)), Some((start, end))) = (range, c.observed) {
        let size = egui::vec2(ui.available_width().max(1.), 4.);
        let (r, response) = ui.allocate_exact_size(size, egui::Sense::hover());
        let total = limit
            .saturating_duration_since(origin)
            .as_secs_f32()
            .max(0.001);
        let x = |t: Instant| {
            r.left()
                + r.width()
                    * (t.saturating_duration_since(origin).as_secs_f32() / total).clamp(0., 1.)
        };
        let left = x(start).min(r.right() - 1.);
        let right = x(end.unwrap_or(now)).max(left + 1.);
        ui.painter().rect_filled(r, 2., color.gamma_multiply(0.12));
        ui.painter().rect_filled(
            egui::Rect::from_min_max(egui::pos2(left, r.top()), egui::pos2(right, r.bottom())),
            2.,
            color,
        );
        response.on_hover_text("Время наблюдения от старта первого агента в этом чате");
    }
    ui.add(Label::new(&c.title).wrap());
    if !c.detail.is_empty() {
        ui.weak(&c.detail);
    }
    if !c.output.is_empty() {
        ui.collapsing("Результат", |ui| {
            ui.add(Label::new(&c.output).wrap().selectable(true));
        });
    }
}
fn card(ui: &mut Ui, tab: &ChatTab, accent: Color32, action: &mut Option<Action>) {
    let color = if tab.pending {
        Color32::from_rgb(240, 175, 97)
    } else {
        accent
    };
    ui.group(|ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            if tab.unread {
                ui.colored_label(accent, "●");
            }
            if ui
                .button(RichText::new(clip(&tab.label, 22)).strong())
                .on_hover_text("Открыть чат")
                .clicked()
            {
                *action = Some(Action::Chat(tab.id));
            }
            if tab.busy {
                stop(
                    ui,
                    "Остановить запрос и очистить очередь",
                    Action::StopChat(tab.id),
                    action,
                );
            }
        });
        ui.add(Label::new(RichText::new(&tab.target).small()).truncate())
            .on_hover_text(&tab.target);
        if !tab.goal.is_empty() {
            ui.add(Label::new(&tab.goal).wrap());
        }
        ui.colored_label(color, &tab.detail);
        if tab.pending && ui.button("К запросу").clicked() {
            *action = Some(Action::Chat(tab.id));
        }
        let Some(snapshot) = &tab.snapshot else {
            return;
        };
        if let Some((done, count, title)) = &snapshot.progress {
            if *count > 0 {
                ui.add(
                    egui::ProgressBar::new(*done as f32 / *count as f32)
                        .desired_height(4.)
                        .fill(accent),
                );
                ui.weak(format!("Готово {done}/{count} · {title}"));
            }
        }
        if !snapshot.children.is_empty() {
            let now = Instant::now();
            let span = snapshot.range(now);
            let running = snapshot.children.iter().filter(|c| c.active).count();
            ui.separator();
            ui.strong(format!(
                "Агенты · в работе {running}/{}",
                snapshot.children.len()
            ));
            for c in &snapshot.children {
                ui.push_id(c.key, |ui| child(ui, c, tab.id, span, now, accent, action));
            }
        }
        if !snapshot.jobs.is_empty() {
            ui.collapsing(
                format!("Процессы · {}", snapshot.jobs.len()),
                |ui| {
                    for (i, (_, job)) in snapshot.jobs.iter().enumerate() {
                        if ui
                            .add(egui::Button::new(job).wrap())
                            .on_hover_text("Открыть вывод в чате")
                            .clicked()
                        {
                            *action = Some(Action::JobChat(tab.id, i));
                        }
                    }
                },
            );
        }
        if !snapshot.result.is_empty() {
            ui.collapsing("Ответ Rook", |ui| {
                ui.label(&snapshot.result);
            });
        }
    });
}

impl App {
    pub(crate) fn overview_job(&mut self, chat: u64, index: usize) {
        let Some(id) = self
            .rook
            .as_ref()
            .and_then(|p| p.chat_tabs.iter().find(|t| t.id == chat))
            .and_then(|tab| tab.snapshot.as_ref())
            .and_then(|s| s.jobs.get(index))
            .map(|(id, _)| id.clone())
        else {
            return;
        };
        self.select_chat(chat);
        if let Some(p) = self
            .rook
            .as_mut()
            .filter(|p| p.chat_id == chat)
            .and_then(|p| p.project.as_mut().map(|project| (project, p.policy)))
        {
            let (project, policy) = p;
            project.jobs.collapsed = false;
            if let Some(index) = project.jobs.rows().iter().position(|row| row["id"] == id) {
                let control = if project.jobs.selected.as_ref() == Some(&id) {
                    jobs::Control::Refresh
                } else {
                    jobs::Control::Output(index)
                };
                project.monitor_jobs(control, policy, self.waker.clone());
            }
        }
    }
}

impl Panel {
    pub(super) fn overview_view(
        &mut self,
        ui: &mut Ui,
        active: bool,
        accent: Color32,
    ) -> Option<Action> {
        let mut action = None;
        let mut close = active
            && !ui.memory(|m| m.any_popup_open())
            && ui.input(|i| i.key_pressed(egui::Key::Escape));
        ui.horizontal_wrapped(|ui| {
            if ui.button("← К чату").clicked() {
                close = true;
            }
            ui.strong("Задачи");
        });
        let filter = self.overview.as_mut().unwrap();
        ui.horizontal_wrapped(|ui| {
            for (f, title) in [
                (Filter::All, "Все"),
                (Filter::Waiting, "Ждут"),
                (Filter::Active, "В работе"),
                (Filter::Unread, "Новые"),
                (Filter::Problems, "Ошибки"),
            ] {
                let n = self.chat_tabs.iter().filter(|t| f.matches(t)).count();
                ui.selectable_value(filter, f, format!("{title} {n}"));
            }
        });
        ui.separator();
        egui::ScrollArea::vertical()
            .id_salt(("rook-overview", *filter as u8))
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let mut found = false;
                for tab in self.chat_tabs.iter().filter(|t| filter.matches(t)) {
                    found = true;
                    ui.push_id(tab.id, |ui| card(ui, tab, accent, &mut action));
                }
                if !found {
                    ui.weak("В этой группе нет задач");
                }
            });
        if self.chat_tabs.iter().any(|tab| Filter::Active.matches(tab)) {
            ui.ctx().request_repaint_after(Duration::from_millis(500));
        }
        if close || matches!(action, Some(Action::Chat(_) | Action::JobChat(..))) {
            self.overview = None;
            self.focus_editor = true;
            ui.ctx().request_repaint();
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use egui::{vec2, Context, Event, Modifiers, PointerButton, Pos2, RawInput, Rect};
    use serde_json::json;

    fn sample() -> Panel {
        let mut p = project::Project {
            session: Some("root".into()),
            ..Default::default()
        };
        for i in 1..=10 {
            p.child_event(format!("a{i}"),if i==1{"root".into()}else{"a1".into()},json!({"sessionUpdate":"subagent_update","title":format!("Work {i}"),"state":{"state":"running"},"_meta":{"rook":{"cancelChild":true}}}));
        }
        p.permissions
            .push_back(json!({"params":{"sessionId":"a2"}}));
        p.child_event("a3".into(),"a1".into(),json!({"sessionUpdate":"subagent_update","state":{"state":"idle","stopReason":"error"}}));
        p.jobs.report = json!({"jobs":[{"id":"job-1","label":"build","running":true},{"id":"job-2","exit_code":1}]});
        Panel {
            project: Some(p),
            ..Default::default()
        }
    }

    #[test]
    fn preview_preserves_lines_and_marks_truncation() {
        assert_eq!(excerpt("да\nнет", 6), "да\nнет");
        assert_eq!(excerpt("a\tb😄д", 4), "a b😄…");
    }

    #[test]
    fn overview_includes_nested_tasks_waiting_for_approval_and_failures() {
        let p = sample();
        let data = Snapshot::capture(&p);
        assert_eq!(data.children.len(), 10);
        assert_eq!(data.children[1].parent, Some(1));
        assert!(data.children[1].waiting && data.children[1].can_stop);
        assert!(data.children[2].failed && !data.children[2].can_stop);
        assert!(data.children[2].observed.unwrap().1.is_some());
        assert_eq!(data.jobs[0].0, "job-2");
        assert_eq!(data.jobs[1].0, "job-1");
        let row = ChatTab {
            snapshot: Some(data),
            pending: p.pending_decision(),
            ..Default::default()
        };
        assert!(Filter::Waiting.matches(&row) && Filter::Problems.matches(&row));
        assert!(!Filter::Unread.matches(&row));
    }
    #[test]
    fn restored_children_have_no_invented_times() {
        let mut p = project::Project {
            loading: true,
            ..Default::default()
        };
        p.child_event(
            "a".into(),
            "root".into(),
            json!({"sessionUpdate":"subagent_update","state":{"state":"running"}}),
        );
        p.child_event("a".into(),"root".into(),json!({"sessionUpdate":"subagent_update","state":{"state":"idle","stopReason":"end_turn"}}));
        assert!(p.agents[0].observed.is_none());
    }
    fn render(
        ctx: &Context,
        p: &mut Panel,
        events: Vec<Event>,
        find: &str,
    ) -> (Option<Action>, Vec<Pos2>) {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(350., 650.));
        let mut action = None;
        let frame = ctx.run(
            RawInput {
                screen_rect: Some(rect),
                events,
                ..Default::default()
            },
            |ctx| {
                action = p.widgets(ctx, rect, "pane", true, false);
            },
        );
        let points = frame
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text().contains(find) => {
                    Some(t.pos + t.galley.size() * 0.5)
                }
                _ => None,
            })
            .collect();
        (action, points)
    }
    fn click(ctx: &Context, p: &mut Panel, label: &str, i: usize) -> Option<Action> {
        render(ctx, p, vec![], label);
        let points = render(ctx, p, vec![], label).1;
        let pos = *points
            .get(i)
            .unwrap_or_else(|| panic!("missing {label} {i}"));
        let events = |pressed| {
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
        assert!(render(ctx, p, events(true), label).0.is_none());
        render(ctx, p, events(false), label).0
    }

    #[test]
    fn unread_filter_keeps_job_link_to_owner() {
        let ctx = Context::default();
        let mut data = Snapshot::capture(&sample());
        data.children.clear();
        let mut p = Panel {
            chat_id: 1,
            overview: Some(Filter::All),
            chat_tabs: vec![
                ChatTab {
                    id: 1,
                    label: "Current".into(),
                    ..Default::default()
                },
                ChatTab {
                    id: 7,
                    label: "Background".into(),
                    unread: true,
                    snapshot: Some(data),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        assert_eq!(click(&ctx, &mut p, "Новые", 0), None);
        assert_eq!(p.overview, Some(Filter::Unread));
        assert!(render(&ctx, &mut p, vec![], "Current").1.is_empty());
        assert_eq!(click(&ctx, &mut p, "Процессы", 0), None);
        assert_eq!(click(&ctx, &mut p, "build", 0), Some(Action::JobChat(7, 1)));
        assert!(p.chat_tabs[1].unread);
    }

    #[test]
    fn overview_routes_controls_by_identity_and_escape_preserves_work() {
        let ctx = Context::default();
        let mut data = Snapshot::capture(&sample());
        let target = data.children[0].key;
        data.children.truncate(2);
        let mut p = Panel {
            chat_id: 1,
            question: "Черновик".into(),
            overview: Some(Filter::All),
            chat_tabs: vec![ChatTab {
                id: 7,
                label: "Background".into(),
                busy: true,
                pending: true,
                snapshot: Some(data),
                ..Default::default()
            }],
            ..Default::default()
        };
        let (_tx, rx) = mpsc::channel();
        p.job = Some(Job {
            result: rx,
            _cancel: mpsc::channel().0,
        });
        assert_eq!(click(&ctx, &mut p, "Стоп", 1), None);
        assert_eq!(
            click(&ctx, &mut p, "Остановить только этого агента", 0),
            Some(Action::StopDelegate(7, target))
        );
        assert_eq!(click(&ctx, &mut p, "К запросу", 0), Some(Action::Chat(7)));
        assert!(p.overview.is_none());
        p.overview = Some(Filter::Active);
        let key = Event::Key {
            key: egui::Key::Escape,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        assert_eq!(render(&ctx, &mut p, vec![key], "").0, None);
        assert!(p.overview.is_none() && p.busy());
        assert_eq!(p.question, "Черновик");
    }
}
