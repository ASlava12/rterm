//! Terminal task bookkeeping. A paused task deliberately has no screen,
//! worker, input bytes, pending approval or permission to read the terminal.
use super::*;
use serde_json::{json, Value};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Budget {
    pub steps: usize,
    pub minutes: u64,
    pub tokens: u64,
}

impl Default for Budget {
    fn default() -> Self {
        Self {
            steps: 32,
            minutes: 15,
            tokens: 0,
        }
    }
}

impl Budget {
    pub(super) fn parse(args: &str) -> Option<Self> {
        let parts: Vec<_> = args.split_whitespace().collect();
        let [steps, minutes, tokens] = parts.as_slice() else {
            return None;
        };
        let b = Self {
            steps: steps.parse().ok()?,
            minutes: minutes.parse().ok()?,
            tokens: tokens.parse().ok()?,
        };
        ((1..=256).contains(&b.steps) && (1..=240).contains(&b.minutes) && b.tokens <= 100_000_000)
            .then_some(b)
    }
    fn describe(self) -> String {
        let tokens = if self.tokens == 0 {
            "без лимита токенов".into()
        } else {
            format!("до {} токенов", self.tokens)
        };
        format!("{} шагов · {} мин · {tokens}", self.steps, self.minutes)
    }
}

#[derive(Default, Debug, Clone, Copy)]
pub(super) struct Usage {
    input: u64,
    output: u64,
    missing: bool,
}
impl Usage {
    pub fn from_json(v: &Value) -> Self {
        match (v["input"].as_u64(), v["output"].as_u64()) {
            (Some(input), Some(output)) => Self {
                input,
                output,
                missing: false,
            },
            _ => Self {
                missing: true,
                ..Self::default()
            },
        }
    }
    fn add(&mut self, other: Self) {
        self.input = self.input.saturating_add(other.input);
        self.output = self.output.saturating_add(other.output);
        self.missing |= other.missing;
    }
    fn total(&self) -> u64 {
        self.input.saturating_add(self.output)
    }
    pub fn label(&self) -> String {
        if self.missing && self.total() == 0 {
            return "расход неизвестен".into();
        }
        format!(
            "{}{} токенов",
            if self.missing { "≥ " } else { "" },
            self.total()
        )
    }
}

pub(super) struct Paused {
    pub goal: String,
    pub updates: Vec<String>,
    pub uid: u64,
    pub remote: Option<u32>,
    pub tmux_id: Option<u64>,
    pub steps: usize,
    pub reason: String,
    pub policy: Policy,
}

