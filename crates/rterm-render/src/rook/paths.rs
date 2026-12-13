//! Project path hints. Only an explicit selection edits the composer.
use super::{
    acp::{self, Event, Request},
    project::Remote,
};
use serde_json::json;
use std::{
    sync::mpsc::TryRecvError,
    time::{Duration, Instant},
};

#[derive(Clone, Debug)]
pub(super) enum Choice {
    Prompt(&'static str),
    Path(String),
    Status(String),
}
impl Choice {
    pub fn label(&self) -> &str {
        match self {
            Self::Prompt(s) => s,
            Self::Path(s) | Self::Status(s) => s,
        }
    }
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    File,
    Folder,
    Inline,
}
#[derive(Clone, Debug, PartialEq, Eq)]
struct Fragment {
    start: usize,
    end: usize,
    kind: Kind,
    query: String,
}
fn fragment(text: &str, cursor: usize) -> Option<Fragment> {
    let end = text
        .char_indices()
        .nth(cursor)
        .map_or(text.len(), |(i, _)| i);
    let prefix = &text[..end];
    if text[end..].starts_with(|c: char| !c.is_whitespace()) {
        return None;
    }
    for (command, kind) in [("@file ", Kind::File), ("@folder ", Kind::Folder)] {
        if let Some(q) = prefix.strip_prefix(command) {
            if !q.contains(['\n', '\r']) && !q.ends_with(' ') {
                return Some(Fragment {
                    start: command.len(),
                    end,
                    kind,
                    query: q.to_lowercase(),
                });
            }
        }
    }
    let word = prefix.split_whitespace().next_back()?;
    if prefix.ends_with(char::is_whitespace)
        || !word.starts_with('@')
        || word[1..].contains(['@', '"'])
    {
        return None;
    }
    let start = end - word.len();
    if start == 0
        && (word == "@"
            || [
                "@file",
                "@folder",
                "@git",
                "@selection",
                "@screen",
                "@tab",
                "@last",
            ]
            .iter()
            .any(|cmd| cmd.starts_with(word)))
    {
        return None;
    }
    if text.starts_with('/') && !text.starts_with("/plan ") && !text.starts_with("/review ") {
        return None;
    }
    Some(Fragment {
        start,
        end,
        kind: Kind::Inline,
        query: word[1..].to_lowercase(),
    })
}

#[derive(Default)]
pub(super) struct Index {
    worker: Option<acp::Worker>,
    loaded: Option<Instant>,
    paths: Vec<(String, String)>,
    error: Option<String>,
    partial: bool,
    current: Option<Fragment>,
    rows: Vec<Choice>,
}
impl Index {
    pub fn choices(&self) -> Option<Vec<Choice>> {
        self.current.as_ref().map(|_| self.rows.clone())
    }
    pub fn close(&mut self) {
        self.current = None;
        self.rows.clear();
    }
    pub fn active(&self) -> bool {
        self.current.is_some()
    }
    pub fn loading(&self) -> bool {
        self.worker.is_some()
    }
    pub fn update(&mut self, text: &str, cursor: usize, cwd: &str, remote: Option<&Remote>) {
        let Some(frag) = fragment(text, cursor) else {
            self.close();
            return;
        };
        if self.worker.is_none()
            && self.loaded.map_or(true, |t| {
                t.elapsed() > Duration::from_secs(if self.error.is_some() { 3 } else { 30 })
            })
        {
            self.worker = Some(acp::start(
                cwd.into(),
                remote.cloned(),
                None,
                Request::Report(json!({"action":"paths"})),
                None,
            ));
            self.error = None;
        }
        self.current = Some(frag);
        self.filter();
    }
    pub fn poll(&mut self) {
        let Some(worker) = &self.worker else { return };
        let result = match worker.events.try_recv() {
            Err(TryRecvError::Empty) => return,
            Ok(Event::Report(report))
                if report["kind"] == "paths"
                    && report["paths"].as_array().is_some_and(|p| p.len() <= 8192) =>
            {
                Ok(report)
            }
            Ok(Event::Done(Err(error))) => Err(error),
            _ => Err("Не удалось получить список файлов".into()),
        };
        self.worker = None;
        self.loaded = Some(Instant::now());
        self.paths.clear();
        match result {
            Ok(report) => {
                self.partial = report["complete"] != true;
                for name in report["paths"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .filter_map(|s| s.as_str())
                {
                    if valid(name) {
                        self.paths.push((name.into(), name.to_lowercase()));
                    }
                }
            }
            Err(error) => self.error = Some(error),
        }
        self.filter();
    }
    fn filter(&mut self) {
        self.rows.clear();
        let Some(f) = &self.current else { return };
        if self.loading() {
            self.rows.push(Choice::Status("Ищу файлы проекта…".into()));
            return;
        }
        if let Some(e) = &self.error {
            self.rows.push(Choice::Status(e.clone()));
            return;
        }
        let mut matches = Vec::new();
        for (path, lower) in &self.paths {
            let folder = path.ends_with('/');
            if (f.kind == Kind::File && folder) || (f.kind == Kind::Folder && !folder) {
                continue;
            }
            let name = lower.trim_end_matches('/').rsplit('/').next().unwrap_or("");
            let rank = if name == f.query {
                0
            } else if name.starts_with(&f.query) {
                1
            } else if name.contains(&f.query) {
                2
            } else if lower.contains(&f.query) {
                3
            } else {
                continue;
            };
            matches.push((rank, path.chars().count(), path));
        }
        matches.sort_unstable();
        self.rows.extend(
            matches
                .iter()
                .take(64)
                .map(|(_, _, s)| Choice::Path((*s).clone())),
        );
        if matches.len() > 64 || self.partial {
            self.rows
                .push(Choice::Status("Показана часть файлов проекта".into()));
        } else if matches.is_empty() {
            self.rows.push(Choice::Status("Совпадений нет".into()));
        }
    }
    pub fn insert(&mut self, text: &mut String, cursor: usize, path: &str) -> Option<usize> {
        let f = self.current.as_ref()?;
        if fragment(text, cursor).as_ref() != Some(f)
            || !self
                .rows
                .iter()
                .any(|c| matches!(c,Choice::Path(s) if s==path))
        {
            return None;
        }
        let path_text = if path.contains([' ', '"']) {
            serde_json::to_string(path).ok()?
        } else {
            path.to_owned()
        };
        let mut replacement = match f.kind {
            Kind::Inline if f.start == 0 => format!(
                "{} {path_text}",
                if path.ends_with('/') {
                    "@folder"
                } else {
                    "@file"
                }
            ),
            Kind::Inline => format!("@{path_text}"),
            _ => path_text,
        };
        if text[f.end..].is_empty() {
            replacement.push(' ');
        }
        let at = text[..f.start].chars().count() + replacement.chars().count();
        if at + text[f.end..].chars().count() > 4096 {
            return None;
        }
        text.replace_range(f.start..f.end, &replacement);
        self.close();
        Some(at)
    }
}
fn valid(path: &str) -> bool {
    !path.is_empty()
        && path.len() <= 1025
        && !path.contains('\\')
        && !path
            .chars()
            .any(|c| c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}'))
        && path
            .strip_suffix('/')
            .unwrap_or(path)
            .split('/')
            .all(|part| !part.is_empty() && !part.starts_with('.'))
}

#[cfg(test)]
mod tests {
    use super::*;
    fn index() -> Index {
        Index {
            loaded: Some(Instant::now()),
            paths: [
                "src/",
                "src/main.rs",
                "README.md",
                "other/main copy.rs",
                "src/test.rs",
            ]
            .into_iter()
            .map(|s| (s.to_owned(), s.to_lowercase()))
            .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn path_boundaries_and_inline_cursor_are_preserved() {
        for name in [
            "/etc/passwd",
            "..",
            "a/../b",
            "./f",
            ".git/config",
            "src/\nfile",
            "folder//",
            "C:\\item",
            "a\u{202e}b",
        ] {
            assert!(!valid(name), "{name}");
        }
        for s in [
            "a@b",
            "/btw @main",
            "@screen",
            "@tab",
            "@file",
            "@selection",
            "@@",
        ] {
            assert!(fragment(s, s.chars().count()).is_none(), "{s}");
        }
        let mut i = index();
        let mut text = "сравни\n@mai и @test".to_owned();
        let at = "сравни\n@mai".chars().count();
        i.update(&text, at, "", None);
        assert_eq!(i.rows[0].label(), "src/main.rs");
        assert!(i.insert(&mut text, at, "src/test.rs").is_none());
        let next = i.insert(&mut text, at, "other/main copy.rs").unwrap();
        assert_eq!(text, "сравни\n@\"other/main copy.rs\" и @test");
        assert_eq!(next, "сравни\n@\"other/main copy.rs\"".chars().count());
    }

    #[test]
    fn command_paths_filter_by_kind_and_never_implicitly_submit() {
        for (mut text, expected) in [
            ("@file src".to_owned(), "src/main.rs"),
            ("@folder sr".to_owned(), "src/"),
            ("@mai".to_owned(), "src/main.rs"),
        ] {
            let at = text.chars().count();
            let mut i = index();
            i.update(&text, at, "", None);
            assert_eq!(i.rows[0].label(), expected);
            i.insert(&mut text, at, expected).unwrap();
            assert!(text.starts_with(if expected.ends_with('/') {
                "@folder "
            } else {
                "@file "
            }));
            assert!(!i.active());
        }
    }
}
