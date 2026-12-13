//! Navigation is local. Never send other panes' content to the provider.
use super::*;
use std::sync::LazyLock;

pub(super) struct Hit {
    pub(super) uid: u64,
    pub(super) label: String,
}

pub(super) fn query(text: &str) -> Option<String> {
    static COMMAND: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(
            r"(?ix)^\s*(?:
            /tab\b
            | (?:пожалуйста,?\s+)?
              (?:найди|покажи|перейди|переключи(?:сь)?|открой|переключайся|где)\s+
              (?:(?:мне|меня|на|во?|к|пожалуйста|мою|ту)\s+)*
              (?:вкладк[ауеи]|панел[ьи])\b
            | (?:find|show|switch\s+to|go\s+to)\s+(?:the\s+)?(?:tab|pane)\b
        )[\s,:]*
        (?:(?:где|у\s+меня|с|со|в|на|под|названием|номером|номер|идёт|
              запущен[аоы]?|работает|with|running|named)\s+)*
        (.*)$",
        )
        .unwrap()
    });
    let captures = COMMAND.captures(text)?;
    Some(
        captures[1]
            .trim_matches(|c: char| c.is_whitespace() || "«»№#\"'‘’“”?,!".contains(c))
            .to_lowercase(),
    )
}

fn score(needle: &str, title: &str, fields: &str) -> u8 {
    if title == needle {
        4
    } else if title.contains(needle) {
        3
    } else if fields.contains(needle) {
        2
    } else if needle
        .split_whitespace()
        .all(|w| fields.contains(w) || title.contains(w))
    {
        1
    } else {
        0
    }
}

impl App {
    fn tab_hits(&self, needle: &str) -> Vec<Hit> {
        let number = needle.parse::<usize>().ok();
        let mut hits = Vec::new();
        let mut best = 0;
        for (ti, tab) in self.tabs.iter().enumerate() {
            let name = tab.custom_title.as_deref().unwrap_or("").trim();
            let by_tab = needle.is_empty()
                || number == Some(ti + 1)
                || (!name.is_empty() && name.to_lowercase() == needle);
            if number.is_some() && number != Some(ti + 1) {
                continue;
            }
            for (pi, pane) in tab.panes().into_iter().enumerate() {
                if by_tab && tab.focused_index() != Some(pi) {
                    continue;
                }
                let title = pane.display_title();
                let cwd = pane
                    .terminal
                    .lock()
                    .ok()
                    .and_then(|t| t.cwd().map(str::to_owned))
                    .or_else(|| crate::pid_cwd_fallback(pane.io.process_id()))
                    .unwrap_or_default();
                let proc = pane
                    .last_foreground_process
                    .lock()
                    .ok()
                    .and_then(|v| v.clone())
                    .unwrap_or_default();
                let fields = format!("{name} {} {cwd} {proc}", pane.title).to_lowercase();
                let rank = if by_tab {
                    5
                } else {
                    score(needle, &title.to_lowercase(), &fields)
                };
                if rank == 0 && best == 0 {
                    let Some(screen) = visible_text(pane) else {
                        continue;
                    };
                    if !screen.to_lowercase().contains(needle) {
                        continue;
                    }
                }
                if rank < best {
                    continue;
                }
                if rank > best {
                    best = rank;
                    hits.clear();
                }
                let label = if name.is_empty() {
                    title
                } else {
                    format!("{name} · {title}")
                };
                let label = format!("{}:{}  {}  {}", ti + 1, pi + 1, label, cwd);
                hits.push(Hit {
                    uid: pane.uid,
                    label: label.chars().filter(|c| !c.is_control()).collect(),
                });
            }
        }
        hits
    }

    pub(super) fn find_tab(&mut self, needle: &str) {
        let hits = self.tab_hits(needle);
        let p = self.rook.as_mut().unwrap();
        p.begin_turn();
        p.hits = hits;
        match p.hits.len() {
            0 => {
                p.answer =
                    "Совпадений нет. Укажите номер вкладки, имя, каталог или текст на экране."
                        .into()
            }
            1 => self.choose_tab(0),
            _ => {}
        }
    }

    pub(crate) fn choose_tab(&mut self, index: usize) {
        let Some(hit) = self.rook.as_ref().and_then(|p| p.hits.get(index)) else {
            return;
        };
        let uid = hit.uid;
        let Some((ti, pi)) = self.find_pane_indices_by_uid(uid) else {
            let p = self.rook.as_mut().unwrap();
            p.hits.clear();
            p.answer = "Панель уже закрыта. Повторите поиск.".into();
            return;
        };
        let sent = std::mem::take(&mut self.rook.as_mut().unwrap().sent);
        self.selection = None;
        self.select_tab(ti);
        self.focus_pane_index(pi);
        self.sync_terminal_size();
        self.activate_chat(uid, None);
        let p = self.rook.as_mut().unwrap();
        if p.busy() || p.proposal.is_some() {
            self.blur_rook();
            return;
        }
        p.ensure_chat();
        p.reset();
        p.sent = sent;

        p.answer = format!(
            "Открыта вкладка {} · панель {}. Ввод в терминале.",
            ti + 1,
            pi + 1
        );
        self.blur_rook();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn only_direct_navigation_is_intercepted() {
        for (q, expected) in [
            ("Найди мне вкладку с PostgreSQL", "postgresql"),
            ("переключи меня на вкладку «Сборка»", "сборка"),
            ("перейди на вкладку №3", "3"),
            ("найди вкладку, где запущен htop", "htop"),
            ("Найди мне вкладку, где у меня запущен docker", "docker"),
            ("switch to tab logs", "logs"),
            ("/tab", ""),
        ] {
            assert_eq!(query(q).as_deref(), Some(expected));
        }
        assert!(query("как найти вкладку с логами?").is_none());
        assert!(query("найди причину ошибки").is_none());
    }
    #[test]
    fn exact_title_wins_over_substring_and_path() {
        assert!(score("api", "api", "") > score("api", "api-server", ""));
        assert!(score("api", "api-server", "") > score("api", "bash", "/src/api"));
    }
}