#[derive(Default)]
pub(super) struct Run {
    pub budget: Budget,
    pub started: Option<Instant>,
    pub usage: Usage,
    pub counters: Option<mpsc::Receiver<Usage>>,
    pub plan: Vec<String>,
    pub done: usize,
    pub checking: bool,
    pub planning: bool,
    pub approved: bool,
    pub resumed: usize,
    pub updates: Vec<String>,
    pub steer: bool,
    pub results: std::collections::VecDeque<Value>,
    pub reads: usize,
    pub stagnant: usize,
}
impl Run {
    pub fn collect(&mut self) {
        if let Some(rx) = &self.counters {
            for u in rx.try_iter() {
                self.usage.add(u);
            }
        }
    }
    pub fn limit(&self) -> Option<&'static str> {
        if self
            .started
            .is_some_and(|s| s.elapsed() >= Duration::from_secs(self.budget.minutes * 60))
        {
            return Some("Достигнут лимит времени.");
        }
        if self.budget.tokens > 0 {
            if self.usage.missing {
                return Some("Модель не сообщила расход токенов. Контроль лимита невозможен.");
            }
            if self.usage.total() >= self.budget.tokens {
                return Some("Достигнут лимит токенов.");
            }
        }
        None
    }
    pub fn set_plan(&mut self, items: Vec<String>, done: usize) -> Result<(), String> {
        if items.is_empty()
            || items.len() > 12
            || done > items.len()
            || items.iter().any(|i| {
                i.trim().is_empty() || i.chars().count() > 140 || i.chars().any(char::is_control)
            })
        {
            return Err("Некорректный план задачи.".into());
        }
        if self.plan == items && self.done == done {
            return Err("План повторяется без изменений.".into());
        }
        self.plan = items;
        self.done = done;
        Ok(())
    }
    pub fn supports(&self, proof: &str, last: Option<&Value>, screen: &str) -> bool {
        if proof.is_empty() {
            return false;
        }
        if let Some(code) = proof.strip_prefix("exit:") {
            return last
                .and_then(|v| v["exitCode"].as_i64())
                .is_some_and(|n| n.to_string() == code);
        }
        let visible = last
            .and_then(|v| v["visibleOutput"].as_str())
            .unwrap_or(screen);
        visible.contains(proof) && screen.contains(proof)
    }
    pub fn failure(last: Option<&Value>) -> Option<String> {
        let v = last?;
        if let Some(code) = v["exitCode"].as_i64() {
            return (code != 0).then(|| format!("Код выхода {code}"));
        }
        v["errorHint"].as_str().map(str::to_owned)
    }
    pub fn record(&mut self, step: usize, result: &Value) {
        if self.results.len() >= 8 {
            self.results.pop_front();
        }
        let text = result["visibleOutput"].as_str().unwrap_or("").trim_end();
        let offset = text.char_indices().rev().nth(319).map_or(0, |(i, _)| i);
        self.results.push_back(json!({"step":step,"exitCode":result["exitCode"],"observation":result["observation"],"tail":&text[offset..]}));
    }
    pub fn enrich(&self, body: &mut Value, steps: &[String]) {
        let mut size = 0;
        let mut recent = steps
            .iter()
            .rev()
            .take(24)
            .take_while(|s| {
                size += s.len();
                size <= 12288
            })
            .collect::<Vec<_>>();
        recent.reverse();
        body["steps"] = json!(recent);
        body["progress"] = json!({"actions":steps.len(),"remaining":self.budget.steps.saturating_sub(steps.len()),"beforePause":self.resumed,"plan":self.plan,"done":self.done,"checking":self.checking});
        body["recentResults"] = json!(self.results);
        if self.resumed > 0 {
            body["resumeInstruction"]="Inspect the current state before continuing. An earlier command may still be running. Never repeat an operation with unknown outcome.".into();
        }
        body["planOnly"] = self.planning.into();
        body["planApproved"] = self.approved.into();
        body["userUpdates"] = json!(self.updates);
    }
}

// Stop short repeating command cycles. Key presses and scrolling can be
// intentionally repetitive and are checked against the screen separately.
pub(super) fn cycles(steps: &[String], next: &str) -> bool {
    let steps: Vec<_> = steps
        .iter()
        .map(|s| s.trim())
        .filter(|s| !matches!(*s, "wait_for_output" | "read_screen" | "update_plan"))
        .collect();
    if steps.last().is_some_and(|s| *s == next.trim()) {
        return true;
    }
    (2..=4).any(|n| {
        let len = steps.len();
        len + 1 >= 3 * n
            && steps[len - n].trim() == next.trim()
            && steps[len + 1 - 3 * n..len - n] == steps[len + 1 - 2 * n..]
    })
}

