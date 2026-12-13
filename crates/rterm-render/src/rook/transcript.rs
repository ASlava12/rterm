//! Keep tool calls with the question that produced them. Stage ACP history
//! separately so an interrupted load cannot rewrite an existing chat.
use super::{acp, project, project_plan::Target, tool_activity::Call, Panel, Turn};
use serde_json::Value;
use std::collections::VecDeque;

pub(super) struct Journal {
    pub target: Target,
    pub calls: Vec<Call>,
}

impl project::Project {
    pub fn take_journal(&mut self) -> Option<Journal> {
        if !std::mem::take(&mut self.prompt_log) {
            return None;
        }
        let calls = std::mem::take(&mut self.tasks);
        Some(Journal {
            target: self.plan_target()?,
            calls,
        })
    }
}

#[derive(Default, Debug)]
struct Exchange {
    question: String,
    answer: String,
    calls: Vec<Call>,
}
#[derive(Default, Debug)]
pub(super) struct Replay {
    rows: VecDeque<Exchange>,
    user: Option<String>,
    assistant: Option<String>,
    omitted: bool,
}
fn append(target: &mut String, chunk: &str) {
    const SIZE: usize = 256 * 1024;
    if target.len() >= SIZE {
        return;
    }
    let mut end = chunk.len().min(SIZE - target.len());
    while !chunk.is_char_boundary(end) {
        end -= 1;
    }
    target.push_str(&chunk[..end]);
    if end < chunk.len() {
        target.push_str("\n… [сокращено]");
    }
}
impl Replay {
    fn row(&mut self, new: bool) -> &mut Exchange {
        if new || self.rows.is_empty() {
            if self.rows.len() >= 50 {
                self.rows.pop_front();
                self.omitted = true;
            }
            self.rows.push_back(Exchange::default());
        }
        self.rows.back_mut().unwrap()
    }
    pub fn collect(&mut self, u: &Value) -> bool {
        let id = u["messageId"].as_str().filter(|s| s.len() <= 256);
        let chunk = u["content"]["text"].as_str();
        match u["sessionUpdate"].as_str() {
            Some("user_message_chunk") => {
                let new = id.is_some() && self.user.as_deref() != id
                    || self.assistant.is_some()
                    || self.rows.back().is_some_and(|r| !r.calls.is_empty());
                self.user = id.map(str::to_owned);
                self.assistant = None;
                if let Some(text) = chunk {
                    append(&mut self.row(new).question, text);
                } else if u["content"]["type"] == "image" {
                    append(&mut self.row(new).question, "\n[Изображение]");
                }
            }
            Some("agent_message_chunk") => {
                let separate = self.assistant.as_deref() != id;
                self.assistant = id.map(str::to_owned);
                if let Some(text) = chunk {
                    let answer = &mut self.row(false).answer;
                    if separate && !answer.is_empty() {
                        append(answer, "\n\n");
                    }
                    append(answer, text);
                }
            }
            Some("tool_call" | "tool_call_update") => {
                if let Some(acp::Event::Task(call)) = acp::update(u) {
                    call.merge(&mut self.row(false).calls, usize::MAX);
                }
            }
            Some("agent_thought_chunk") => {}
            _ => return false,
        }
        true
    }
}
impl Panel {
    pub(super) fn restore_exchanges(&mut self, mut replay: Replay) {
        let Some(p) = self.project.as_mut().filter(|p| p.loading) else {
            return;
        };
        let Some(target) = p.plan_target() else {
            return;
        };
        let Some(current) = replay.rows.pop_back() else {
            return;
        };
        self.history
            .retain(|t| t.journal.as_ref().map(|j| &j.target) != Some(&target));
        for row in replay.rows {
            if self.history.len() >= 50 {
                self.history.pop_front();
            }
            self.history.push_back(Turn {
                question: row.question,
                answer: row.answer,
                journal: Some(Journal {
                    target: target.clone(),
                    calls: row.calls,
                }),
                uid: self.uid,
                ..Default::default()
            });
        }
        self.sent = current.question;
        self.answer = current.answer;
        p.tasks = current.calls;
        p.prompt_log = true;
        if replay.omitted {
            self.chat_notice = Some(
                "Показаны последние 50 запросов. Более ранние события доступны через /events."
                    .into(),
            );
        }
        self.revision = self.revision.wrapping_add(1);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    #[test]
    fn chunk_boundaries_do_not_create_messages_or_mix_tool_inputs_into_chat() {
        let mut replay = Replay::default();
        for (kind, id, text) in [
            ("user_message_chunk", "q", "Посмотри "),
            ("user_message_chunk", "q", "ошибку"),
            ("agent_thought_chunk", "private", "secret"),
            ("agent_message_chunk", "a", "Проверяю"),
            ("agent_message_chunk", "a", "."),
            ("agent_message_chunk", "b", "Готово"),
        ] {
            replay.collect(&json!({"sessionUpdate":kind,"messageId":id,"content":{"text":text}}));
        }
        replay.collect(&json!({"sessionUpdate":"tool_call_update","toolCallId":"c","content":[{"text":"private argument"}]}));
        replay.collect(&json!({"sessionUpdate":"user_message_chunk","messageId":"q2","content":{"text":"Ещё"}}));
        assert_eq!(replay.rows.len(), 2);
        assert_eq!(replay.rows[0].question, "Посмотри ошибку");
        assert_eq!(replay.rows[0].answer, "Проверяю.\n\nГотово");
        assert!(replay.rows[0].calls.is_empty());
        assert_eq!(replay.rows[1].question, "Ещё");
    }
    #[test]
    fn load_keeps_the_latest_requests() {
        let mut replay = Replay::default();
        for n in 0..55 {
            replay.collect(&json!({"sessionUpdate":"user_message_chunk","messageId":n.to_string(),"content":{"text":n.to_string()}}));
        }
        assert!(replay.omitted);
        assert_eq!(replay.rows.len(), 50);
        assert_eq!(replay.rows[0].question, "5");
    }
    #[test]
    fn archived_result_cannot_open_from_another_session() {
        let mut panel = Panel {
            sent: "test".into(),
            project: Some(project::Project {
                session: Some("one".into()),
                prompt_log: true,
                ..Default::default()
            }),
            ..Default::default()
        };
        let call=Call::parse(&json!({"toolCallId":"c","status":"completed","_meta":{"rook":{"resultSeq":1,"resultObject":"a".repeat(64)}}})).unwrap();
        let widget = call.widget;
        panel.project.as_mut().unwrap().tasks.push(call);
        panel.finish_turn("");
        panel.project.as_mut().unwrap().session = Some("two".into());
        panel.open_output(widget, false, None);
        assert!(panel.project.unwrap().viewer.is_none());
    }
}
