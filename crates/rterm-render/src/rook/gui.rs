use super::paths::Choice;
use super::*;

use egui::{
    pos2, vec2, Button, Color32, Context, Id, Key, Label, Rect, RichText, ScrollArea, TextEdit, Ui,
    UiBuilder,
};
use winit::{
    event::KeyEvent,
    keyboard::{KeyCode, ModifiersState},
};

const PROMPTS: &[&str] = &[
    "Как найти файлы больше 1 ГБ?",
    "Почему команда завершилась ошибкой?",
    "Проверь нагрузку на сервере",
    "Найди мне вкладку с nginx",
    "Как узнать, какой процесс занял порт?",
    "Объясни ошибки в логах",
    "Как проверить свободное место на диске?",
    "Покажи процессы с высоким расходом памяти",
    "Как посмотреть последние коммиты Git?",
    "Проверь время работы сервера",
    "/tab",
    "/help",
    "Сгруппируй ошибки за последние 1000 строк",
    "Следи за ошибками в логах 20 секунд",
    "/logs ",
    "/logs file ",
    "/logs ssh ",
    "/context",
    "/attach ",
    "/memory",
    "/remember ",
    "/forget ",
    "/compact",
    "/find ",
    "/fork",
    "/project ",
    "/ssh",
    "/terminal",
    "/shell bash",
    "/shell zsh",
    "/shell sh",
    "/resume",
    "/tasks",
    "/agents",
    "/background ",
    "/jobs",
    "/plan ",
    "/todo ",
    "/team ",
    "/teams",
    "/budget",
    "/cost",
    "/continue",
    "/diff",
    "/events",
    "/git",
    "/review ",
    "/worktree",
    "/skills",
    "/mcp",
    "/hooks",
    "/undo ",
    "/remote",
    "/btw ",
    "/model",
    "/effort",
    "/new",
    "/clear",
    "/permissions",
    "@tab ",
    "@file ",
    "@folder ",
    "@git ",
    "@screen ",
    "@selection ",
    "@last ",
];

#[derive(Default)]
pub(super) struct Suggestions {
    open: bool,
    selected: Option<usize>,
}

fn choices(panel: &Panel) -> Vec<Choice> {
    if let Some(rows) = panel.project.as_ref().and_then(|p| p.paths.choices()) {
        return rows;
    }
    matches_for(&panel.question)
        .into_iter()
        .map(Choice::Prompt)
        .collect()
}

fn cursor_at(ctx: &Context, editor: Id) -> Option<usize> {
    let state = TextEdit::load_state(ctx, editor)?;
    let range = state.cursor.char_range()?;
    (range.primary.index == range.secondary.index).then_some(range.primary.index)
}

fn matches_for(draft: &str) -> Vec<&'static str> {
    if draft.contains('\n') {
        return Vec::new();
    }
    let query = draft.trim().to_lowercase();
    PROMPTS
        .iter()
        .copied()
        .filter(|s| {
            let prompt = s.to_lowercase();
            prompt != query && query.split_whitespace().all(|word| prompt.contains(word))
        })
        .collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub(crate) enum Action {
    Hide,
    Chat(u64),
    ShowTmux(u64),
    StopChat(u64),
    JobChat(u64, usize),
    Job(jobs::Control),
    ToolOutput(u64, bool),
    Browse(sessions::Control),
    StopDelegate(u64, u64),
    Link(bool),
    SteerProject,
    ResumeQueue,
    Jump(u64, usize),
    CloseChat(u64),
    RenameChat(u64),
    Blur,
    Submit,
    ShareOnce,
    Grant(mcp::Grant),
    WithoutScreen,
    Insert,
    Run,
    Choose(usize),
    Cancel,
    Rewind,
    ResumeRewind,
    Worktree(worktrees::Control),
    Extension(extensions::Control),
    ReviewFile(usize, bool, Option<usize>),
    ReviewRemote(usize, bool),
    ApprovePlan,
    CheckStep,
}

impl App {
    pub(crate) fn rook_navigation(&self, key: &KeyEvent) -> bool {
        let ctrl_shift = ModifiersState::CONTROL | ModifiersState::SHIFT;
        (self.modifiers == ctrl_shift
            && matches!(
                key.physical_key,
                winit::keyboard::PhysicalKey::Code(
                    KeyCode::ArrowLeft | KeyCode::ArrowRight | KeyCode::KeyT | KeyCode::Tab
                )
            ))
            || (self.modifiers == ModifiersState::CONTROL && key.physical_key == KeyCode::Tab)
            || self.mac_global(key)
    }

    pub(crate) fn focus_rook_panel(&mut self) {
        self.suggestion_popup = None;
        self.capture_rook_selection();
        if let Some(p) = &mut self.rook {
            p.focused = true;
        }
    }
}

pub(super) fn color([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

fn prompt_title(s: &str) -> &str {
    match s.trim() {
        "/ssh" => "Проекты SSH",
        "/agents" => "Обзор задач и агентов",
        "/project" => "Локальная папка",
        "/review" => "Ревью вложений · только чтение",
        "/git" => "Индекс и рабочий каталог Git",
        "/worktree" => "Рабочие каталоги Git",
        "/skills" => "Навыки Rook",
        "/mcp" => "Серверы MCP",
        "/hooks" => "Хуки Rook",
        "/terminal" => "Активная панель",
        "/shell bash" => "Коды выхода Bash",
        "/shell zsh" => "Коды выхода Zsh",
        "/shell sh" => "Код выхода в приглашении ash/dash без OSC",
        "/resume" => "История сессий",
        "/tasks" => "Действия агента",
        "/plan" => "Предложить план",
        "/teams" => "Сохранённые доски сессии",
        "/team" => "Разделить задачу между агентами",
        "/todo" => "Выполнить задачу со списком шагов",
        "/budget" => "Лимиты задачи",
        "/cost" => "Расход сессии",
        "/continue" => "Продолжить задачу",
        "/context" => "Контекст",
        "/permissions" => "Права доступа",
        "/background" => "Задача в rookd без подтверждений · без текста показать статус",
        "/jobs" => "Фоновые процессы",
        "/diff" => "Изменения файлов",
        "/events" => "История и восстановление",
        "/undo" => "Восстановить файлы",
        "/find" => "Поиск по чатам",
        "/fork" => "Создать ветку",
        "/compact" => "Сократить контекст",
        "/attach" => "Локальный файл по полному пути",
        "/memory" => "Память проекта",
        "/remember" => "Запомнить в проекте",
        "/forget" => "Удалить заметку по ID",
        "/clear" | "/new" => "Новый диалог",
        "/remote" => "Ссылка на чат для браузера",
        "/btw" => "Отдельный вопрос",
        "/model" => "Модели",
        "/effort" => "Уровень рассуждения",
        "/help" => "Справка",
        "/logs" => "Анализ истории терминала",
        "/logs file" => "Локальный файл · путь и вопрос",
        "/logs ssh" => "Файл по SSH · хост, путь и вопрос",
        "/tab" => "Поиск вкладок",
        "@tab" => "Экран вкладки по номеру",
        "@screen" => "Видимая область",
        "@last" => "Вывод последней команды",
        "@selection" => "Выделенный текст",
        "@file" => "Файл проекта",
        "@folder" => "Каталог проекта",
        "@git" => "Изменения Git",
        _ => "",
    }
}
fn activity_log(ui: &mut Ui, activity: &Activity, live: bool, accent: Color32) {
    let Some(start) = activity.started else {
        return;
    };
    let Some((_, last)) = activity.entries.last() else {
        return;
    };
    let elapsed = start.elapsed().as_secs();
    let entries = |ui: &mut Ui| {
        ui.spacing_mut().item_spacing.y = 3.;
        for (at, label) in &activity.entries[..activity.entries.len() - usize::from(live)] {
            ui.horizontal(|ui| {
                ui.label(
                    RichText::new(format!("{:02}:{:02}", at / 60, at % 60))
                        .monospace()
                        .size(12.)
                        .color(accent),
                );
                ui.add(
                    Label::new(
                        RichText::new(*label)
                            .size(12.)
                            .color(ui.visuals().text_color().gamma_multiply(0.82)),
                    )
                    .wrap(),
                );
            });
        }
    };
    if live {
        ui.horizontal(|ui| {
            ui.add(egui::Spinner::new().size(13.).color(accent));
            ui.label(
                RichText::new(format!("{:02}:{:02}", elapsed / 60, elapsed % 60))
                    .monospace()
                    .size(12.)
                    .color(accent),
            );
            ui.add(Label::new(RichText::new(*last).size(13.)).wrap());
        });
        if elapsed >= 30 {
            ui.weak("Ожидание продолжается. Esc остановит запрос.");
        }
        ui.ctx().request_repaint_after(Duration::from_millis(500));
    }
    if !live || activity.entries.len() > 1 {
        let title = if live {
            "Ход работы"
        } else {
            activity
                .entries
                .iter()
                .rev()
                .map(|(_, s)| *s)
                .find(|s| s.contains('_') || s.starts_with("check-command"))
                .map(|s| s.split_once(" · ").map_or(s, |(name, _)| name))
                .unwrap_or("Ход работы")
        };
        egui::CollapsingHeader::new(
            RichText::new(title)
                .size(12.)
                .color(ui.visuals().text_color().gamma_multiply(0.82)),
        )
        .default_open(live)
        .id_salt(("rook-activity", start, live))
        .show(ui, entries);
    }
}

fn exchange(
    cache: &mut egui_commonmark::CommonMarkCache,
    ui: &mut Ui,
    question: &str,
    answer: &str,
    command: bool,
    accent: Color32,
    state: (&Activity, bool),
) -> Option<Rect> {
    if !question.is_empty() {
        ui.with_layout(egui::Layout::top_down(egui::Align::Max), |ui| {
            egui::Frame::none()
                .fill(accent.gamma_multiply(0.13))
                .rounding(9.)
                .inner_margin(9.)
                .show(ui, |ui| {
                    ui.set_max_width(ui.available_width() * 0.9);
                    ui.add(
                        Label::new(RichText::new(question).size(14.))
                            .wrap()
                            .selectable(true),
                    );
                });
        });
    }
    activity_log(ui, state.0, state.1, accent);
    if answer.is_empty() {
        return None;
    }
    ui.horizontal(|ui| {
        ui.label(RichText::new("Rook").strong().color(accent));
        let icon = ui
            .add_sized([22., 18.], Button::new("").frame(false))
            .on_hover_text("Копировать ответ");
        let center = icon.rect.center();
        let ink = if icon.hovered() {
            accent
        } else {
            ui.visuals().weak_text_color()
        };
        for delta in [-1.5, 1.5] {
            let rect = Rect::from_center_size(center + vec2(delta, delta), vec2(8., 9.));
            ui.painter().rect(
                rect,
                2.,
                color(palette::default_bg()),
                egui::Stroke::new(1.0_f32, ink),
            );
        }
        if icon.clicked() {
            ui.ctx().copy_text(answer.to_owned());
        }
    });
    if !command {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 4.;
            ui.style_mut().interaction.selectable_labels = true;
            ui.style_mut()
                .text_styles
                .insert(egui::TextStyle::Body, egui::FontId::proportional(14.));
            egui_commonmark::CommonMarkViewer::new()
                .default_width(Some(ui.available_width() as usize))
                .show(ui, cache, answer);
        });
        return None;
    }
    let text = RichText::new(answer).monospace().color(accent);
    Some(ui.add(Label::new(text).wrap().selectable(true)).rect)
}

// Escape clears egui focus at frame start. Let the previous editor handle
// that key before the chat-level shortcut gets a chance to stop a task.
pub(super) fn owns_keys(ui: &Ui, id: Id) -> bool {
    let escape = ui.input(|i| i.key_pressed(Key::Escape));
    ui.memory(|m| m.has_focus(id) || (escape && m.had_focus_last_frame(id)))
}

// egui's consume_key allows extra Shift / Alt. These editors must keep
// Shift+Enter for newlines and must never submit on a repeated key event.
pub(super) fn plain_enter(ui: &Ui) -> bool {
    ui.input_mut(|input| {
        let mut submit = false;
        input.events.retain(|event| {
            if let egui::Event::Key {
                key: Key::Enter,
                pressed: true,
                modifiers,
                repeat,
                ..
            } = event
            {
                if modifiers.is_none() {
                    submit |= !*repeat;
                    return false;
                }
            }
            true
        });
        submit
    })
}
fn attachment_strip(ui: &mut Ui, draft: &mut attachments::Draft) {
    if draft.loading() {
        ui.ctx().request_repaint_after(Duration::from_millis(80));
    }
    let mut remove = None;
    ScrollArea::horizontal().id_salt("files").show(ui, |ui| {
        ui.horizontal_centered(|ui| {
            if let Some(error) = draft.error.clone() {
                if ui.small_button("×").clicked() {
                    draft.error = None;
                }
                ui.colored_label(Color32::LIGHT_RED, error);
            }
            if draft.loading() {
                ui.spinner();
            }
            for (index, file) in draft.files.iter_mut().enumerate() {
                if let Some(thumb) = file.preview.take() {
                    file.texture = Some(ui.ctx().load_texture(
                        "attachment",
                        thumb,
                        Default::default(),
                    ));
                }
                if let Some(tex) = &file.texture {
                    ui.add(egui::Image::new(tex).max_size(vec2(32., 26.)))
                        .on_hover_ui(|ui| {
                            ui.image(tex);
                        });
                }
                let name = if file.name.chars().count() > 18 {
                    format!("{}…", file.name.chars().take(17).collect::<String>())
                } else {
                    file.name.clone()
                };
                let hint = format!("Вложение · {}\n{}", file.name, file.detail);
                if let Some(text) = file.text() {
                    ui.push_id(index, |ui| {
                        ui.menu_button(RichText::new(name).small(), |ui| {
                            ui.set_width(300.);
                            ui.strong(&file.name);
                            ui.weak(&file.detail);
                            ui.separator();
                            ScrollArea::both().max_height(240.).show(ui, |ui| {
                                ui.add(
                                    Label::new(RichText::new(text).monospace())
                                        .extend()
                                        .selectable(true),
                                );
                            });
                        })
                        .response
                        .on_hover_text(format!("{hint}\nНажмите для просмотра снимка"));
                    });
                } else {
                    ui.label(RichText::new(name).small()).on_hover_text(hint);
                }
                if ui
                    .small_button("×")
                    .on_hover_text("Убрать вложение")
                    .clicked()
                {
                    remove = Some(index);
                }
                ui.separator();
            }
        });
    });
    if let Some(i) = remove {
        draft.files.remove(i);
    }
}

