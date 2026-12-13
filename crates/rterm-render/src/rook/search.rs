//! Local chat navigation. Search results are transient UI, never model input.
use super::*;

pub(super) struct Hit {
    pub chat: u64,
    pub index: usize,
    pub text: String,
    pub output: Option<u64>,
}

fn excerpt(text: &str, needle: &str) -> Option<String> {
    let lower = text.to_lowercase();
    let at = lower.find(needle)?;
    let offset = lower[..at].chars().count();
    let start = offset.saturating_sub(24);
    let sample: String = text
        .chars()
        .skip(start)
        .take(100)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    Some(if start > 0 {
        format!("…{sample}")
    } else {
        sample
    })
}

impl Panel {
    fn matches(&self, needle: &str, hits: &mut Vec<Hit>) {
        if self.chat_id == 0 {
            return;
        }
        let current = (&self.sent, &self.answer, "");
        for (index, (q, a, result)) in self
            .history
            .iter()
            .map(|t| (&t.question, &t.answer, t.observation.as_str()))
            .enumerate()
            .chain([(self.history.len(), current)])
            .rev()
        {
            if hits.len() >= 50 {
                break;
            }
            if let Some(text) = [q.as_str(), a.as_str(), result]
                .into_iter()
                .find_map(|s| excerpt(s, needle))
                .or_else(|| {
                    let calls = if let Some(turn) = self.history.get(index) {
                        &turn.journal.as_ref()?.calls
                    } else {
                        &self.project.as_ref()?.tasks
                    };
                    calls
                        .iter()
                        .find_map(|c| {
                            excerpt(&c.title, needle)
                                .or_else(|| excerpt(c.output.as_deref()?, needle))
                        })
                        .map(|text| format!("Действие · {text}"))
                })
            {
                hits.push(Hit {
                    chat: self.chat_id,
                    index,
                    text,
                    output: None,
                });
            } else if let Some(output) = self.history.get(index).and_then(|t| t.output.as_ref()) {
                if let Some(sample) = excerpt(&output.text, needle) {
                    hits.push(Hit {
                        chat: self.chat_id,
                        index,
                        text: format!("Вывод · {sample}"),
                        output: Some(output.id),
                    });
                }
            }
        }
    }