impl Panel {
    pub(super) fn task_command(&mut self, cmd: &str, arg: &str) -> bool {
        if self.project.is_some() {
            return false;
        }
        match cmd {
            "/budget" => {
                self.begin_turn();
                if !arg.is_empty() {
                    let Some(b) = Budget::parse(arg) else {
                        self.answer="Формат `/budget шаги минуты токены`. Шаги 1–256, минуты 1–240, токены 0–100000000. Ноль отключает лимит токенов.".into();
                        return true;
                    };
                    self.budget = b;
                }
                self.answer=format!("**Лимиты этой вкладки**\n\n{}\n\nИзменить — `/budget 32 15 0`. Расход проверяется после ответа модели.",self.budget.describe());
            }
            "/cost" => {
                self.begin_turn();
                self.answer = format!(
                    "**Последняя задача** · {}\n\nВход {} · выход {}. Расход по данным модели.",
                    self.last_usage.label(),
                    self.last_usage.input,
                    self.last_usage.output
                );
            }
            "/tasks" => {
                self.begin_turn();
                self.answer=self.paused.as_ref().map_or_else(||"Нет приостановленных задач в этой вкладке.".to_owned(),|p|format!("**Пауза** · {} шагов\n\n{}\n\n{}\n\n`/continue` — проверить текущее состояние и продолжить.",p.steps,p.goal,p.reason));
            }
            _ => return false,
        }
        true
    }

    pub(super) fn remember_task(&mut self, reason: &str) {
        let Some(s) = self.controls.as_mut() else {
            return;
        };
        s.run.collect();
        self.last_usage = s.run.usage;
        if s.policy != Policy::ReadOnly && !s.goal.is_empty() {
            self.paused = Some(Paused {
                uid: self.uid,
                goal: s.goal.clone(),
                updates: s.run.updates.clone(),
                steps: s.run.resumed + s.steps.len(),
                remote: s.remote,
                tmux_id: s.tmux_id,
                policy: s.policy,
                reason: reason.into(),
            });
        }
    }
    pub(super) fn pause_task(&mut self, reason: &str) {
        let interrupted = self
            .controls
            .as_ref()
            .is_some_and(|s| s.policy != Policy::ReadOnly);
        self.remember_task(reason);
        self.finish_turn("Задача приостановлена");
        self.answer = if interrupted && self.paused.is_some() {
            format!("{reason}\n\n`/continue` — проверить состояние и продолжить. Уже запущенные процессы могут работать.")
        } else {
            reason.into()
        };
    }
    pub(super) fn check_budget(&mut self) -> bool {
        let Some(s) = self.controls.as_mut() else {
            return true;
        };
        s.run.collect();
        if let Some(reason) = s.run.limit() {
            self.pause_task(reason);
            return false;
        }
        true
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn budgets_and_unknown_usage() {
        assert_eq!(Budget::parse("32 15 0"), Some(Budget::default()));
        for invalid in ["0 1 0", "3 0 0", "512 2 3", "10 2", "10 3 -5"] {
            assert!(Budget::parse(invalid).is_none());
        }
        let mut run = Run {
            budget: Budget::parse("5 1 100").unwrap(),
            ..Default::default()
        };
        run.usage
            .add(Usage::from_json(&json!({"input":75,"output":25})));
        assert!(run.limit().is_some());
        run.budget.tokens = 101;
        assert!(run.limit().is_none());
        run.usage.add(Usage::from_json(&Value::Null));
        assert!(run.limit().is_some());
        run.budget.tokens = 0;
        run.started = Some(Instant::now() - Duration::from_secs(61));
        assert!(run.limit().is_some());
    }
    #[test]
    fn detects_repeated_patterns_without_blocking_a_recheck() {
        let steps = ["a", "b", "a", "b", "a"].map(String::from);
        assert!(cycles(&steps, "b"));
        assert!(!cycles(&steps, "c"));
        assert!(!cycles(&steps[..3], "b"));
    }
    #[test]
    fn context_preserves_recent_outcomes_and_bounds_history() {
        let mut run = Run::default();
        for n in 1..=20 {
            run.record(n, &json!({"exitCode":n,"visibleOutput":"я".repeat(400)}));
        }
        let mut body = json!({});
        run.enrich(&mut body, &vec!["x".repeat(1024); 32]);
        assert_eq!(body["steps"].as_array().unwrap().len(), 12);
        assert_eq!(body["recentResults"][7]["exitCode"], 20);
        assert_eq!(
            body["recentResults"][0]["tail"]
                .as_str()
                .unwrap()
                .chars()
                .count(),
            320
        );
    }
}