fn diff_view(
    ui: &mut Ui,
    report: &serde_json::Value,
    accent: Color32,
    muted: Color32,
    editable: bool,
    action: &mut Option<Action>,
) {
    let Some(files) = report["files"].as_array() else {
        return;
    };
    let commands = report["written_by_commands"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or_default();
    ui.colored_label(
        muted,
        format!(
            "По снимкам · {}   Командами · {}",
            files.len(),
            commands.len()
        ),
    );
    if files.is_empty() && commands.is_empty() {
        ui.weak("Нет изменений");
    }
    for (index, file) in files.iter().enumerate() {
        let path = file["path"].as_str().unwrap_or_default();
        let status = file["status"].as_str().unwrap_or_default();
        let label = match status {
            "accepted" => "Принято",
            "rejected" => "Отменено",
            "unavailable" => "Недоступно",
            "conflict" => "Конфликт",
            _ => match file["change"].as_str() {
                Some("added") => "Новый",
                Some("removed") => "Удалён",
                _ => "Изменён",
            },
        };
        egui::CollapsingHeader::new(format!(
            "{label} · {path}  +{} −{}",
            file["lines_added"].as_u64().unwrap_or(0), file["lines_removed"].as_u64().unwrap_or(0)
        ))
        .id_salt(("diff", path))
        .show(ui, |ui| {
            match status{
                "conflict"=>{ui.colored_label(Color32::LIGHT_RED,"После записи изменилось содержимое файла или права доступа. Откат отключён.");},
                "rejected"=>{ui.weak("Восстановлено состояние до правки.");return;},
                "unverified"=>{ui.weak("Нет подтверждённой версии после записи. Доступен только просмотр.");},
                "unavailable"=>{ui.weak("Файл недоступен или превышает 256 КиБ.");return;},
                _=>{}
            }
            if editable && status=="pending" && file["token"].is_string(){
                ui.horizontal_wrapped(|ui|{
                    if ui.small_button("Принять").on_hover_text("Оставить текущую версию без добавления в Git").clicked(){
                        *action=Some(Action::ReviewFile(index,true,None));
                    }
                    ui.menu_button("Отклонить…",|ui|{
                        ui.set_max_width(240.);
                        ui.label(path);
                        let confirm=match file["change"].as_str(){
                            Some("added")=>"Удалить созданный файл",
                            Some("removed")=>"Вернуть удалённый файл",
                            _=>"Вернуть прежнюю версию",
                        };
                        if ui.button(confirm).clicked(){
                            *action=Some(Action::ReviewFile(index,false,None));ui.close_menu();
                        }
                    });
                });
            }
            let Some(diff) = file["diff"].as_str() else {
                ui.colored_label(muted, "Нет текстового сравнения");
                return;
            };
            if ui.small_button("Копировать diff").clicked() {
                ui.ctx().copy_text(diff.to_string());
            }
            let can_split = editable && status=="pending" && file["token"].is_string()
                && file["change"]=="modified" && diff.lines().filter(|l|l.starts_with("@@ ")).take(2).count()==2;
            let mut hunk=0;
            let id=ui.make_persistent_id(("diff-lines",path,file["token"].as_str()));
            let limit=ui.data(|d| d.get_temp::<usize>(id)).unwrap_or(400);
            let mut lines = diff.lines();
            for line in lines.by_ref().take(limit) {
                if can_split && line.starts_with("@@ ") {
                    ui.push_id((id,hunk), |ui| {
                        ui.menu_button(format!("Отклонить фрагмент {}…",hunk+1), |ui| {
                            ui.set_max_width(240.);
                            ui.label(path);
                            if ui.button("Отменить только этот фрагмент").clicked(){
                                *action=Some(Action::ReviewFile(index,false,Some(hunk)));
                                ui.close_menu();
                            }
                        });
                    });
                    hunk+=1;
                }
                let color = match line.as_bytes().first() {
                    Some(b'+') => accent,
                    Some(b'-') => Color32::LIGHT_RED,
                    Some(b'@') => Color32::LIGHT_BLUE,
                    _ => muted,
                };
                ui.add(Label::new(RichText::new(line).monospace().color(color)).wrap());
            }
            if lines.next().is_some() && ui.small_button("Показать ещё строки").clicked() {
                ui.data_mut(|d| d.insert_temp(id,limit+400));
            }
        });
    }
    if !commands.is_empty() {
        ui.collapsing(
            "Без снимков · откат недоступен",
            |ui| {
                for path in commands {
                    ui.monospace(path.as_str().unwrap_or_default());
                }
            },
        );
    }
    if report["watched"] == false {
        ui.colored_label(
            muted,
            "Часть изменений от команд могла остаться вне списка.",
        );
    }
}

fn agent_view(
    ui: &mut Ui,
    p: &mut project::Project,
    accent: Color32,
    muted: Color32,
    action: &mut Option<Action>,
) {
    let mut stop = None;
    let mut send = None;
    let active = p.agents.iter().filter(|a| a.active()).count();
    let done = p.agents.iter().filter(|a| a.state == "end_turn").count();
    ui.horizontal_wrapped(|ui| {
        ui.strong("Агенты");
        ui.colored_label(
            muted,
            format!("В работе {active} · Готово {done}/{}", p.agents.len()),
        );
    });
    let mut indices = std::collections::HashMap::new();
    for (i, agent) in p.agents.iter_mut().enumerate() {
        let parent = indices.get(&agent.parent).copied();
        indices.insert(agent.id.clone(), i);
        let id = i + 1;
        let tint = match agent.state.as_str() {
            "error" => Color32::LIGHT_RED,
            "requires_action" => Color32::from_rgb(240, 175, 97),
            "end_turn" | "running" => accent,
            _ => muted,
        };
        let short = if agent.title.chars().count() > 26 {
            format!("{}…", agent.title.chars().take(25).collect::<String>())
        } else {
            agent.title.clone()
        };
        let number = parent.map_or_else(|| format!("#{id}"), |n| format!("#{} → #{id}", n + 1));
        ui.push_id(agent.key, |ui|{
            ui.horizontal_wrapped(|ui|{
                ui.label(RichText::new(&number).small().color(muted));
                if agent.active() && !agent.stopping {ui.add(egui::Spinner::new().size(11.).color(tint));}
                ui.colored_label(tint,agent.label());
                if agent.ready() && ui.small_button(if agent.composing{"Свернуть"}else{"Уточнить"}).clicked(){
                    agent.composing = !agent.composing;
                    if agent.composing {ui.memory_mut(|m|m.request_focus(agent.editor_id()));}
                }
                if agent.can_stop && !agent.stopping && agent.active(){
                    ui.menu_button("Стоп",|ui|{
                        ui.set_max_width(235.);
                        ui.label("Уже выполненные действия сохранятся. Запущенные процессы могут продолжить работу.");
                        if ui.button(format!("Остановить агента #{id}")).clicked(){stop=Some(agent.id.clone());ui.close_menu();}
                    });
                }
            });
            if agent.composing && agent.ready(){
                let field=agent.editor_id();
                let focused=owns_keys(ui,field);
                let enter=focused && plain_enter(ui);
                if focused && ui.input_mut(|i|i.consume_key(egui::Modifiers::NONE,Key::Escape)){
                    agent.composing=false;
                }
                ui.add(egui::TextEdit::multiline(&mut agent.draft).id(field).hint_text(format!("Уточнение агенту #{id}")).desired_rows(2).desired_width(f32::INFINITY).char_limit(4096));
                let valid=!agent.draft.trim().is_empty() && agent.draft.trim().len()<=4096;
                if agent.draft.trim().len()>4096{ui.weak("До 4096 байт");}
                if ui.add_enabled(valid,egui::Button::new("Отправить уточнение")).clicked() || (enter && valid){send=Some(agent.id.clone());}
            }
            if !agent.sent.is_empty(){
                let n=agent.sent.len();
                ui.weak(if agent.received==n{"Уточнение принято в контекст"}else if !agent.active(){"Получение не подтверждено"}else if agent.queued==n{"В очереди до следующего шага"}else{"Отправляю уточнение…"});
            }
            egui::CollapsingHeader::new(if short.is_empty(){"Поручение".to_string()}else{short})
            .id_salt("detail").show(ui,|ui|{
                ui.add(Label::new(&agent.assignment).wrap().selectable(true));
                for (i,text) in agent.sent.iter().enumerate(){
                    let state=if i<agent.received{"Принято"}else{"Без подтверждения"};
                    ui.weak(format!("Вы · {state}"));
                    ui.add(Label::new(text).wrap().selectable(true));
                }
                if !agent.active() && !agent.draft.is_empty(){
                    ui.weak("Неотправленный черновик");
                    ui.add(Label::new(&agent.draft).wrap().selectable(true));
                }
                if let Some((used,total))=agent.usage{ui.weak(format!("Контекст {used} / {total}"));}
                for call in &agent.calls{
                    call.view(ui, agent.active(), true,accent, muted,action);
                }
                if !agent.output.is_empty(){
                    ui.horizontal(|ui|{
                        ui.strong("Ответ");
                        if ui.small_button("Копировать").clicked(){ui.ctx().copy_text(agent.output.clone());}
                    });
                    ui.add(Label::new(&agent.output).wrap().selectable(true));
                }
            });
        });
    }
    if let Some(id) = send {
        p.message_agent(&id);
    }
    if let Some(id) = stop {
        p.stop_agent(&id);
    }
}

fn remote_review_view(
    ui: &mut Ui,
    report: &serde_json::Value,
    policy: Policy,
    action: &mut Option<Action>,
) {
    let Some(rows) = report["receipts"].as_array() else {
        return;
    };
    if rows.is_empty() {
        ui.weak("В этой сессии ещё нет снимков SSH-проекта.");
        return;
    }
    ui.weak("Снимки текущей сессии · перед откатом проверьте состояние на сервере.");
    for (index, row) in rows.iter().enumerate().rev() {
        let id = row["call"].as_str().unwrap_or_default();
        let kind = row["kind"].as_str().unwrap_or_default();
        let operation = match kind {
            "run" => "Команда",
            "edit" => "Правка",
            "write" => "Запись",
            _ => kind,
        };
        let path = row["path"].as_str().unwrap_or_default();
        let status = match row["status"].as_str() {
            Some("applied") => "Применено",
            Some("undone") => "Отменено",
            Some("failed") => "Ошибка",
            _ => "Нужна проверка",
        };
        egui::CollapsingHeader::new(format!("{operation} · {path} · {status}")).id_salt(("remote-review",id)).default_open(report["details"]["call"]==id).show(ui,|ui|{
            ui.monospace(id);
            if kind=="run"{ui.weak("Откат затрагивает файлы снимка каталога. Внешние эффекты команды сохранятся.");}
            if row["status"]=="undone"||row["status"]=="failed"{return;}
            if ui.button("Проверить на сервере").on_hover_text("Сравнить текущее состояние со снимком и загрузить доступный предпросмотр").clicked(){*action=Some(Action::ReviewRemote(index,false));}
            if report["details"]["call"]!=id{return;}
            let execution=&report["details"]["execution"];
            if execution.is_object(){
                if execution["timed_out"]==true{ui.weak("Истёк лимит времени");}else if execution["interrupted"]==true{ui.weak("Команда прервана");}
                else if let Some(code)=execution["code"].as_i64(){ui.strong(format!("Код выхода · {code}"));}
                else{ui.weak("Код выхода неизвестен");}
                for stream in ["stdout","stderr"]{
                    if let Some(value)=execution[stream].as_str().filter(|v|!v.is_empty()){
                        egui::CollapsingHeader::new(stream).id_salt((id,stream)).show(ui,|ui|{
                            ScrollArea::vertical().id_salt((id,stream,"log")).max_height(160.).show(ui,|ui|{
                                ui.add(Label::new(RichText::new(value).monospace()).wrap());
                            });
                        });
                    }
                }
                if execution["truncated"]==true{ui.weak("Вывод сокращён");}
                if execution["quiet"]!=true{ui.weak("Завершение не подтверждено · откройте /jobs");return;}
            }
            if let Some(preview)=report["details"]["preview"].as_str(){
                if preview.is_empty(){ui.weak("Нет текстовых изменений");}
                else{
                    ui.strong(if kind=="run"{"Изменённые пути"}else{"Изменения операции"});
                    ScrollArea::vertical().id_salt(("remote-preview",id)).max_height(225.).show(ui,|ui|{
                        for line in preview.lines(){
                            let color=match line.as_bytes().first(){
                                Some(b'+')=>Color32::LIGHT_GREEN,
                                Some(b'-')=>Color32::LIGHT_RED,
                                _=>ui.visuals().text_color(),
                            };
                            ui.add(Label::new(RichText::new(line).monospace().color(color)).wrap());
                        }
                    });
                }
            }else{ui.weak("Предпросмотр недоступен. Проверьте файлы перед откатом.");}
            if project::can_restore(report,row){
                ui.label("Текущее содержимое совпадает со снимком после операции.");
                if policy!=Policy::ReadOnly{
                    ui.menu_button("Откатить…",|ui|{
                        ui.set_max_width(265.);
                        ui.label(format!("Восстановить состояние до операции «{operation}»?\n{path}"));
                        ui.weak("Созданные файлы будут удалены.");
                        if ui.button("Подтвердить откат на сервере").clicked(){
                            *action=Some(Action::ReviewRemote(index,true));
                            ui.close_menu();
                        }
                    });
                }
            }else{
                ui.colored_label(Color32::LIGHT_RED,"Состояние изменилось или операция не завершена. Откат отключён.");
            }
        });
    }
}

fn jobs_view(
    ui: &mut Ui,
    m: &jobs::Monitor,
    policy: Policy,
    accent: Color32,
    muted: Color32,
    action: &mut Option<Action>,
) {
    use jobs::Control;
    ui.separator();
    ui.horizontal_wrapped(|ui| {
        let caption = if m.disconnected {
            "Нет связи с процессами".into()
        } else {
            format!("Фоновые процессы · {}/{}", m.running(), m.rows().len())
        };
        if ui
            .button(format!("{} {caption}", if m.collapsed { "›" } else { "⌄" }))
            .clicked()
        {
            *action = Some(Action::Job(Control::Toggle));
        }
        if ui
            .add_enabled(m.stopping.is_none(), Button::new("Обновить").small())
            .clicked()
        {
            *action = Some(Action::Job(Control::Refresh));
        }
    });
    if !m.notice.is_empty() {
        ui.colored_label(muted, &m.notice);
    }
    if m.collapsed {
        return;
    }
    for (i, row) in m.rows().iter().enumerate().rev() {
        let id = row["id"].as_str().unwrap_or_default();
        let selected = m.selected.as_deref() == Some(id);
        let running = jobs::running(row);
        ui.push_id(id, |ui| {
            let label = row["label"].as_str().unwrap_or(id);
            if ui
                .add(
                    Button::new(RichText::new(clip(label, 80)).monospace())
                        .selected(selected)
                        .wrap(),
                )
                .on_hover_text(id)
                .clicked()
            {
                *action = Some(Action::Job(Control::Output(i)));
            }
            ui.horizontal_wrapped(|ui| {
                if running && m.disconnected {
                    ui.weak("Состояние неизвестно");
                } else if running {
                    if m.stopping.as_deref() == Some(id) {
                        ui.weak("Останавливаю…");
                    } else {
                        ui.colored_label(accent, "Работает");
                        if let Some(n) = row["elapsed"].as_u64() {
                            ui.weak(format!(
                                "{} с · {} Б",
                                n,
                                row["output_bytes"].as_u64().unwrap_or(0)
                            ));
                        }
                        if let Some(n) = row["quiet_for_secs"].as_u64() {
                            ui.weak(format!("Без вывода · {n} с"));
                        }
                        if policy != Policy::ReadOnly && m.stopping.is_none() {
                            ui.menu_button("Стоп", |ui| {
                                ui.set_max_width(240.);
                                ui.monospace(label);
                                if ui.button("Остановить процесс").clicked() {
                                    *action = Some(Action::Job(Control::Stop(i)));
                                    ui.close_menu();
                                }
                            });
                        }
                    }
                } else if row["timed_out"] == true {
                    ui.colored_label(Color32::LIGHT_RED, "Истёк лимит времени");
                } else if row["interrupted"] == true {
                    ui.colored_label(Color32::LIGHT_RED, "Прерван");
                } else if row["exit_code"].is_null() {
                    ui.weak("Результат не подтверждён · проверьте /diff");
                } else {
                    let code = row["exit_code"].as_i64().unwrap_or(-1);
                    ui.colored_label(
                        if code == 0 { muted } else { Color32::LIGHT_RED },
                        if code < 0 {
                            "Прерван".into()
                        } else {
                            format!("Код выхода · {code}")
                        },
                    );
                }
                if ui
                    .small_button(if selected {
                        "Скрыть"
                    } else {
                        "Вывод"
                    })
                    .clicked()
                {
                    *action = Some(Action::Job(Control::Output(i)));
                }
            });
            if selected && m.report["detail"]["id"] == id {
                let detail = &m.report["detail"];
                let output = detail["output"].as_str().unwrap_or_default();
                if detail["truncated"] == true {
                    ui.weak("Показана часть вывода");
                }
                if output.is_empty() {
                    ui.weak("Нет вывода");
                } else {
                    ScrollArea::vertical()
                        .id_salt("job-log")
                        .max_height(180.)
                        .stick_to_bottom(true)
                        .show(ui, |ui| {
                            ui.add(
                                Label::new(RichText::new(output).monospace())
                                    .wrap()
                                    .selectable(true),
                            );
                        });
                    if ui.small_button("Копировать вывод").clicked() {
                        ui.ctx().copy_text(output.into());
                    }
                }
            }
        });
    }
    if let Some(count) = m.report["omitted"].as_u64().filter(|n| *n > 0) {
        ui.weak(format!("Ещё процессов · {count}"));
    }
}

fn tool_list(
    ui: &mut Ui,
    calls: &[tool_activity::Call],
    live: bool,
    linked: bool,
    expanded: Option<bool>,
    colors: (Color32, Color32),
    action: &mut Option<Action>,
) {
    let (accent, muted) = colors;
    if !calls.is_empty() {
        if let Some(list) = checklist::List::latest(calls) {
            list.view(ui, calls[0].widget, live, accent);
        }
        let failed = calls.iter().filter(|t| t.status == "failed").count();
        let done = failed + calls.iter().filter(|t| t.status == "completed").count();
        let mut heading = format!("Действия · {done}/{}", calls.len());
        let edits = calls.iter().filter(|t| t.changes.is_some()).count();
        if edits > 0 {
            heading.push_str(&format!(" · правок {edits}"));
        }
        if failed > 0 {
            heading.push_str(&format!(" · ошибок {failed}"));
        }
        egui::CollapsingHeader::new(heading)
            .id_salt(("activity", calls[0].widget, expanded.is_none()))
            .default_open(expanded.is_none())
            .open(expanded.filter(|v| *v))
            .show(ui, |ui| {
                for call in calls {
                    call.view(ui, live, linked, accent, muted, action);
                }
            });
    }
}

fn project_view(
    ui: &mut Ui,
    p: &mut project::Project,
    policy: Policy,
    accent: Color32,
    muted: Color32,
    quick: &mut Option<String>,
    action: &mut Option<Action>,
) {
    if let Some(report) = &p.report {
        if report["kind"] == "detached" {
            background::view(ui,report,p,quick);
        } else if report["kind"] == "teams" {
            team::directory(ui, report, p, accent, quick);
        } else if report["kind"] == "models" {
            let selected = report["selected"].as_str().unwrap_or("—");
            ui.colored_label(accent, selected);
            if let Some(names) = report["names"].as_array() {
                ui.weak("Уровень рассуждения · зависит от модели");
                ui.horizontal_wrapped(|ui| {
                    for level in acp::EFFORTS {
                        if ui
                            .add_enabled(
                                p.available(),
                                Button::new(level)
                                    .small()
                                    .selected(p.effort.as_deref() == Some(level)),
                            )
                            .clicked()
                        {
                            *quick = Some(format!("/effort {level}"));
                        }
                    }
                });
                ui.separator();
                ui.weak("Выбор сохранится только в этой сессии");
                egui::ScrollArea::vertical()
                    .id_salt("project_models")
                    .max_height(210.)
                    .show(ui, |ui| {
                        for name in names.iter().filter_map(|v| v.as_str()) {
                            let title = if report["default"] == name {
                                format!("{name} · по умолчанию")
                            } else {
                                name.to_owned()
                            };
                            if ui
                                .add_enabled(
                                    p.available() && selected != name,
                                    Button::new(title).wrap(),
                                )
                                .clicked()
                            {
                                *quick = Some(format!("/model {name}"));
                            }
                        }
                    });
            }
        } else if report["kind"] == "remote_review" {
            if ui.small_button("История SSH").clicked() {
                *quick = Some("/events".into());
            }
            if p.pending_rewind().is_some() {
                let saved = &report["rewind"];
                ui.group(|ui| {
                    ui.strong(format!("Прерванный откат SSH · до #{}", saved["seq"]));
                    ui.label(format!(
                        "Подтверждено {} из {} · без ответа {}",
                        saved["confirmed"], saved["total"], saved["unknown"]
                    ));
                    ui.weak("Сверьте состояние на сервере. Продолжение потребует подтверждения.");
                    if ui
                        .add_enabled(
                            p.available() && policy != Policy::ReadOnly,
                            egui::Button::new("Проверить и продолжить…"),
                        )
                        .clicked()
                    {
                        *action = Some(Action::ResumeRewind);
                    }
                });
            }
            remote_review_view(ui, report, policy, action);
        } else if report["kind"] == "diff" {
            diff_view(
                ui,
                report,
                accent,
                muted,
                policy != Policy::ReadOnly && p.remote.is_none() && p.worker.is_none(),
                action,
            );
        } else if let Some(notes) = report["notes"].as_array() {
            if report["enabled"] == false {
                ui.colored_label(
                    muted,
                    "Автоматическое использование памяти отключено в Rook",
                );
            }
            if notes.is_empty() {
                ui.colored_label(muted, "Заметок не найдено");
            }
            for note in notes {
                ui.group(|ui| {
                    ui.label(note["text"].as_str().unwrap_or_default());
                    let id = note["id"].as_str().unwrap_or_default();
                    ui.horizontal(|ui| {
                        ui.label(RichText::new(id).small().monospace().color(muted));
                        if policy == Policy::ReadOnly || p.worker.is_some() {
                            return;
                        }
                        ui.menu_button("Удалить", |ui| {
                            if ui.button("Удалить из памяти проекта").clicked()
                            {
                                *quick = Some(format!("/forget {id}"));
                                ui.close_menu();
                            }
                        });
                    });
                });
            }
            if report["more"] == true {
                ui.colored_label(muted, "Показаны 50 заметок · /memory текст для поиска");
            }
        } else if let (Some(live), Some(usable)) =
            (report["live"].as_u64(), report["usable"].as_u64())
        {
            ui.add(
                egui::ProgressBar::new(live as f32 / usable.max(1) as f32)
                    .fill(accent)
                    .text(format!("≈ {live} / {usable} токенов")),
            );
            ui.colored_label(
                muted,
                format!(
                    "Порог сжатия {} · Сжатий {}",
                    report["threshold"], report["count"]
                ),
            );
            if p.worker.is_none()
                && report.get("compacted").is_none()
                && ui.small_button("Сжать контекст").clicked()
            {
                *quick = Some("/compact".into());
            }
        }
    }
    if let Some(summary) = &p.summary {
        ui.collapsing("Сводка контекста", |ui| {
            ui.label(summary);
        });
    }
    let detached=p.report.as_ref().filter(|v| v["kind"]=="detached" && v["session"].as_str()==p.session.as_deref());
    if let Some(r)=detached.filter(|r|r["team"].is_string()){
        if let Some(board)=team::Board::parse(&r["board"]){
            ui.push_id(("background_board",r["run"].as_str()),|ui|{
                board.view(ui,0,r["liveBoard"]==true,&[],p.session.as_deref(),accent);
            });
        }
    } else if let Some(board) = team::Board::project(p) {
        board.view(
            ui,
            p.tasks.first().map_or(0, |t| t.widget),
            p.worker.is_some(),
            &p.agents,
            p.session.as_deref(),
            accent,
        );
    }
    if !p.agents.is_empty() {
        agent_view(ui, p, accent, muted, action);
    }
    tool_list(
        ui,
        &p.tasks,
        p.worker.is_some(),
        true,
        None,
        (accent, muted),
        action,
    );
    if !p.notice.is_empty() || p.usage.is_some() {
        ui.horizontal_wrapped(|ui| {
            if let Some(start) = p.started {
                ui.spinner();
                ui.colored_label(
                    muted,
                    format!("{} · {} с", p.notice, start.elapsed().as_secs()),
                )
                .on_hover_text(
                    "Одновременные запросы ограничены параметром parallel модели в Rook",
                );
                ui.ctx().request_repaint_after(Duration::from_secs(1));
            } else {
                ui.colored_label(muted, &p.notice);
            }
            if let Some((u, s)) = p.usage {
                if s > 0 {
                    ui.label(
                        RichText::new(format!("Контекст {:.0}%", 100. * u as f64 / s as f64))
                            .small()
                            .color(muted),
                    )
                    .on_hover_text(format!("{u} / {s}"));
                }
            }
        });
    }
    if let Some(text) = &p.steering.pending {
        ui.weak(if p.steering.queued {
            "Уточнение ждёт следующего шага"
        } else {
            "Отправляю уточнение…"
        });
        ui.add(Label::new(text).truncate()).on_hover_text(text);
    }
    queue::view(ui, p, policy, action);
    if let Some(v) = &mut p.extensions {
        extensions::view(ui, v, policy, quick, action);
    }
    if let Some(board) = &mut p.trees {
        worktrees::view(ui, board, policy, quick, action);
    }
    timeline::view(ui, p, policy, quick, action);
    if let Some(v) = p.permissions.front() {
        ui.separator();
        ui.strong("Требуется решение");
        let params = &v["params"];
        if let Some((i, agent)) = p
            .agents
            .iter()
            .enumerate()
            .find(|(_, a)| params["sessionId"] == a.id)
        {
            ui.colored_label(accent, format!("Агент #{} · {}", i + 1, agent.title));
        }
        let call = &params["toolCall"];
        ui.add(Label::new(call["title"].as_str().unwrap_or("Запрос Rook")).wrap());
        if let Some(parts) = call["content"].as_array() {
            for part in parts {
                if let Some(t) = part["content"]["text"].as_str() {
                    ui.add(
                        Label::new(RichText::new(t).monospace())
                            .wrap()
                            .selectable(true),
                    );
                }
            }
        }
        let mut response = None;
        ui.horizontal_wrapped(|ui| {
            if ui.button("Отклонить").clicked() {
                response = Some(None);
            }
            if let Some(opts) = params["options"].as_array() {
                for opt in opts.iter().filter(|o| o["kind"] == "allow_once") {
                    let Some(id) = opt["optionId"].as_str() else {
                        continue;
                    };
                    let label = if id == "once" {
                        "Разрешить один раз"
                    } else {
                        opt["name"].as_str().unwrap_or(id)
                    };
                    if ui
                        .button(RichText::new(label).color(accent))
                        .clicked_by(egui::PointerButton::Primary)
                    {
                        response = Some(Some(id.to_string()));
                    }
                }
            }
        });
        if let Some(reply) = response {
            p.answer(reply.as_deref());
        }
    }
}

impl Panel {
    fn policy_menu(
        &mut self,
        ui: &mut Ui,
        target: &str,
        selection: bool,
        accent: Color32,
        muted: Color32,
    ) {
        let local = self.project.as_ref().map(|p| p.label());
        let target = local.as_deref().unwrap_or(target);
        let width = ui.available_width();
        let auto = self.policy.auto();
        let title = if self.policy == Policy::Autonomous {
            "Auto"
        } else {
            self.policy.title()
        };
        let context = if self.controls.as_ref().is_some_and(|s| s.temporary) {
            " · Задача"
        } else if !self.share_screen {
            ""
        } else if selection {
            " · Текст"
        } else if self.share_errors && self.verify_output {
            " · Экран+"
        } else {
            " · Экран"
        };
        let tint = if auto {
            Color32::from_rgb(240, 166, 85)
        } else {
            accent
        };
        let menu = egui::ComboBox::from_id_salt("policy")
            .width(78.)
            .selected_text(RichText::new(format!("{title}{context}")).color(tint))
            .show_ui(ui, |ui| {
                ui.set_width((width - 38.).clamp(170., 245.));
                ui.add(
                    Label::new(
                        RichText::new(format!("Rook   ·   {target}"))
                            .small()
                            .color(muted),
                    )
                    .truncate(),
                )
                .on_hover_text(target);
                ui.separator();
                for policy in Policy::ALL {
                    let description = match policy {
                        Policy::ReadOnly => "Только ответы",
                        Policy::Assist => "Вставка или запуск по подтверждению",
                        Policy::Autonomous => "Автозапуск команд · прямой ввод по подтверждению",
                        Policy::Free => "Команды и произвольный ввод без подтверждения",
                    };
                    if ui
                        .selectable_label(self.policy == policy, policy.title())
                        .on_hover_text(description)
                        .clicked()
                    {
                        self.set_policy(policy);
                        self.focus_editor = true;
                    }
                }
                ui.separator();
                if self.project.is_some() {
                    if ui.button("Вернуться в терминал").clicked() {
                        let draft = std::mem::replace(&mut self.question, "/terminal".into());
                        self.local(None);
                        self.question = draft;
                        ui.close_menu();
                    }
                } else {
                    if ui
                        .button("Локальный проект…")
                        .on_hover_text("Укажите путь к папке на этом компьютере")
                        .clicked()
                    {
                        self.question = "/project ".into();
                        self.focus_editor = true;
                        ui.close_menu();
                    }
                    let screen = if selection {
                        "Приложить выделение"
                    } else {
                        "Приложить экран"
                    };
                    if ui
                        .checkbox(&mut self.share_screen, screen)
                        .on_hover_text("До 32 КБ текста получит модель")
                        .changed()
                    {
                        self.reset();
                        self.verify_output=self.share_screen && !selection;
                        self.share_errors = false;
                        self.focus_editor = true;
                    }
                    if self.share_screen && !selection {
                        if ui.checkbox(&mut self.verify_output,"Разбирать результат").on_hover_text("Rook получит обновлённый экран после команды и каждого шага в интерактивной программе.").changed() && self.controls.is_some() {
                            self.reset();
                        }
                    }else{self.verify_output=false;}
                    if self.verify_output {
                        ui.add_enabled(!self.busy() && self.proposal.is_none(),
                            egui::Checkbox::new(&mut self.share_errors, "Передавать ошибки из прокрутки"))
                            .on_hover_text("Для этого чата. При ненулевом коде выхода Rook получит до 8 строк с ошибками из вывода команды по меткам OSC или printf (до 4 КБ). Для чтения прокрутки tmux rterm откроет дополнительное SSH-подключение. Строки могут содержать секреты.");
                    } else {
                        self.share_errors = false;
                    }
                    ui.add_enabled(!self.busy() && self.proposal.is_none(),
                        egui::Checkbox::new(&mut self.report_status, "Код выхода · sh/bash/zsh"))
                        .on_hover_text("Для простых команд диагностики Rook добавит вывод меток через printf в той же строке. Метки видны в терминале и истории. Только для доверенной POSIX-оболочки в этом чате.");

                }
                if !self.history.is_empty() || !self.answer.is_empty() {
                    ui.separator();
                    if ui.button("Очистить историю").clicked() {
                        self.reset();
                        self.history.clear();
                        self.paused=None;self.interrupted.clear();
                        self.last_usage=Default::default();
                        if let Some(p) = &mut self.project {
                            *p=project::Project{cwd:p.cwd.clone(),remote:p.remote.clone(),..Default::default()};
                        }
                        ui.close_menu();
                    }
                }
            });
        if menu.response.clicked() || menu.inner.is_some() {
            self.suggestions = Suggestions::default();
        }
        menu.response.on_hover_text(format!(
            "{target}\n{}",
            if self.policy == Policy::Free {
                "Команды и произвольный ввод без подтверждения"
            } else if auto {
                "Автозапуск команд"
            } else if self.policy == Policy::Assist {
                "Вставка или запуск по подтверждению"
            } else {
                "Только ответы"
            }
        ));
    }

    pub(crate) fn widgets(
        &mut self,
        ctx: &Context,
        rect: Rect,
        target: &str,
        active: bool,
        selection: bool,
    ) -> Option<Action> {
        let mut action = None;
        let fg = color(palette::default_fg());
        let bg = color(palette::default_bg());
        let accent = color(palette::accent());
        let muted = fg.gamma_multiply(0.82);
        let border = fg.gamma_multiply(0.17);
        let mut ui = Ui::new(
            ctx.clone(),
            Id::new(("rook", self.chat_id)),
            UiBuilder::new().max_rect(rect.shrink(8.)),
        );
        ui.set_clip_rect(rect);
        let background = self.viewed_from.is_some() && self.project.is_none();
        let pinned = self.tmux_id.filter(|_| background).map(|id| format!("Панель tmux %{id}"));
        let target = pinned.as_deref().unwrap_or(target);
        let compact = rect.height() < 300.;
        let style = ui.style_mut();
        style.visuals.override_text_color = Some(fg);
        style.visuals.selection.bg_fill = accent.gamma_multiply(0.32);
        style.visuals.selection.stroke = egui::Stroke::new(1.5_f32, accent);
        style.visuals.widgets.hovered.bg_fill = fg.gamma_multiply(0.12);
        style.visuals.widgets.hovered.weak_bg_fill = fg.gamma_multiply(0.12);
        style.visuals.widgets.hovered.bg_stroke = egui::Stroke::NONE;
        style.visuals.widgets.inactive.weak_bg_fill = fg.gamma_multiply(0.055);
        style.visuals.widgets.inactive.bg_stroke = egui::Stroke::NONE;
        style.spacing.item_spacing = vec2(5., if compact { 4. } else { 8. });
        style.spacing.button_padding = vec2(8., 5.);
        let editor = Id::new((
            "rook-editor",
            *self.editor_id.get_or_insert_with(chats::next_id),
        ));
        if self.overview.is_some() {
            ui.memory_mut(|m| m.surrender_focus(editor));
            self.suggestions = Suggestions::default();
            self.review_visible = false;
            return self.overview_view(&mut ui, active, accent);
        }
        if let Some(viewer) = &mut self.inspector {
            ui.memory_mut(|m| m.surrender_focus(editor));
            self.review_visible = false;
            if viewer.show(&mut ui, active, accent) {
                self.inspector = None;
                self.focus_editor = true;
                ui.ctx().request_repaint();
            }
            return None;
        }
        if self.project.as_ref().is_some_and(|p| p.browser.is_some()) {
            ui.memory_mut(|m| m.surrender_focus(editor));
            return self.session_view(&mut ui, active, accent);
        }
        if let Some(p) = self.project.as_mut() {
            if let Some(viewer) = &mut p.viewer {
                ui.memory_mut(|m| m.surrender_focus(editor));
                if viewer.show(&mut ui, active, accent) {
                    p.viewer = None;
                    self.focus_editor = true;
                    ui.ctx().request_repaint();
                }
                return None;
            }
        }
        let mut jump = false;
        let mut scroll_hint = false;
        let mut completion = None;
        let old_cursor = cursor_at(ctx, editor);
        if let Some(p) = &mut self.project {
            if !self.suggestions.open {
                p.paths.close();
            }
            p.paths.poll();
            if p.paths.loading() {
                ctx.request_repaint_after(std::time::Duration::from_millis(60));
            }
        }
        let choosing_path = self.project.as_ref().is_some_and(|p| p.paths.active());
        let options = if self.suggestions.open || self.question.is_empty() {
            choices(self)
        } else {
            Vec::new()
        };
        let menu_open = ui.memory(|m| m.any_popup_open());
        let editing_child = self.project.as_ref().is_some_and(|p| {
            p.agents
                .iter()
                .any(|a| a.composing && a.ready() && owns_keys(&ui, a.editor_id()))
        });
        let editing_name = self.project.as_ref().is_some_and(|p| p.form_focus(&ui))
            || editing_child
            || self.project.as_ref().is_some_and(|p| p.queue_focus(&ui))
            || self
                .project
                .as_ref()
                .and_then(|p| p.trees.as_ref())
                .is_some_and(|b| owns_keys(&ui, b.name_id()));
        let editing_steps = self.planned.as_ref().is_some_and(|p| p.editing);
        if active
            && !menu_open
            && !editing_name
            && !editing_steps
            && self.hits.is_empty()
            && self.recall.is_none()
        {
            let up = self.question.is_empty() && !self.suggestions.open;
            if recall::requested(&ui, up) {
                self.open_recall();
            }
        }
        if self.recall.is_some() {
            self.recall_view(&mut ui, active, editor, accent);
            return None;
        }
        if !active
            || editing_name
            || editing_steps
            || options.is_empty()
            || menu_open
            || self.job.is_some()
            || self.proposal.is_some()
            || !self.hits.is_empty()
        {
            self.suggestions = Suggestions::default();
        }
        if active && !editing_steps && !editing_name {
            if self.focus_editor
                || ctx.input(|i| {
                    i.events.iter().any(|e| {
                        matches!(
                            e,
                            egui::Event::Text(_) | egui::Event::Paste(_) | egui::Event::Ime(_)
                        )
                    })
                })
            {
                ui.memory_mut(|m| m.request_focus(editor));
                self.focus_editor = false;
            }
            ui.input_mut(|input| {
                input.events.retain(|e| {
                    let egui::Event::Key {
                        key,
                        pressed: true,
                        modifiers,
                        repeat,
                        ..
                    } = e
                    else {
                        return true;
                    };
                    if menu_open {
                        return true;
                    }
                    match key {
                        Key::Escape if self.suggestions.open => {
                            self.suggestions = Suggestions::default();
                        }
                        Key::ArrowDown | Key::ArrowUp
                            if modifiers.is_none()
                                && (self.suggestions.open
                                    || (self.question.is_empty() && *key == Key::ArrowDown))
                                && options.iter().any(|o| !matches!(o, Choice::Status(_)))
                                && self.hits.is_empty()
                                && (!self.busy() || choosing_path) =>
                        {
                            let last = options
                                .iter()
                                .rposition(|o| !matches!(o, Choice::Status(_)))
                                .unwrap();
                            self.suggestions.open = true;
                            self.suggestions.selected =
                                Some(match (self.suggestions.selected, *key) {
                                    (Some(n), Key::ArrowUp) => n.saturating_sub(1),
                                    (Some(n), _) => (n + 1).min(last),
                                    (None, Key::ArrowUp) => last,
                                    _ => 0,
                                });
                            scroll_hint = true;
                        }
                        Key::Tab | Key::Enter
                            if modifiers.is_none()
                                && self.suggestions.open
                                && (*key == Key::Tab || self.suggestions.selected.is_some()) =>
                        {
                            if !repeat {
                                completion =
                                    options.get(self.suggestions.selected.unwrap_or(0)).cloned();
                            }
                        }
                        Key::Enter if !modifiers.shift => {
                            if !repeat {
                                if *modifiers == egui::Modifiers::ALT
                                    && self
                                        .project
                                        .as_ref()
                                        .is_some_and(|p| p.can_steer(&self.question))
                                {
                                    action = Some(Action::SteerProject);
                                } else if modifiers.ctrl
                                    && !background
                                    && self.interaction.is_none()
                                    && self.question.trim().is_empty()
                                    && interactive::launch_vim(&self.sent).is_none()
                                    && self.review_visible
                                    && self.proposal.is_some()
                                {
                                    action = Some(Action::Insert);
                                } else if modifiers.is_none() {
                                    action = Some(Action::Submit);
                                }
                            }
                        }
                        Key::Escape if *repeat => {}
                        Key::Escape if self.project.as_ref().is_some_and(|p| p.cost.is_some()) => {
                            self.project.as_mut().unwrap().cost = None;
                            self.focus_editor = true;
                        }
                        Key::Escape if self.project.as_ref().is_some_and(|p| p.aside.is_some()) => {
                            self.project.as_mut().unwrap().aside = None;
                            self.focus_editor = true;
                        }
                        Key::Escape => {
                            action = Some(
                                if self.busy()
                                    || self.offer_screen
                                    || self.proposal.is_some()
                                    || !self.hits.is_empty()
                                {
                                    Action::Cancel
                                } else {
                                    Action::Blur
                                },
                            )
                        }
                        Key::U if modifiers.ctrl => {
                            self.question.clear();
                            if !self.busy() && self.planned.is_none() {
                                self.reset();
                            }
                        }
                        Key::ArrowUp | Key::ArrowDown if !self.hits.is_empty() => {
                            self.selected = self
                                .selected
                                .saturating_add_signed(if *key == Key::ArrowUp { -1 } else { 1 })
                                .min(self.hits.len() - 1);
                            jump = true;
                        }
                        _ => return true,
                    }
                    false
                })
            });
        } else {
            ui.memory_mut(|m| m.surrender_focus(editor));
        }

        let width = ui.available_width();
        if self.visible || !self.chat_tabs.is_empty() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 2.;
                let overview=self.chat_tabs.len()>1 || self.busy() || self.project.as_ref().is_some_and(|p|!p.agents.is_empty() || p.jobs.visible());
                let running = self.chat_tabs.iter().filter(|tab| tab.busy || tab.processes > 0).count();
                let caption = if running > 0 { format!("Задачи {running}") } else { "Задачи".into() };
                let overview_width = if overview {
                    ui.painter().layout_no_wrap(caption.clone(), egui::TextStyle::Button.resolve(ui.style()), fg).size().x
                        + 2. * ui.spacing().button_padding.x + 2.
                } else { 0. };
                let available = (width - 28. - overview_width).max(1.);
                let tab_width = (available / self.chat_tabs.len().max(1) as f32 - 2.).max(88.);
                ScrollArea::horizontal()
                    .id_salt("chats")
                    .max_width(available)
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            for tab in &self.chat_tabs {
                                let selected = tab.id == self.chat_id;
                                let indicator = if tab.pending { Some(status::warning(ui)) }
                                    else if tab.busy || tab.processes>0 || tab.unread {Some(accent)} else {None};
                                let inset = if indicator.is_some() {14.} else {0.};
                                let label = clip(&tab.label, 14);
                                let mut job = egui::text::LayoutJob::simple_singleline(
                                    label, egui::FontId::proportional(13.),
                                    if selected { fg } else { muted },
                                );
                                let budget = if selected && self.chat_tabs.len() == 2 {
                                    (available - 90.).max(tab_width)
                                } else { tab_width };
                                job.wrap.max_width = budget - 42. - inset;
                                job.wrap.max_rows = 1;
                                job.wrap.break_anywhere = true;
                                let text = ui.fonts(|f| f.layout_job(job));
                                let (rect, _) = ui.allocate_exact_size(
                                    vec2(text.size().x + 42. + inset, 26.),
                                    egui::Sense::hover(),
                                );
                                if selected && std::mem::take(&mut self.reveal_chat) {
                                    ui.scroll_to_rect(rect, None);
                                }
                                let mut title_rect = rect;
                                title_rect.max.x -= 24.;
                                let mut close_rect = rect;
                                close_rect.min.x = title_rect.right();
                                let title = ui
                                    .interact(
                                        title_rect,
                                        Id::new(("rook-title", tab.id)),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_text(format!(
                                        "{}\n{}\n{}\nДвойной щелчок для переименования",
                                        tab.label, tab.target, tab.detail
                                    ));
                                let close = ui
                                    .interact(
                                        close_rect,
                                        Id::new(("rook-close", tab.id)),
                                        egui::Sense::click(),
                                    )
                                    .on_hover_text(if tab.processes>0{"Закрыть чат. Фоновые процессы продолжат работу. Вернуться можно через /resume."}else if tab.busy {
                                        "Закрыть чат и прекратить ожидание ответа"
                                    } else {
                                        "Закрыть чат"
                                    });
                                let painter = ui.painter();
                                if selected || title.hovered() || close.hovered() {
                                    painter.rect_filled(
                                        rect,
                                        4.,
                                        fg.gamma_multiply(if selected { 0.09 } else { 0.05 }),
                                    );
                                }
                                if selected {
                                    painter.line_segment(
                                        [rect.left_bottom(), rect.right_bottom()],
                                        egui::Stroke::new(1.5_f32, accent),
                                    );
                                }
                                if let Some(ink) = indicator {
                                    let center = pos2(rect.left()+10., rect.center().y);
                                    if tab.pending {
                                        painter.circle_filled(center,6.,ink);
                                        painter.text(center,egui::Align2::CENTER_CENTER,"!",egui::FontId::proportional(11.),bg);
                                    } else if tab.busy || tab.processes>0 {
                                        egui::Spinner::new().color(ink).paint_at(ui,Rect::from_center_size(center,vec2(11.,11.)));
                                    } else {painter.circle_filled(center,3.,ink);}
                                }
                                painter.galley(title_rect.center() + vec2(inset*0.5,0.) - text.size() * 0.5, text, fg);
                                if close.hovered() {
                                    painter.rect_filled(
                                        close_rect.shrink(3.),
                                        4.,
                                        fg.gamma_multiply(0.13),
                                    );
                                }
                                painter.text(
                                    close_rect.center(),
                                    egui::Align2::CENTER_CENTER,
                                    "×",
                                    egui::FontId::proportional(15.),
                                    if close.hovered() { fg } else { muted },
                                );
                                if close.clicked() {
                                    action = Some(Action::CloseChat(tab.id));
                                } else if title.double_clicked() {
                                    action = Some(Action::RenameChat(tab.id));
                                } else if title.clicked() && !selected {
                                    action = Some(Action::Chat(tab.id));
                                }
                            }
                        });
                    });
                if ui
                    .add_sized([26., 26.], Button::new("+"))
                    .on_hover_text("Новый чат в этой панели")
                    .clicked()
                {
                    action = Some(Action::Chat(0));
                }
                if overview && ui.button(caption)
                    .on_hover_text("Обзор чатов, агентов и процессов").clicked()
                {
                    self.overview = Some(overview::Filter::All);
                    ui.ctx().request_repaint();
                }
            });
        }
        if let Some(id) = self.tmux_id.filter(|_| background) {
            ui.horizontal_wrapped(|ui| {
                if self.navigating() {
                    ui.spinner();
                    ui.weak(format!("Жду панель tmux %{id}…"));
                } else {
                    ui.weak(if self.navigation_failed { "Переход не подтверждён" } else { "Фоновый чат" });
                    if ui.button(RichText::new(format!("Перейти в tmux %{id}")).color(accent))
                        .on_hover_text("Открыть исходную панель через SSH. Черновик останется в чате.")
                        .clicked() {
                        action = Some(Action::ShowTmux(self.chat_id));
                    }
                }
            });
            if self.navigation_failed {
                ui.weak("Проверьте подключение SSH или выберите панель вручную через Ctrl+B, затем q.");
            }
        }
        let mut quick: Option<String> = None;
        let mut prefix: Option<&str> = None;
        if let Some(p) = &mut self.project {
            ui.horizontal(|ui| {
                ui.label(RichText::new("Проект").strong().color(accent));
                ui.add(Label::new(RichText::new(p.label()).small().color(muted)).truncate())
                    .on_hover_text(p.label());
            });
            ui.horizontal_wrapped(|ui| {
                if ui.small_button("Git").clicked() {
                    p.open_git();
                }
                let model = p.model.as_ref().map_or("Модель", |(name, _)| name.as_str());
                if ui
                    .add_enabled(
                        p.available() && !p.queue_paused,
                        Button::new(p.effort.as_ref().map_or_else(
                            || model.to_owned(),
                            |level| format!("{model} · {level}"),
                        ))
                        .small()
                        .truncate(),
                    )
                    .on_hover_text(format!("Модель сессии · {model} · /model"))
                    .clicked()
                {
                    quick = Some("/model".into());
                }
                for (title, cmd) in [
                    ("Сессии", "/resume"),
                    ("Новая", "/new"),
                    ("Diff", "/diff"),
                    ("Терминал", "/terminal"),
                ] {
                    if ui
                        .add_enabled(
                            p.worker.is_none() && !p.queue_paused,
                            Button::new(title).small(),
                        )
                        .clicked()
                    {
                        quick = Some(cmd.into());
                    }
                }
            });
            companion::view(&mut ui, p, &mut action, accent);
            if p.worker.is_some() {
                if let Some(list) = checklist::List::latest(&p.tasks) {
                    let line = list.summary();
                    ui.add(Label::new(RichText::new(&line).small().color(accent)).truncate())
                        .on_hover_text(line);
                }
            }
            ui.separator();
        }
        let body_top = ui.next_widget_position().y;
        let frame = ui.max_rect();
        let field_width = width - 20.;
        let font = egui::FontId::proportional(14.);
        let text_height = ui.fonts(|f| {
            f.layout(self.question.clone(), font.clone(), fg, field_width)
                .size()
                .y
        });
        let attachments_height = if let Some(p) = &mut self.project {
            p.attachments.poll();
            if p.attachments.visible() {
                38.
            } else {
                0.
            }
        } else {
            0.
        };
        let max_height = (frame.bottom() - body_top - 92. - attachments_height).clamp(20., 110.);
        let field_height = text_height.clamp(
            if compact { 18. } else { 36. },
            max_height.max(if compact { 18. } else { 36. }),
        );
        let field = Rect::from_min_max(
            pos2(frame.left(), frame.bottom() - field_height - 57.),
            frame.max,
        );
        ui.painter().rect(
            field,
            9.,
            bg,
            egui::Stroke::new(
                1.0_f32,
                if active {
                    accent.gamma_multiply(0.7)
                } else {
                    border
                },
            ),
        );
        let mut composer = ui.new_child(UiBuilder::new().max_rect(field.shrink(10.)));
        composer.set_clip_rect(field.intersect(rect));
        let edit = ScrollArea::vertical()
            .id_salt("question")
            .min_scrolled_height(16.)
            .max_height(field_height)
            .auto_shrink([false, false])
            .show(&mut composer, |ui| {
                ui.add(
                    TextEdit::multiline(&mut self.question)
                        .id(editor)
                        .desired_rows(if compact { 1 } else { 2 })
                        .desired_width(f32::INFINITY)
                        .char_limit(4096)
                        .font(font)
                        .frame(false)
                        .margin(0.)
                        .hint_text("Введите запрос…")
                        .return_key(egui::KeyboardShortcut::new(
                            egui::Modifiers::SHIFT,
                            Key::Enter,
                        )),
                )
            })
            .inner;
        if edit.changed() {
            self.offer_screen = false;
            // Only local search results depend on the live draft.
            if !self.hits.is_empty() {
                self.reset();
            }
            ctx.request_repaint();
        }
        if active
            && !self.offer_screen
            && (edit.clicked() || edit.changed())
            && !self.busy()
            && self.proposal.is_none()
            && self.hits.is_empty()
        {
            self.suggestions = Suggestions {
                open: !matches_for(&self.question).is_empty(),
                selected: None,
            };
        }
        let cursor = cursor_at(ctx, editor);
        if active
            && !editing_name
            && !editing_steps
            && !menu_open
            && !self.offer_screen
            && action.is_none()
            && completion.is_none()
            && (edit.changed()
                || edit.clicked()
                || (choosing_path && cursor != old_cursor && self.suggestions.open))
        {
            if let Some(p) = &mut self.project {
                if let Some(at) = cursor {
                    p.paths
                        .update(&self.question, at, &p.cwd, p.remote.as_ref());
                } else {
                    p.paths.close();
                }
                if p.paths.active() {
                    self.suggestions = Suggestions {
                        open: true,
                        selected: None,
                    };
                    if p.paths.loading() {
                        ctx.request_repaint_after(std::time::Duration::from_millis(60));
                    }
                } else if choosing_path {
                    self.suggestions = Suggestions {
                        open: !matches_for(&self.question).is_empty() && !self.busy(),
                        selected: None,
                    };
                }
            }
        }
        let mut bar = ui.new_child(UiBuilder::new().max_rect(Rect::from_min_max(
            pos2(field.left() + 10., field.bottom() - 33.),
            field.max - vec2(10., 6.),
        )));
        bar.horizontal(|ui| {
            let (label, cmd, enabled) = if editing_steps {
                ("Завершите редактирование шагов", Action::Submit, false)
            } else if self.question.trim() == "/remote" {
                ("Доступ через браузер", Action::Submit, true)
            } else if self.project.is_some() && self.question.trim() == "/cost" {
                ("Показать расход сессии", Action::Submit, true)
            } else if aside::question(&self.question).is_some() {
                ("Спросить отдельно без инструментов", Action::Submit, true)
            } else if self.question.starts_with("/attach ") {
                ("Прикрепить файл", Action::Submit, true)
            } else if !self.question.trim().is_empty()
                && (!self.question.trim_start().starts_with('/')
                    || project::is_review(&self.question))
                && self
                    .project
                    .as_ref()
                    .is_some_and(|p| !p.attachments.ready())
            {
                ("Проверьте вложения", Action::Submit, false)
            } else if project::is_review(&self.question) && self.project.is_some() && !self.busy() {
                ("Ревью вложений · только чтение", Action::Submit, true)
            } else if self.question.trim() == "/agents" {
                ("Обзор задач", Action::Submit, true)
            } else if self.question.split_whitespace().next() == Some("/find") {
                ("Поиск", Action::Submit, true)
            } else if self.can_steer() {
                ("Уточнить задачу", Action::Submit, true)
            } else if self
                .project
                .as_ref()
                .is_some_and(|p| p.can_queue(&self.question))
            {
                ("В очередь", Action::Submit, true)
            } else if self.project_busy()
                && self.project.as_ref().is_some_and(|p| p.accepting)
                && !self.question.trim().is_empty()
            {
                ("Дождитесь освобождения очереди", Action::Submit, false)
            } else if self.busy() {
                (
                    if self.watch.is_some() {
                        "Прекратить наблюдение, оставив команду в терминале"
                    } else {
                        "Остановить"
                    },
                    Action::Cancel,
                    true,
                )
            } else if self.offer_screen {
                ("Отмена", Action::Cancel, true)
            } else if !self.hits.is_empty() {
                ("Перейти", Action::Submit, true)
            } else if background {
                ("Вернитесь в панель tmux для отправки", Action::Submit, false)
            } else {
                (
                    "Отправить",
                    Action::Submit,
                    !self.question.trim().is_empty(),
                )
            };
            if width > 260. && (!self.busy() || self.project_busy()) {
                ui.menu_button(RichText::new("+").size(15.), |ui| {
                    ui.set_min_width(198.);
                    if ui.button("История запросов · Ctrl+R").clicked() {
                        self.open_recall();
                        ui.close_menu();
                    }
                    if let Some(p) = &mut self.project {
                        if p.session.is_some()
                            && p.link.is_none()
                            && ui.button("Открыть в браузере · /remote").clicked()
                        {
                            p.link_panel = true;
                            ui.close_menu();
                        }
                        if p.session.is_some() && ui.button("Расход сессии · /cost").clicked()
                        {
                            quick = Some("/cost".into());
                            ui.close_menu();
                        }
                        if p.session.is_some()
                            && ui
                                .button("Спросить отдельно · /btw")
                                .on_hover_text(
                                    "Без инструментов и вложений. Вопрос сохранится в журнале.",
                                )
                                .clicked()
                        {
                            prefix = Some("/btw ");
                            ui.close_menu();
                        }
                        if ui.button("Снимок из буфера").clicked() {
                            p.attachments.load(None);
                            ui.close_menu();
                        }
                        if ui
                            .button("Прикрепить локальный файл…")
                            .on_hover_text("Перетащите файл в чат или укажите полный путь")
                            .clicked()
                        {
                            prefix = Some("/attach ");
                            ui.close_menu();
                        }
                        ui.separator();
                    }
                    if self.project_busy() {
                        return;
                    }
                    let commands: &[&str] =
                        if self.project.as_ref().is_some_and(|p| p.remote.is_some()) {
                            &[
                                "/plan ",
                                "/todo ",
                                "/team ",
                                "/teams",
                                "/diff",
                                "/git",
                                "@file ",
                                "@folder ",
                                "/background ",
                                "/jobs",
                                "/model",
                                "/events",
                                "/resume",
                                "/find ",
                                "/tasks",
                                "/context",
                                "/memory",
                                "/remember ",
                                "/compact",
                                "/ssh",
                                "/terminal",
                                "/help",
                            ]
                        } else if self.project.is_some() {
                            &[
                                "/plan ",
                                "/todo ",
                                "/team ",
                                "/teams",
                                "/diff",
                                "@file ",
                                "@folder ",
                                "@git ",
                                "/background ",
                                "/jobs",
                                "/model",
                                "/events",
                                "/git",
                                "/worktree",
                                "/skills",
                                "/mcp",
                                "/hooks",
                                "/undo ",
                                "/find ",
                                "/context",
                                "/memory",
                                "/remember ",
                                "/compact",
                                "/help",
                            ]
                        } else {
                            &[
                                "@screen ",
                                "@selection ",
                                "@last ",
                                "@tab ",
                                "/tab",
                                "/logs ",
                                "/logs file ",
                                "/logs ssh ",
                                "/find ",
                                "/fork",
                                "/project ",
                                "/ssh",
                                "/shell bash",
                                "/shell zsh",
                                "/shell sh",
                                "/plan ",
                                "/budget",
                                "/cost",
                                "/continue",
                                "/context",
                                "/help",
                            ]
                        };
                    for &key in commands {
                        if ui
                            .selectable_label(
                                false,
                                format!("{}   {}", key.trim(), prompt_title(key)),
                            )
                            .clicked()
                        {
                            prefix = Some(key);
                            ui.close_menu();
                        }
                    }
                })
                .response
                .on_hover_text("Контекст и команды");
            }
            ui.add_enabled_ui(!self.busy(), |ui| {
                self.policy_menu(ui, target, selection, accent, muted)
            });
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .button("<<")
                    .on_hover_text(if cfg!(target_os = "macos") {
                        "Свернуть Rook · ⌘⇧A"
                    } else {
                        "Свернуть Rook · Ctrl+Shift+A"
                    })
                    .clicked()
                {
                    action = Some(Action::Hide);
                }
                if self
                    .project
                    .as_ref()
                    .is_some_and(|p| p.can_steer(&self.question))
                {
                    let hint = if cfg!(target_os = "macos") {
                        "Уточнить текущую задачу · ⌥ Enter"
                    } else {
                        "Уточнить текущую задачу · Alt+Enter"
                    };
                    if ui
                        .small_button(if ui.available_width() > 120. {
                            "Уточнить"
                        } else {
                            "↳"
                        })
                        .on_hover_text(format!(
                            "{hint}\nEnter — добавить отдельный запрос в очередь"
                        ))
                        .clicked()
                    {
                        action = Some(Action::SteerProject);
                    }
                }
                let button = Button::new("")
                    .min_size(vec2(28., 26.))
                    .fill(accent)
                    .rounding(8.);
                let response = ui.add_enabled(enabled, button).on_hover_text(format!(
                    "{label} · {}",
                    if cmd == Action::Cancel
                        && self
                            .project
                            .as_ref()
                            .is_some_and(|p| p.aside.is_some() || p.cost.is_some())
                    {
                        "основная задача"
                    } else if cmd == Action::Cancel {
                        "Esc"
                    } else {
                        "Enter"
                    }
                ));
                let c = response.rect.center();
                if cmd == Action::Cancel {
                    ui.painter()
                        .rect_filled(Rect::from_center_size(c, vec2(10., 10.)), 2., bg);
                } else {
                    let stroke = egui::Stroke::new(1.7_f32, bg);
                    let top = c - vec2(0., 6.);
                    for end in [c + vec2(0., 6.), c + vec2(-5., -1.), c + vec2(5., -1.)] {
                        ui.painter().line_segment([top, end], stroke);
                    }
                }
                if response.clicked() {
                    action = Some(cmd);
                    self.focus_editor = true;
                }
            });
        });

        if attachments_height > 0. {
            let slot = Rect::from_min_max(
                pos2(frame.left(), field.top() - attachments_height),
                pos2(frame.right(), field.top() - 3.),
            );
            let mut strip = ui.new_child(UiBuilder::new().max_rect(slot));
            strip.set_clip_rect(rect.intersect(slot));
            attachment_strip(&mut strip, &mut self.project.as_mut().unwrap().attachments);
        }
        let reading_id = editor.with("reading");
        let reading = ctx.data(|d| d.get_temp::<bool>(reading_id).unwrap_or_default());
        let bottom = field.top() - 8. - attachments_height;
        let strip = (bottom-body_top >= 105. && width>=170.).then(|| self.status_strip(target,reading)).flatten();
        let body = Rect::from_min_max(
            pos2(frame.left(), body_top),
            pos2(frame.right(), bottom - if strip.is_some(){status::HEIGHT}else{0.}),
        );
        if action.is_some() {
            self.suggestions = Suggestions::default();
        }
        let options = if self.suggestions.open {
            choices(self)
        } else {
            Vec::new()
        };
        let row = 28.;
        let height = (row * options.len().min(4) as f32 + 8.).min(body.height());
        let bounds = Rect::from_min_max(pos2(body.left(), body.bottom() - height), body.max);
        let mut answer_rect = body;
        if self.suggestions.open {
            answer_rect.max.y = (bounds.top() - 4.).max(body.top());
        }
        let mut area = ui.new_child(UiBuilder::new().max_rect(answer_rect));
        area.set_clip_rect(answer_rect.intersect(rect));
        let mut inspect = None;
        let previous = self.review_visible;
        self.review_visible = false;
        // Keep the viewport anchored while a background step changes revision.
        let transcript = ScrollArea::vertical()
            .id_salt(("answer", editor))
            .stick_to_bottom(true)
            .min_scrolled_height(1.)
            .auto_shrink([false, false])
            .show(&mut area, |ui| {
                let message_jump=self.jump.take();
                let current=self.project.as_ref().and_then(project::Project::plan_target);
                for (index,turn) in self.history.iter().enumerate() {
                    if message_jump==Some(index){ui.scroll_to_cursor(Some(egui::Align::Min));ui.colored_label(accent,format!("Найдено · № {}",index+1));}
                    exchange(
                        &mut self.markdown,
                        ui,
                        &turn.question,
                        &turn.answer,
                        turn.command,
                        accent,
                        (&turn.activity,false),
                    );
                    if let Some(log)=&turn.journal{
                        if let Some(board)=team::Board::latest(log.calls.iter()){
                            board.view(ui,log.calls[0].widget,false,&[],Some(&log.target.session),accent);
                        }
                        tool_list(ui,&log.calls,false,current.as_ref()==Some(&log.target),Some(message_jump==Some(index)),(accent,muted),&mut action);
                    }
                    if turn.exit.is_some() || !turn.observation.is_empty() || !turn.status.is_empty() || turn.output.is_some() {
                        ui.horizontal_wrapped(|ui| {
                            if let Some((code, ms)) = turn.exit {
                                let duration = ms.map(|n| format!(" · {:.2} с", n as f64 / 1000.)).unwrap_or_default();
                                ui.colored_label(if code == 0 {accent} else {Color32::LIGHT_RED}, format!("Код выхода {code}{duration}"));
                            } else if !turn.observation.is_empty() {
                                ui.colored_label(muted, &turn.observation);
                            } else if !turn.status.is_empty() {
                                ui.colored_label(muted, turn.status);
                            }
                            if let Some(out) = &turn.output {
                                if out.button(ui, accent) {
                                    inspect = Some(out.id);
                                }
                            }
                        });
                    }
                    ui.add_space(8.);
                }
                if let Some(s)=self.controls.as_ref(){
                    let run=&s.run;
                    if let Some(start)=run.started{
                        ui.label(RichText::new(format!("Шаги {}/{} · {} с · {}",s.steps.len(),run.budget.steps,start.elapsed().as_secs(),run.usage.label())).small().color(muted));
                        if !run.plan.is_empty(){
                            ui.add(egui::ProgressBar::new(run.done as f32/run.plan.len() as f32).desired_height(3.).fill(accent));
                            for (i,item) in run.plan.iter().enumerate(){
                                let prefix=if i<run.done{"✓"}else if i==run.done{"→"}else{"·"};
                                ui.colored_label(if i==run.done{accent}else{muted},format!("{prefix} {item}"));
                            }
                        }
                        if let Some(update)=run.updates.last(){ui.weak(format!("Уточнение · {update}"));}
                    }
                }
                if message_jump.is_some_and(|i|i>=self.history.len()){ui.scroll_to_cursor(Some(egui::Align::Min));}
                let command = self.proposal.is_some();
                let live=(self.job.is_some() || self.watching()) && !self.needs_permission();
                let response = exchange(
                    &mut self.markdown,
                    ui,
                    &self.sent,
                    if self.planned.as_ref().is_some_and(|p|p.target.is_some()){""}else{&self.answer},
                    command,
                    accent,
                    (&self.activity,live && strip.is_none()),
                );
                if let Some(watch)=&self.watch{
                    let status=watch.status(self.controls.as_ref());
                    let extra=self.watch_extension();
                    ui.horizontal_wrapped(|ui|{
                        ui.weak(status);
                        if extra>0 && ui.small_button(format!("+{extra} мин")).on_hover_text("Продлить только эту задачу").clicked(){
                            self.extend_watch();
                        }
                    });
                }
                if let Some(notice)=&self.chat_notice{ui.weak(notice);}
                if let Some((query,hits))=&self.search_results{
                    ui.separator();
                    let mut close=false;
                    ui.horizontal_wrapped(|ui|{
                        if ui.small_button("×").clicked(){close=true;}
                        if query.is_empty(){ui.weak("Введите /find и текст для поиска");}else{
                            ui.strong(format!("«{query}» · {}",hits.len()));
                        }
                    });
                    for hit in hits{
                        if let Some(tab)=self.chat_tabs.iter().find(|t|t.id==hit.chat){
                            let label=format!("{} · № {}\n{}",tab.label,hit.index+1,hit.text);
                            if ui.add(Button::new(label).wrap()).clicked(){action=Some(Action::Jump(hit.chat,hit.index));}
                        }
                    }
                    if close{self.search_results=None;}
                }
                if self.missing_pane {
                    ui.colored_label(status::warning(ui), "Исходная панель недоступна. Чат перенесён в текущую панель. Автозапуск выключен.");
                } else if self.restored {
                    ui.weak(if self.project.is_some(){"Чат восстановлен · проект откроется при следующем запросе."}else{"Чат восстановлен · новая оболочка. Проверьте подключение перед продолжением."});
                }
                if !self.busy() && !self.interrupted.is_empty(){
                    ui.group(|ui|{
                        ui.strong(format!("Незавершённые запросы · {}", self.interrupted.len()));
                        ui.weak(clip(self.interrupted.front().unwrap(),120));
                        ui.horizontal_wrapped(|ui|{
                            if ui.add_enabled(self.question.is_empty(),Button::new("В черновик")).on_hover_text("Проверьте текущее состояние перед отправкой").clicked(){
                                self.review_interrupted();
                            }
                            if ui.button("Пропустить").clicked(){self.interrupted.pop_front();}
                        });
                    });
                }
                for profile in &self.profiles {
                    if ui.add(Button::new(RichText::new(profile.label()).color(accent)).wrap())
                        .on_hover_text(format!("/ssh {}",profile.name)).clicked(){
                        quick=Some(format!("/ssh {}",profile.name));
                    }
                }
                if let Some(p)=self.project.as_mut(){
                    git_review::view(ui,p,accent,&self.question,&mut prefix);
                    if p.jobs.visible(){jobs_view(ui,&p.jobs,self.policy,accent,muted,&mut action);}
                    if let Some(run)=&p.execution {
                        let done=run.draft.done.len();
                        ui.add(egui::ProgressBar::new((done+run.step) as f32/(done+run.draft.items.len()) as f32).desired_height(3.).fill(accent));
                        ui.collapsing("Шаги плана",|ui|{
                            for item in &run.draft.done{ui.label(format!("✓ {item}"));}
                            for (i,item) in run.draft.items.iter().enumerate(){
                                ui.label(format!("{} {}",if i<run.step{"✓"}else if i==run.step{"›"}else{"·"},item));
                            }
                        });
                    }
                }
                if !self.busy() && self.planned.is_none(){
                    if let Some(plan)=self.project.as_ref().and_then(|p|p.recovery.as_ref().filter(|r|r.matches(p))){
                        let mut review=None;
                        let mut discard=false;
                        ui.group(|ui|{
                            if let Some(info) = &plan.request {
                                ui.strong("Прерванный запрос");
                                ui.add(Label::new(&plan.goal).wrap().selectable(true));
                                ui.weak("Действия могли выполниться. Проверьте результат перед продолжением.");
                                if info.attachments > 0 {ui.weak(format!("Вложений · {}. Прикрепите их заново.",info.attachments));}
                                if ui.button("Проверить · только чтение").clicked(){action=Some(Action::CheckStep);}
                                ui.horizontal_wrapped(|ui|{
                                    if ui.add_enabled(self.question.is_empty(), Button::new("В черновик")).on_disabled_hover_text("Сначала освободите поле ввода").clicked(){review=Some(false);}
                                    ui.menu_button("Закрыть…",|ui|{
                                        if ui.button("Убрать без отката файлов").clicked(){review=Some(true);ui.close_menu();}
                                    });
                                });
                                return;
                            }
                            ui.strong("План на паузе");
                            ui.label(&plan.goal);
                            let count=plan.done.len()+plan.remaining.len();
                            ui.add(egui::ProgressBar::new(plan.done.len() as f32/count as f32).desired_height(3.).fill(accent));
                            ui.weak(format!("Готово · {} из {count}",plan.done.len()));
                            if !plan.done.is_empty(){ui.collapsing("Выполненные шаги",|ui|{ui.label(project_plan::numbered(&plan.done));});}
                            if plan.uncertain{
                                ui.label(RichText::new("Результат шага не подтверждён").color(Color32::from_rgb(240,166,85)));
                                ui.label(&plan.remaining[0]);
                                if plan.remaining.len()>1{ui.collapsing("Дальше",|ui|{ui.label(project_plan::numbered(&plan.remaining[1..]));});}
                                if ui.button("Проверить · только чтение").clicked(){action=Some(Action::CheckStep);}
                                ui.horizontal_wrapped(|ui|{
                                    if ui.button("Оставить шаг").on_hover_text("Открыть оставшиеся шаги для проверки и редактирования").clicked(){review=Some(false);}
                                    if ui.button("Уже выполнен").on_hover_text("Исключить этот шаг из оставшегося плана").clicked(){review=Some(true);}
                                });
                            }else if ui.button("Открыть план").clicked(){review=Some(false);}
                            ui.menu_button("Снять план…",|ui|{
                                if ui.button("Убрать без отката файлов").clicked(){discard=true;ui.close_menu();}
                            });
                        });
                        if let Some(skip)=review{self.review_remaining(skip);}
                        if discard{self.chat_notice=None;self.discard_checkpoint();if let Some(p)=&mut self.project{p.notice="План снят".into();}}
                    }
                }
                if let Some(p)=&mut self.project {
                    if p.aside.as_mut().is_some_and(|a|a.view(ui)) {p.aside=None;}
                    if p.cost.as_ref().is_some_and(|card|card.view(ui,&mut quick)) {p.cost=None;}
                }
                let mut edited_plan=None;
                if let Some(plan)=self.planned.as_mut().filter(|plan|plan.target.is_some()) {
                    ui.strong(format!("План · {}",self.policy.title()));
                    if let Some(p)=&self.project {ui.weak(p.label());}
                    ui.label(&plan.goal);
                    if !plan.editing {ui.label(project_plan::numbered(&plan.items));}
                    if plan.editing{
                        let mut remove=None;
                        let mut swap=None;
                        for (i,item) in plan.items.iter_mut().enumerate(){
                            ui.push_id(i,|ui|{
                                ui.horizontal(|ui|{
                                    ui.label(format!("Шаг {}",i+1));
                                    if ui.add_enabled(i>0, Button::new("Выше")).clicked(){swap=Some(i);}
                                    if ui.small_button("Удалить").clicked(){remove=Some(i);}
                                });
                                ui.add(egui::TextEdit::multiline(item).id(editor.with(("plan",i))).desired_rows(1).desired_width(f32::INFINITY));
                            });
                        }
                        if let Some(i)=remove{plan.items.remove(i);}
                        if let Some(i)=swap{plan.items.swap(i,i-1);}
                        if plan.items.len()<12 && ui.button("+ Добавить шаг").clicked(){plan.items.push(String::new());}
                        let valid=project_plan::valid(&plan.items);
                        if !valid{ui.weak("Нужно от 1 до 12 непустых шагов, каждый до 2048 байт.");}
                        if ui.add_enabled(valid,Button::new("Готово")).clicked(){
                            self.answer=project_plan::numbered(&plan.items);
                            plan.editing=false;
                            edited_plan=recovery::Recovery::from_draft(plan,0,false);
                        }
                    }else{
                        ui.horizontal_wrapped(|ui|{
                            if ui.add_enabled(self.policy!=Policy::ReadOnly,Button::new(RichText::new("Выполнить план").color(bg)).fill(accent)).clicked(){action=Some(Action::ApprovePlan);}
                            if ui.button("Изменить").clicked(){plan.editing=true;self.focus_editor=false;ui.memory_mut(|m|m.surrender_focus(editor));}
                        });
                    }
                    if self.policy==Policy::ReadOnly{ui.weak("Для выполнения выберите режим с правом записи.");}
                    if let Some(saved)=edited_plan{self.checkpoint(saved);}
                    if ui.button("Отклонить").clicked(){self.chat_notice=None;self.discard_checkpoint();self.finish_turn("План отклонён");if let Some(p)=&mut self.project{p.notice="План отклонён".into();}}
                } else if self.planned.is_some() {
                    ui.horizontal_wrapped(|ui|{
                        if ui.add_enabled(self.policy!=Policy::ReadOnly && active && !background,Button::new(RichText::new("Выполнить план").color(bg)).fill(accent)).on_hover_text(format!("{} · {}",target,self.policy.title())).clicked(){
                            action=Some(Action::ApprovePlan);
                        }
                        if ui.add_enabled(self.question.is_empty(),Button::new("Изменить")).clicked(){self.edit_plan();}
                        if ui.button("Отклонить").clicked(){self.planned=None;self.finish_turn("План отклонён");}
                    });
                    if self.policy==Policy::ReadOnly {ui.weak("В режиме чтения доступно только обсуждение плана.");}
                } else if let Some(p) = &mut self.project {
                    project_view(ui, p, self.policy, accent, muted, &mut quick, &mut action);
                    if p.form_view(ui,active,accent){self.focus_editor=true;}
                } else if background && (self.needs_permission() || self.offer_screen || (command && !self.auto_pending)) {
                    self.review_visible = false;
                    ui.weak("Перейдите в исходную панель для подтверждения.");
                    if ui.small_button("Отменить запрос").clicked() {
                        action = Some(Action::Cancel);
                    }
                } else if let Some(req) = self.controls.as_ref().and_then(|s| s.permission.as_ref()) {
                    if let Some(source)=&req.log_source {
                        ui.label(RichText::new("Передать выборку Rook?").strong());
                        ui.weak(source);
                        if let Ok(result) = serde_json::from_str::<serde_json::Value>(&req.preview) {
                            if let Some(count) = result["recordsScanned"].as_u64() {
                                let mut summary = format!("Обработано строк · {count}");
                                if let Some(matches) = result["matches"].as_u64() {
                                    summary.push_str(&format!("    Совпадений · {matches}"));
                                }
                                ui.label(RichText::new(summary).color(accent));
                                if result["ungroupedRecords"].as_u64().unwrap_or(0) > 0 {
                                    ui.weak("Достигнут лимит групп. Часть записей не вошла в сводку.");
                                }
                            }
                        }
                    } else {
                        ui.label(RichText::new("Rook запрашивает текст терминала").strong());
                    }
                    ui.weak(target);
                    if let Some(code) = &req.code {
                        ui.collapsing("Выборка Lua", |ui| { ui.monospace(code); });
                    }
                    let preview = format!("Что получит модель · {} байт", req.preview.len());
                    egui::CollapsingHeader::new(preview)
                        .default_open(req.preview.len() < 150)
                        .show(ui, |ui| { ui.monospace(&req.preview); });
                    if req.log_source.is_some() {
                        ui.weak("Проверьте выборку на наличие секретов. Разрешение действует один раз.");
                    } else {
                        ui.label("Один раз — только этот результат для ответа. На задачу — весь текст панели после каждого шага.");
                    }
                    ui.horizontal_wrapped(|ui| {
                        for (title, grant) in [
                            ("Один раз", mcp::Grant::Once),
                            ("На задачу", mcp::Grant::Task),
                            ("Отказать", mcp::Grant::Deny),
                        ] {
                            if req.log_source.is_some() && grant == mcp::Grant::Task {
                                continue;
                            }
                            if ui.button(title).clicked() {
                                action = Some(Action::Grant(grant));
                            }
                        }
                    });
                } else if self.offer_screen {
                    ui.label(if selection {
                        "Приложить выделение к вопросу? Модель получит до 32 КБ текста."
                    } else {
                        "Приложить экран к вопросу? Модель получит до 32 КБ видимого текста."
                    });
                    ui.horizontal_wrapped(|ui| {
                        if ui
                            .button(RichText::new("Приложить один раз").color(accent))
                            .clicked()
                        {
                            action = Some(Action::ShareOnce);
                        }
                        if ui.button("Без экрана").clicked() {
                            action = Some(Action::WithoutScreen);
                        }
                    });
                } else if let Some(id) = self.tmux_id.filter(|_|self.tmux_wait.is_some()) {
                    ui.weak(format!("Жду панель tmux %{id}. После возврата проверю её экран. В соседнюю панель ввод не отправляется."));
                } else if self.watching() || self.job.is_some() {
                    if self.activity.started.is_none(){ui.spinner();}
                } else if !self.hits.is_empty() {
                    for (i, hit) in self.hits.iter().enumerate() {
                        let row = ui.selectable_label(i == self.selected, &hit.label);
                        if row.clicked() {
                            action = Some(Action::Choose(i));
                        }
                        if jump && i == self.selected {
                            row.scroll_to_me(None);
                        }
                    }
                } else if command && !self.auto_pending {
                    self.review_visible = response.is_some_and(|r| answer_rect.contains_rect(r));
                    if self.report_status && self.interaction.is_none() && self.proposal.as_deref().is_some_and(receipt::eligible) {
                        ui.weak("При запуске rterm добавит метки кода выхода через printf, если в приглашении нет кода.");
                    }
                    let setup=shell::hook(&self.sent).is_some();
                    if shell::visible_hook(&self.sent,self.tmux_id.is_some()) {ui.weak("В приглашении появится [rt:PID:код] до выхода из оболочки.");}
                    if setup {ui.weak("Только для текущей оболочки. Проверьте команду и выберите «Выполнить».");}
                    let long_input=response.is_some_and(|r| r.height() > answer_rect.height()) && (self.interaction.is_some() || setup);
                    if long_input && setup {
                        let id=ui.id().with(("shell_review",self.revision));
                        let mut reviewed=ui.data(|d|d.get_temp::<bool>(id).unwrap_or_default());
                        let label=ui.checkbox(&mut reviewed,"Проверил команду выше");
                        ui.data_mut(|d|d.insert_temp(id,reviewed));
                        self.review_visible=reviewed && answer_rect.contains_rect(label.rect);
                    }
                    if let Some(session)=self.controls.as_mut() {
                        if session.raw {
                            ui.colored_label(Color32::LIGHT_RED, "Прямой ввод может выполнить команды без проверки.");
                        }
                        if long_input {
                            let reviewed=ui.checkbox(&mut session.reviewed,"Проверил весь ввод выше");
                            self.review_visible=session.reviewed && answer_rect.contains_rect(reviewed.rect);
                        }
                    }
                    ui.horizontal_wrapped(|ui| {
                        if self.interaction.is_none()
                            && interactive::launch_vim(&self.sent).is_none()
                            && ui
                                .add_enabled(self.review_visible, Button::new("Вставить"))
                                .on_hover_text("Вставить без запуска · Ctrl+Enter")
                                .clicked()
                        {
                            action = Some(Action::Insert);
                        }
                        let run = Button::new(
                            RichText::new(if self.interaction.is_some() {
                                "Подтвердить ввод"
                            } else {
                                "Выполнить"
                            })
                            .strong()
                            .color(bg),
                        )
                        .fill(accent)
                        .rounding(6.);
                        if ui
                            .add_enabled(self.review_visible, run)
                            .on_hover_text(format!("Запустить в терминале · {target}"))
                            .clicked_by(egui::PointerButton::Primary)
                        {
                            action = Some(Action::Run);
                        }
                    });
                    if !long_input && response.is_some_and(|r| r.height() > answer_rect.height()) {
                        ui.weak("Увеличьте панель, чтобы проверить команду целиком.");
                    }
                }
            });
        if let Some(id)=inspect {
            self.inspect_output(id);
            ctx.request_repaint();
            return None;
        }
        let above_end = transcript.content_size.y - transcript.state.offset.y - transcript.inner_rect.height() > 2.;
        if above_end != reading {
            ctx.data_mut(|d| d.insert_temp(reading_id, above_end));
            ctx.request_repaint();
        }
        if let Some(strip) = strip {
            let slot = Rect::from_min_max(pos2(frame.left(),body.bottom()+3.),pos2(frame.right(),bottom+1.));
            if strip.draw(&ui,slot,editor.with("latest"),accent,fg,above_end) {
                egui::scroll_area::State::default().store(ctx,transcript.id);
                self.suggestions = Suggestions::default();
                ctx.request_repaint();
            }
        }
        if self.suggestions.open {
            if ui.input(|i| {
                i.pointer.any_pressed()
                    && i.pointer
                        .interact_pos()
                        .is_some_and(|p| !bounds.contains(p) && !field.contains(p))
            }) {
                self.suggestions = Suggestions::default();
                ctx.request_repaint();
            } else {
                ui.painter()
                    .rect(bounds, 8., bg, egui::Stroke::new(1.0_f32, border));
                let mut list = ui.new_child(UiBuilder::new().max_rect(bounds.shrink(4.)));
                list.set_clip_rect(bounds.shrink(3.));
                list.spacing_mut().item_spacing.y = 0.;
                list.spacing_mut().scroll = egui::style::ScrollStyle::solid();
                list.spacing_mut().scroll.bar_width = 5.;
                list.style_mut().wrap_mode = Some(egui::TextWrapMode::Truncate);
                ScrollArea::vertical()
                    .id_salt(("rook-prompts", &self.question))
                    .min_scrolled_height(1.)
                    .max_height(height - 8.)
                    .auto_shrink([false, false])
                    .show(&mut list, |ui| {
                        for (i, s) in options.iter().enumerate() {
                            let selected = self.suggestions.selected == Some(i);
                            let r = ui
                                .allocate_ui_with_layout(
                                    vec2(ui.available_width(), row),
                                    egui::Layout::top_down_justified(egui::Align::Min),
                                    |ui| {
                                        ui.spacing_mut().interact_size.y = row;
                                        if let Choice::Status(status) = s {
                                            return ui.weak(status);
                                        }
                                        let title = match s {
                                            Choice::Prompt(cmd) => prompt_title(cmd),
                                            _ => "",
                                        };
                                        let s = s.label();
                                        let text = if title.is_empty() {
                                            s.to_string()
                                        } else {
                                            format!("{:<12}  {title}", s.trim())
                                        };
                                        ui.selectable_label(selected, text)
                                    },
                                )
                                .inner;
                            if selected && scroll_hint {
                                r.scroll_to_me(None);
                            }
                            let r = r.on_hover_text(s.label());
                            if r.clicked() && !matches!(s, Choice::Status(_)) {
                                completion = Some(s.clone());
                            }
                        }
                    });
            }
        } else if self.project.is_none()
            && self.history.is_empty()
            && self.search_results.is_none()
            && self.chat_notice.is_none()
            && !self.restored
            && self.interrupted.is_empty()
            && self.sent.is_empty()
            && self.answer.is_empty()
            && !self.busy()
            && self.hits.is_empty()
            && self.question.is_empty()
        {
            ui.painter().text(
                body.center(),
                egui::Align2::CENTER_CENTER,
                "Спросите у агента",
                egui::FontId::proportional(17.),
                muted,
            );
        }
        if let (Some(Choice::Path(path)), Some(at), Some(p)) =
            (&completion, cursor, &mut self.project)
        {
            if let Some(next) = p.paths.insert(&mut self.question, at, path) {
                use egui::text::{CCursor, CCursorRange};
                let mut state = TextEdit::load_state(ctx, editor).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(next))));
                state.store(ctx, editor);
                self.suggestions = Suggestions::default();
                self.focus_editor = true;
                ctx.request_repaint();
            }
        }
        let prompt = match completion {
            Some(Choice::Prompt(s)) => Some(s),
            _ => None,
        };
        if let Some(s) = prefix.or(prompt) {
            let adding_file = s == "/attach "
                && prefix.is_some()
                && !self.question.is_empty()
                && !self.question.starts_with("/attach ");
            if adding_file {
                self.question.insert_str(0, "/attach \n");
            } else if prefix.is_some() && s == "/btw " {
                if aside::question(&self.question).is_none() {
                    self.question.insert_str(0, s);
                }
            } else if prefix.is_some() && s == "/review " {
                if !project::is_review(&self.question) {
                    self.question.insert_str(0, s);
                }
            } else if prefix.is_some() && s.starts_with('@') {
                self.question.insert_str(0, s);
            } else {
                self.question = s.into();
            }
            self.offer_screen = false;
            if !self.hits.is_empty() {
                self.reset();
            }
            self.suggestions = Suggestions::default();
            use egui::text::{CCursor, CCursorRange};
            let mut state = TextEdit::load_state(ctx, editor).unwrap_or_default();
            state
                .cursor
                .set_char_range(Some(CCursorRange::one(CCursor::new(if adding_file {
                    s.len()
                } else {
                    self.question.chars().count()
                }))));
            state.store(ctx, editor);
            if let Some(p) = &mut self.project {
                p.paths.close();
                if matches!(s, "@file " | "@folder ") {
                    p.paths.update(
                        &self.question,
                        self.question.chars().count(),
                        &p.cwd,
                        p.remote.as_ref(),
                    );
                    self.suggestions.open = p.paths.active();
                }
            }
            self.focus_editor = true;
            ctx.request_repaint();
        }
        if let Some(cmd) = quick {
            if cmd.starts_with("/team @") || cmd.starts_with("/background /team @") {
                self.question = team::retarget(&cmd, &self.question);
                self.suggestions = Suggestions::default();
                self.focus_editor = true;
                use egui::text::{CCursor, CCursorRange};
                let mut state = TextEdit::load_state(ctx, editor).unwrap_or_default();
                state
                    .cursor
                    .set_char_range(Some(CCursorRange::one(CCursor::new(
                        self.question.chars().count(),
                    ))));
                state.store(ctx, editor);
                ctx.request_repaint();
            } else {
                self.quick_draft = Some(std::mem::replace(&mut self.question, cmd));
                action = Some(Action::Submit);
            }
        }
        if !self.question.is_empty() {
            self.ensure_chat();
        }
        if previous != self.review_visible {
            ctx.request_repaint();
        }
        action
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    use egui::{Event, Modifiers, PointerButton, RawInput};

    #[test]
    fn saved_team_button_prefills_and_preserves_a_draft() {
        check_team_draft("Продолжить в чате", "Проверить", "/team @релиз Проверить");
    }

    #[test]
    fn background_team_button_retargets_without_dispatching() {
        check_team_draft("В фоне", "/team @old Проверить", "/background /team @релиз Проверить");
    }

    #[test]
    fn team_button_requests_a_role_without_sending_or_changing_question_policy() {
        check_team_draft("В фоне", "/team @релиз :qa Проверь", "/background /team @релиз :qa\nПроверь");
        check_team_draft("Поручить · qa","/background /team @old :dev\n","/background /team @релиз :qa\n");
        let expected="/team @релиз :qa\nКак проверить?";
        check_team_draft("Поручить · qa","/team @old Поручи задачу роли «dev».\nКак проверить?",expected);
        assert_eq!(request_policy(Policy::Free,team::goal(expected).unwrap()),Policy::ReadOnly);
    }

    fn check_team_draft(button: &str, draft: &str, expected: &str) {
        let ctx = Context::default();
        let mut p = Panel {
            project: Some(project::Project {
                session: Some("one".into()),
                report: Some(serde_json::json!({
                    "kind":"teams","sessionId":"one","boards":{"релиз":{"revision":1,"roles":{"qa":[{"session":"0".repeat(26),"status":"finished","task":"Тест","reply":"OK"}]},"tasks":[{"id":1,"title":"Сборка","after":[],"done":false}]}}
                })),
                ..Default::default()
            }),
            question: draft.into(),
            ..Default::default()
        };
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(350., 560.));
        frame(&ctx, &mut p, vec![]);
        let output = ctx.run(
            RawInput {
                screen_rect: Some(rect),
                ..Default::default()
            },
            |ctx| {
                p.widgets(ctx, rect, "1 / bash", true, false);
            },
        );
        let pos = output
            .shapes
            .iter()
            .find_map(|s| match &s.shape {
                egui::Shape::Text(t) if t.galley.text() == button => {
                    Some(t.visual_bounding_rect().center())
                }
                _ => None,
            })
            .expect("team button");
        for pressed in [true, false] {
            let events = vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    pressed,
                    button: PointerButton::Primary,
                    modifiers: Modifiers::NONE,
                },
            ];
            assert_eq!(frame(&ctx, &mut p, events).0, None);
        }
        assert_eq!(p.question, expected);
        assert!(!p.project_busy());
    }

    #[test]
    fn project_reports_fit_the_chat_without_sending_the_draft() {
        let ctx = Context::default();
        let mut panel = Panel {
            policy: Policy::ReadOnly,
            project: Some(project::Project::default()),
            question: "Черновик".into(),
            ..Default::default()
        };
        for report in [
            serde_json::json!({"kind":"remote_review","receipts":[{"call":"id","path":"proof.txt","kind":"write","status":"applied"}]}),
            serde_json::json!({"kind":"context","live":13,"usable":20,"threshold":15,"count":1}),
            serde_json::json!({"kind":"memory","notes":[{"text":"local","id":"ffbbaa22"}]}),
            serde_json::json!({"kind":"diff","files":[{"path":"src/lib.rs","lines_added":1,"lines_removed":0,"diff":"+test"}],"watched":false}),
        ] {
            panel.project.as_mut().unwrap().report = Some(report);
            assert!(frame(&ctx, &mut panel, vec![]).0.is_none());
            assert_eq!(panel.question, "Черновик");
        }
    }

    fn frame(ctx: &Context, p: &mut Panel, events: Vec<Event>) -> (Option<Action>, String) {
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(350., 560.));
        let events = events
            .into_iter()
            .flat_map(|event| {
                let release = if let Event::Key { key, modifiers, .. } = event {
                    Some(Event::Key {
                        key,
                        modifiers,
                        physical_key: Some(key),
                        pressed: false,
                        repeat: false,
                    })
                } else {
                    None
                };
                std::iter::once(event).chain(release)
            })
            .collect();
        let raw = RawInput {
            screen_rect: Some(rect),
            events,
            ..Default::default()
        };
        let mut action = None;
        let output = ctx.run(raw, |ctx| {
            action = p.widgets(ctx, rect, "1 / bash", true, false);
        });
        (action, output.platform_output.copied_text)
    }

    #[test]
    fn terminal_output_opens_locally_and_escape_keeps_the_live_chat() {
        let ctx=Context::default();
        let mut panel=Panel {
            visible:true,question:"Черновик".into(),
            history:[Turn {
                command:true,answer:"make".into(),exit:Some((2,None)),
                output:terminal_output::Output::from_result(&serde_json::json!({"visibleOutput":"bad file\nfailed"})),
                ..Default::default()
            }].into(),
            ..Default::default()
        };
        let rect=Rect::from_min_size(egui::Pos2::ZERO,vec2(350.,560.));
        for label in ["Вывод · 2 стр.", "Спросить Rook"] {
            frame(&ctx,&mut panel,vec![]);
            let out=ctx.run(RawInput {screen_rect:Some(rect),..Default::default()},|ctx| {
                panel.widgets(ctx,rect,"1 / ssh",true,false);
            });
            let pos=out.shapes.iter().find_map(|s|match &s.shape {
                egui::Shape::Text(t) if t.galley.text()==label=>Some(t.visual_bounding_rect().center()),
                _=>None,
            }).unwrap_or_else(||panic!("missing {label}"));
            for pressed in [true,false] {
                assert_eq!(frame(&ctx,&mut panel,vec![
                    Event::PointerMoved(pos),Event::PointerButton{pos,pressed,button:PointerButton::Primary,modifiers:Modifiers::NONE},
                ]).0,None);
            }
        }
        frame(&ctx,&mut panel,vec![Event::Text("Почему?".into())]);
        let viewer=panel.inspector.as_ref().unwrap();
        assert_eq!(viewer.text,"bad file\nfailed");
        assert_eq!(viewer.question.as_ref().unwrap().draft,"Почему?");
        assert!(panel.job.is_none() && !panel.share_screen);
        assert_eq!(frame(&ctx,&mut panel,vec![Event::Key{key:Key::Escape,physical_key:Some(Key::Escape),pressed:true,repeat:false,modifiers:Modifiers::NONE}]).0,None);
        assert!(panel.inspector.is_none());
        assert_eq!(panel.question,"Черновик");
    }

    #[test]
    fn tmux_button_only_requests_navigation_for_the_selected_chat() {
        let ctx = Context::default();
        let mut panel = Panel {
            visible: true,
            chat_id: 7,
            tmux_id: Some(12),
            viewed_from: Some(3),
            question: "Черновик".into(),
            ..Default::default()
        };
        frame(&ctx, &mut panel, vec![]);
        let rect = Rect::from_min_size(egui::Pos2::ZERO, vec2(350., 560.));
        let out = ctx.run(RawInput { screen_rect: Some(rect), ..Default::default() }, |ctx| {
            panel.widgets(ctx, rect, "1 / ssh", true, false);
        });
        let pos = out.shapes.iter().find_map(|s| match &s.shape {
            egui::Shape::Text(t) if t.galley.text() == "Перейти в tmux %12" =>
                Some(t.visual_bounding_rect().center()),
            _ => None,
        }).unwrap();
        for pressed in [true, false] {
            let events = vec![Event::PointerMoved(pos), Event::PointerButton {
                pos, pressed, button: PointerButton::Primary, modifiers: Modifiers::NONE,
            }];
            assert_eq!(frame(&ctx, &mut panel, events).0, (!pressed).then_some(Action::ShowTmux(7)));
        }
        assert_eq!(panel.question, "Черновик");
        assert!(!panel.share_screen);
    }

    #[test]
    fn reading_history_survives_updates_and_jump_does_not_approve() {
        let ctx = Context::default();
        let mut p = Panel {
            visible: true,
            question: "Черновик".into(),
            history: (0..30).map(|i| Turn {
                question: format!("Вопрос {i}"),
                answer: "Ответ".into(),
                ..Default::default()
            }).collect(),
            ..Default::default()
        };
        for _ in 0..3 { frame(&ctx, &mut p, vec![]); }
        let editor = Id::new(("rook-editor", p.editor_id.unwrap()));
        let latest = editor.with("latest");
        let reading = || ctx.data(|d| d.get_temp::<bool>(editor.with("reading")).unwrap_or_default());
        assert!(ctx.read_response(latest).is_none());
        frame(&ctx, &mut p, vec![
            Event::PointerMoved(pos2(110., 200.)),
            Event::MouseWheel {
                unit: egui::MouseWheelUnit::Point,
                delta: vec2(0., 260.),
                modifiers: egui::Modifiers::NONE,
            },
        ]);
        for _ in 0..10 { frame(&ctx, &mut p, vec![]); }
        assert!(reading());
        p.revision += 1;
        p.sent = "Проверь каталог".into();
        p.answer = "pwd".into();
        p.proposal = Some(p.answer.clone());
        frame(&ctx, &mut p, vec![]);
        assert!(reading());
        let pos = ctx.read_response(latest).unwrap().rect.center();
        for pressed in [true, false] {
            assert!(frame(&ctx, &mut p, vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos, button: egui::PointerButton::Primary, pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ]).0.is_none());
        }
        for _ in 0..3 { frame(&ctx, &mut p, vec![]); }
        assert!(!reading());
        assert_eq!(p.proposal.as_deref(), Some("pwd"));
        assert_eq!(p.question, "Черновик");
    }

    #[test]
    fn typing_in_a_plan_edits_only_that_step() {
        let ctx = Context::default();
        let mut p = Panel {
            project: Some(project::Project {
                session: Some("1".into()),
                ..Default::default()
            }),
            question: "следующий запрос".into(),
            answer: "- verify".into(),
            ..Default::default()
        };
        p.receive_project_plan("test".into());
        p.planned.as_mut().unwrap().editing = true;
        frame(&ctx, &mut p, vec![]);
        let id = Id::new(("rook-editor", p.editor_id.unwrap())).with(("plan", 0usize));
        assert!(ctx.read_response(id).is_some());
        ctx.memory_mut(|m| m.request_focus(id));
        let events = vec![
            Event::Text("правка".into()),
            Event::Key {
                key: Key::Enter,
                physical_key: Some(Key::Enter),
                pressed: true,
                repeat: false,
                modifiers: Modifiers::NONE,
            },
        ];
        assert_eq!(frame(&ctx, &mut p, events).0, None);
        assert!(p.planned.unwrap().items[0].contains("правка"));
        assert_eq!(p.question, "следующий запрос");
    }

    #[test]
    fn chat_controls_target_the_clicked_tab() {
        for (control, clicks, expected) in [
            ("rook-close", 1, Action::CloseChat(2)),
            ("rook-title", 1, Action::Chat(2)),
            ("rook-title", 2, Action::RenameChat(2)),
        ] {
            let ctx = Context::default();
            let mut p = Panel {
                chat_id: 1,
                chat_tabs: (1..=2)
                    .map(|id| chats::ChatTab {
                        id,
                        label: "bash".into(),
                        target: "bash".into(),
                        busy: false,
                        pending: false,
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            frame(&ctx, &mut p, vec![]);
            let pos = ctx
                .read_response(Id::new((control, 2u64)))
                .unwrap()
                .rect
                .center();
            let mut result = None;
            for _ in 0..clicks {
                for pressed in [true, false] {
                    result = frame(
                        &ctx,
                        &mut p,
                        vec![
                            Event::PointerMoved(pos),
                            Event::PointerButton {
                                pos,
                                pressed,
                                button: PointerButton::Primary,
                                modifiers: Modifiers::NONE,
                            },
                        ],
                    )
                    .0;
                }
                if result == Some(Action::Chat(2)) {
                    p.chat_id = 2;
                }
            }
            assert_eq!(result, Some(expected));
        }
    }

    fn key(key: Key, modifiers: Modifiers) -> Event {
        Event::Key {
            key,
            modifiers,
            physical_key: Some(key),
            pressed: true,
            repeat: false,
        }
    }

    #[test]
    fn editor_handles_selection_unicode_paste_and_newlines() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        frame(&ctx, &mut p, vec![Event::Text("тест".into())]);
        assert_eq!(p.question, "тест");
        let (_, copied) = frame(
            &ctx,
            &mut p,
            vec![key(Key::A, Modifiers::COMMAND), Event::Copy],
        );
        assert_eq!(copied, "тест");
        frame(&ctx, &mut p, vec![Event::Paste("лог 1\nлог 2".into())]);
        assert_eq!(p.question, "лог 1\nлог 2");
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::SHIFT)]).0,
            None
        );
        assert_eq!(p.question, "лог 1\nлог 2\n");
        frame(
            &ctx,
            &mut p,
            vec![
                key(Key::ArrowUp, Modifiers::NONE),
                Event::Text("начало ".into()),
            ],
        );
        assert_eq!(p.question, "лог 1\nначало лог 2\n");
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::NONE)]).0,
            Some(Action::Submit)
        );
    }

    #[test]
    fn escape_dismisses_side_question_without_cancelling_main_turn() {
        let ctx = Context::default();
        let worker = || acp::Worker {
            answers: mpsc::channel().0,
            events: mpsc::channel().1,
        };
        let mut p = Panel {
            focus_editor: true,
            question: "дальше".into(),
            project: Some(project::Project {
                accepting: true,
                session: Some("root".into()),
                worker: Some(worker()),
                aside: Some(aside::Aside::new("root".into(), "почему?".into(), worker())),
                ..Default::default()
            }),
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Escape, Modifiers::NONE)]).0,
            None
        );
        assert!(p.project.as_ref().unwrap().aside.is_none());
        assert!(p.project_busy());
        assert_eq!(p.question, "дальше");
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Escape, Modifiers::NONE)]).0,
            Some(Action::Cancel)
        );
    }

    #[test]
    fn alt_enter_steers_and_plain_enter_queues_in_project() {
        let ctx = Context::default();
        let mut p = Panel {
            question: "проверь ещё раз".into(),
            focus_editor: true,
            project: Some(project::Project {
                accepting: true,
                session: Some("root".into()),
                worker: Some(acp::Worker {
                    answers: mpsc::channel().0,
                    events: mpsc::channel().1,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::ALT)]).0,
            None
        );
        p.project
            .as_mut()
            .unwrap()
            .steering
            .status("turn".into(), 0, 0);
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::ALT)]).0,
            Some(Action::SteerProject)
        );
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::NONE)]).0,
            Some(Action::Submit)
        );
        assert_eq!(p.question, "проверь ещё раз");
    }

    #[test]
    fn click_places_cursor_and_drag_selects() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            question: "проверка мыши".into(),
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        let start = pos2(19., 483.);
        let end = pos2(220., 483.);
        let pointer = |pos, pressed| Event::PointerButton {
            pos,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        frame(
            &ctx,
            &mut p,
            vec![Event::PointerMoved(start), pointer(start, true)],
        );
        frame(&ctx, &mut p, vec![Event::PointerMoved(end)]);
        frame(&ctx, &mut p, vec![pointer(end, false)]);
        assert_eq!(frame(&ctx, &mut p, vec![Event::Cut]).1, "проверка мыши");
        assert!(p.question.is_empty());
        frame(&ctx, &mut p, vec![key(Key::Z, Modifiers::COMMAND)]);
        assert_eq!(p.question, "проверка мыши");
    }

    #[test]
    #[ignore = "tests/rook_paths.py"]
    fn project_path_hints_round_trip() {
        let root = std::env::var("RTERM_TEST_PROJECT").unwrap();
        let (_tx, cancel) = mpsc::channel();
        let profiles: Vec<project::Remote> =
            serde_json::from_str(&call(&["acp", "--ssh-profiles"], vec![], &cancel).unwrap())
                .unwrap();
        for kind in ["local", "remote"] {
            let ctx = Context::default();
            let mut p = Panel {
                focus_editor: true,
                ..Default::default()
            };
            if kind == "remote" {
                p.select_remote("lab", profiles.clone());
            } else {
                p.project = Some(project::Project {
                    cwd: root.clone(),
                    ..Default::default()
                });
            }
            frame(&ctx, &mut p, vec![]);
            frame(&ctx, &mut p, vec![Event::Text("сравни @пров".into())]);
            assert!(p.suggestions.open, "{}", p.question);
            let start = Instant::now();
            while p.project.as_ref().unwrap().paths.loading() {
                assert!(start.elapsed().as_secs() < 20);
                frame(&ctx, &mut p, vec![]);
                std::thread::sleep(Duration::from_millis(10));
            }
            let rows = choices(&p);
            assert_eq!(rows.len(), 1, "{rows:?}");
            assert_eq!(rows[0].label(), format!("{kind}/проверка 1.txt"));
            assert_eq!(
                frame(&ctx, &mut p, vec![key(Key::Tab, Modifiers::NONE)]).0,
                None
            );
            assert_eq!(p.question, format!("сравни @\"{kind}/проверка 1.txt\" "));
            frame(
                &ctx,
                &mut p,
                vec![
                    key(Key::A, Modifiers::COMMAND),
                    Event::Text("@folder ".into()),
                ],
            );
            assert!(p.suggestions.open);
            let rows = choices(&p);
            assert!(rows.iter().all(|s| s.label().ends_with('/')), "{rows:?}");
            assert_eq!(
                frame(
                    &ctx,
                    &mut p,
                    vec![
                        key(Key::ArrowDown, Modifiers::NONE),
                        key(Key::Enter, Modifiers::NONE)
                    ]
                )
                .0,
                None
            );
            assert_eq!(p.question, format!("@folder {kind}/ "));
            assert!(p.project.as_ref().unwrap().session.is_none());
            assert!(!p.project_busy());
        }
    }

    #[test]
    fn recall_filters_without_sending_or_changing_the_live_turn() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            question: "черновик".into(),
            sent: "живой запрос".into(),
            project: Some(project::Project {
                session: Some("root".into()),
                prompt_log: true,
                accepting: true,
                worker: Some(acp::Worker {
                    answers: mpsc::channel().0,
                    events: mpsc::channel().1,
                }),
                ..Default::default()
            }),
            ..Default::default()
        };
        let target = p.project.as_ref().unwrap().plan_target().unwrap();
        for (session, text) in [
            ("root", "Лог 1"),
            ("root", "Лог 2"),
            ("root", "Лог 1"),
            ("other", "Лог 3"),
        ] {
            p.history.push_back(Turn {
                journal: Some(transcript::Journal {
                    target: project_plan::Target {
                        session: session.into(),
                        ..target.clone()
                    },
                    calls: vec![],
                }),
                question: format!("{text}\n+ file · 5 bytes"),
                prompt_bytes: Some(text.len()),
                ..Default::default()
            });
        }
        frame(&ctx, &mut p, vec![]);
        for event in [
            key(Key::R, Modifiers::CTRL),
            key(Key::Escape, Modifiers::NONE),
        ] {
            assert_eq!(frame(&ctx, &mut p, vec![event]).0, None);
        }
        assert!(p.recall.is_none());
        assert_eq!(p.question, "черновик");
        for event in [
            key(Key::R, Modifiers::CTRL),
            Event::Text("лОГ".into()),
            key(Key::ArrowDown, Modifiers::NONE),
            key(Key::Enter, Modifiers::NONE),
        ] {
            assert_eq!(frame(&ctx, &mut p, vec![event]).0, None);
        }
        assert_eq!(p.question, "Лог 2");
        assert_eq!(p.sent, "живой запрос");
        assert!(p.project_busy());
        frame(&ctx, &mut p, vec![Event::Text("!".into())]);
        assert_eq!(p.question, "Лог 2!");
    }

    #[test]
    fn recall_up_only_opens_in_empty_composer() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            sent: "один\nдва".into(),
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        for k in [Key::ArrowUp, Key::Enter, Key::ArrowUp] {
            assert_eq!(frame(&ctx, &mut p, vec![key(k, Modifiers::NONE)]).0, None);
        }
        assert_eq!(p.question, "один\nдва");
        assert!(p.recall.is_none());
    }

    #[test]
    fn suggestions_filter_scroll_and_fill_without_submitting() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        assert!(!p.suggestions.open);
        for _ in 0..6 {
            frame(&ctx, &mut p, vec![key(Key::ArrowDown, Modifiers::NONE)]);
        }
        assert_eq!(p.suggestions.selected, Some(5));
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::NONE)]).0,
            None
        );
        assert_eq!(p.question, PROMPTS[5]);
        assert!(!p.suggestions.open);
        frame(
            &ctx,
            &mut p,
            vec![key(Key::A, Modifiers::COMMAND), Event::Text("КАК".into())],
        );
        assert!(p.suggestions.open);
        assert!(matches_for(&p.question).len() >= 3);
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Escape, Modifiers::NONE)]).0,
            None
        );
        assert!(!p.suggestions.open);
        assert_eq!(p.question, "КАК");
        assert!(matches_for("как\n").is_empty());
    }
    #[test]
    fn click_opens_hints_and_tab_inserts_first_match() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        let pos = pos2(45., 482.);
        for pressed in [true, false] {
            frame(
                &ctx,
                &mut p,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
        assert!(p.suggestions.open);
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Tab, Modifiers::NONE)]).0,
            None
        );
        assert_eq!(p.question, PROMPTS[0]);
    }

    #[test]
    fn pointer_picks_a_prompt_without_sending_it() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            ..Default::default()
        };
        p.suggestions.open = true;
        frame(&ctx, &mut p, vec![]);
        let pos = pos2(34., 376.);
        for pressed in [true, false] {
            assert_eq!(
                frame(
                    &ctx,
                    &mut p,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            pressed,
                            button: PointerButton::Primary,
                            modifiers: Modifiers::NONE
                        }
                    ]
                )
                .0,
                None
            );
        }
        assert_eq!(p.question, PROMPTS[1]);
        assert!(!p.suggestions.open);
    }

    #[test]
    fn current_command_requires_click_to_run() {
        let ctx = Context::default();
        let mut p = Panel {
            sent: "Проверь время".into(),
            proposal: Some("uptime".into()),
            answer: "uptime".into(),
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        assert!(p.review_visible);
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::CTRL)]).0,
            Some(Action::Insert)
        );
        let pos = pos2(110., 111.);
        let click = |pressed| Event::PointerButton {
            pos,
            pressed,
            button: PointerButton::Primary,
            modifiers: Modifiers::NONE,
        };
        frame(&ctx, &mut p, vec![Event::PointerMoved(pos), click(true)]);
        assert_eq!(frame(&ctx, &mut p, vec![click(false)]).0, Some(Action::Run));
        p.finish_turn("Отправлено на выполнение");
        frame(&ctx, &mut p, vec![click(true)]);
        assert_eq!(frame(&ctx, &mut p, vec![click(false)]).0, None);
    }

    #[test]
    fn editing_during_a_request_keeps_the_job_and_next_draft() {
        let ctx = Context::default();
        let (tx, result) = mpsc::channel();
        let (stop, cancel) = mpsc::channel();
        let mut p = Panel {
            job: Some(Job {
                result,
                _cancel: stop,
            }),
            sent: "previous".into(),
            focus_editor: true,
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        frame(&ctx, &mut p, vec![Event::Text("следующий вопрос".into())]);
        assert_eq!(cancel.try_recv(), Err(mpsc::TryRecvError::Empty));
        tx.send(Ok(Reply::Text("done".into()))).unwrap();
        p.poll();
        assert_eq!(p.answer, "done");
        assert_eq!(p.question, "следующий вопрос");
    }

    #[test]
    fn drafting_does_not_authorize_or_discard_a_proposal() {
        let ctx = Context::default();
        let mut p = Panel {
            focus_editor: true,
            proposal: Some("uptime".into()),
            answer: "uptime".into(),
            ..Default::default()
        };
        frame(&ctx, &mut p, vec![]);
        assert!(p.review_visible);
        frame(&ctx, &mut p, vec![Event::Text("x".into())]);
        assert!(p.proposal.is_some());
        assert_eq!(
            frame(&ctx, &mut p, vec![key(Key::Enter, Modifiers::CTRL)]).0,
            None
        );
    }
}