    fn fork(&self, count: usize) -> Self {
        let mut branch = Self {
            uid: self.uid,
            policy: self.policy,
            budget: self.budget,
            chat_title: Some(format!(
                "{} · ветка",
                self.chat_title.as_deref().unwrap_or("Rook")
            )),
            ..Default::default()
        };
        branch.tmux_id = self.tmux_id;
        branch.ensure_chat();
        branch.inherit_layout(self);
        for t in self.history.iter().take(count) {
            branch.history.push_back(Turn {
                output: None,
                journal: None,
                tmux_id: t.tmux_id,
                uid: self.uid,
                source: t.source,
                activity: Activity::default(),
                prompt_bytes: t.prompt_bytes,
                question: t.question.clone(),
                answer: t.answer.clone(),
                command: t.command,
                waiting: None,
                exit: t.exit,
                observation: t.observation.clone(),
                status: t.status,
            });
        }
        if count > self.history.len() {
            branch.sent = self.sent.clone();
            branch.answer = self.answer.clone();
            branch.source = self.source;
            branch.finish_turn("");
        }
        branch
    }
}
impl App {
    pub(super) fn chat_command(&mut self) -> bool {
        let Some(p) = self.rook.as_ref() else {
            return false;
        };
        let input = p.question.trim();
        let (cmd, arg) = input
            .split_once(char::is_whitespace)
            .map(|(c, a)| (c, a.trim()))
            .unwrap_or((input, ""));
        match cmd {
            "/agents" if arg.is_empty() => {
                let p = self.rook.as_mut().unwrap();
                p.question = p.quick_draft.take().unwrap_or_default();
                p.overview = Some(overview::Filter::All);
                p.suggestions = Default::default();
            }
            "/find" => {
                let mut hits = Vec::new();
                if !arg.is_empty() {
                    let needle = arg.to_lowercase();
                    for panel in std::iter::once(p).chain(self.rook_background.iter().rev()) {
                        panel.matches(&needle, &mut hits);
                    }
                }
                let query = clip(arg, 48);
                let p = self.rook.as_mut().unwrap();
                p.chat_notice = None;
                p.search_results = Some((query, hits));
                p.question = p.quick_draft.take().unwrap_or_default();
                p.suggestions = Default::default();
                p.revision = p.revision.wrapping_add(1);
            }
            "/fork" if !p.busy() && p.project.is_none() => {
                let total =
                    p.history.len() + usize::from(!p.sent.is_empty() || !p.answer.is_empty());
                let count = if arg.is_empty() {
                    total
                } else {
                    arg.parse().unwrap_or(0)
                };
                if count == 0 || count > total || p.proposal.is_some() || p.planned.is_some() {
                    let p = self.rook.as_mut().unwrap();
                    p.search_results = None;
                    p.chat_notice = Some(if p.proposal.is_some() || p.planned.is_some() {
                        "Сначала завершите или отмените текущее предложение.".into()
                    } else if total == 0 {
                        "Нет сообщений для ветки.".into()
                    } else {
                        format!("Укажите номер обмена от 1 до {total}.")
                    });
                    return true;
                }
                let mut branch = p.fork(count);
                branch.chat_notice = Some(format!(
                    "Новая ветка · скопировано обменов — {count}. Оболочка общая."
                ));
                let mut old = self.rook.replace(branch).unwrap();
                old.question.clear();
                old.suggestions = Default::default();
                old.focused = false;
                old.chat_tabs.clear();
                old.search_results = None;
                old.selection = None;
                self.rook_background.push(old);
            }
            _ => return false,
        }
        true
    }
    pub(crate) fn jump_to_message(&mut self, id: u64, index: usize) {
        let output = self
            .rook
            .as_mut()
            .and_then(|p| p.search_results.take())
            .and_then(|(query, hits)| {
                let hit = hits.iter().find(|h| h.chat == id && h.index == index)?;
                Some((hit.output?, query))
            });
        self.select_chat(id);
        if let Some(p) = self.rook.as_mut().filter(|p| p.chat_id == id) {
            p.inspector = None;
            if let Some((output, query)) = output {
                p.inspect_output(output);
                if let Some(viewer) = &mut p.inspector {
                    viewer.locate(&query);
                }
            } else {
                p.jump = Some(index);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn preview_search_targets_the_original_turn_without_adding_output_to_the_prompt() {
        let mut p = Panel {
            sent: "Проверка".into(),
            project: Some(project::Project {
                session: Some("session".into()),
                prompt_log: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        p.ensure_chat();
        p.project.as_mut().unwrap().tasks.push(tool_activity::Call::parse(&serde_json::json!({"toolCallId":"id","status":"failed","title":"read file","_meta":{"rook":{"resultPreview":"Диагностика"}}})).unwrap());
        p.finish_turn("");
        p.sent = "Продолжай".into();
        let mut hits = Vec::new();
        p.matches("диагностика", &mut hits);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].index, 0);
        assert!(!request_body(&p, None).to_string().contains("Диагностика"));
    }

    #[test]
    fn output_search_is_local_and_tracks_the_immutable_result() {
        let mut p = Panel {
            share_screen: true,
            ..Default::default()
        };
        p.ensure_chat();
        p.history.push_back(Turn {
            source: Some(Source::Screen),
            command: true,
            output: terminal_output::Output::from_result(
                &serde_json::json!({"visibleOutput":"СБОЙ в журнале"}),
            ),
            ..Default::default()
        });
        let mut hits = vec![];
        p.matches("сбой", &mut hits);
        assert_eq!(hits.len(), 1);
        assert!(hits[0].text.contains("СБОЙ"));
        assert!(!request_body(&p, None).to_string().contains("СБОЙ"));
        assert!(p.fork(1).history[0].output.is_none());
        let id = hits[0].output.unwrap();
        p.history.clear();
        p.history.push_back(Turn {
            output: terminal_output::Output::from_result(
                &serde_json::json!({"visibleOutput":"other"}),
            ),
            ..Default::default()
        });
        p.inspect_output(id);
        assert!(p.inspector.is_none() && p.chat_notice.is_some());
    }

    #[test]
    fn search_and_fork_leave_the_original_untouched() {
        let mut p = Panel {
            uid: 7,
            share_screen: true,
            ..Default::default()
        };
        p.ensure_chat();
        p.sent = "ответ".into();
        p.answer = "Проверка SSH".into();
        p.source = Some(Source::Chat);
        p.finish_turn("");
        p.sent = "дальше".into();
        p.answer = "ещё проверка".into();
        let mut hits = Vec::new();
        p.matches("проверка", &mut hits);
        assert_eq!(hits.iter().map(|h| h.index).collect::<Vec<_>>(), [1, 0]);
        let branch = p.fork(1);
        assert_ne!(p.chat_id, branch.chat_id);
        assert_eq!(branch.history.len(), 1);
        assert!(!branch.share_screen && !branch.busy());
        assert_eq!(p.sent, "дальше");
        assert_eq!(
            request_body(&branch, None)["history"][0]["question"],
            "ответ"
        );
        assert_eq!(p.fork(2).history.len(), 2);
    }
}
