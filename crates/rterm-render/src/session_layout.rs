//! Flat postorder records keep the session parser independent of split depth.
//! Validate the entire layout before spawning any PTY. Keep original DFS
//! ordinals through failed spawns so a sibling cannot inherit their chats.
use super::{tree::Tree, App, Pane, RestoredTab, SplitDir, Tab};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const MAX_SESSION_PANES: usize = 256;

#[derive(Serialize, Deserialize)]
enum Source {
    Local(Option<String>),
    Tmux(String),
}
#[derive(Serialize, Deserialize)]
enum Node {
    Pane(Source),
    Horizontal(f32),
    Vertical(f32),
}
#[derive(Serialize, Deserialize, Default)]
struct Layout {
    nodes: Vec<Node>,
    focus: usize,
    zoomed: bool,
}

impl Layout {
    fn capture<T>(
        tree: &Tree<T>,
        focus: usize,
        zoomed: bool,
        source: impl Fn(&T) -> Source,
    ) -> Self {
        let mut nodes = vec![];
        let mut stack = vec![(tree, false)];
        while let Some((tree, visited)) = stack.pop() {
            match tree {
                Tree::Leaf(p) => nodes.push(Node::Pane(source(p))),
                Tree::Split { a, b, .. } if !visited => {
                    stack.extend([(tree, true), (b, false), (a, false)]);
                }
                Tree::Split { dir, ratio, .. } => nodes.push(match dir {
                    SplitDir::Horizontal => Node::Horizontal(*ratio),
                    SplitDir::Vertical => Node::Vertical(*ratio),
                }),
                Tree::Hole => unreachable!("session saved during tree mutation"),
            }
        }
        Self {
            nodes,
            focus,
            zoomed,
        }
    }

    fn decode(raw: &str, extra: &mut usize) -> Option<Self> {
        let layout: Self = serde_json::from_str(raw).ok()?;
        if layout.nodes.len() > 2 * (*extra + 1) - 1 {
            return None;
        }
        let mut depth = 0;
        let mut panes = 0;
        for node in &layout.nodes {
            match node {
                Node::Pane(_) => {
                    depth += 1;
                    panes += 1;
                }
                Node::Horizontal(r) | Node::Vertical(r) => {
                    if depth < 2 || !(0.05..=0.95).contains(r) {
                        return None;
                    }
                    depth -= 1;
                }
            }
        }
        if depth != 1 || layout.focus >= panes {
            return None;
        }
        *extra -= panes - 1;
        Some(layout)
    }

    fn spawn<T>(
        self,
        mut open: impl FnMut(usize, Source) -> Option<T>,
    ) -> Option<(Tree<T>, Vec<bool>, bool)> {
        let mut stack = vec![];
        let mut index = 0;
        let mut focused = None;
        let mut count = 0;
        for node in self.nodes {
            match node {
                Node::Pane(source) => {
                    let pane = open(index, source);
                    if pane.is_some() {
                        if index == self.focus {
                            focused = Some(count);
                        }
                        count += 1;
                    }
                    stack.push(pane.map(Tree::Leaf));
                    index += 1;
                }
                Node::Horizontal(ratio) | Node::Vertical(ratio) => {
                    let b = stack.pop()?;
                    let a = stack.pop()?;
                    stack.push(match (a, b) {
                        (Some(a), Some(b)) => Some(Tree::Split {
                            dir: if matches!(node, Node::Horizontal(_)) {
                                SplitDir::Horizontal
                            } else {
                                SplitDir::Vertical
                            },
                            ratio,
                            a: Box::new(a),
                            b: Box::new(b),
                        }),
                        (a, b) => a.or(b),
                    });
                }
            }
        }
        let tree = stack.pop()??;
        let path = tree.leaf_paths().into_iter().nth(focused.unwrap_or(0))?;
        Some((tree, path, self.zoomed && focused.is_some() && count > 1))
    }
}

fn source(p: &Pane) -> Source {
    if let Some(key) = &p.tmux_key {
        return Source::Tmux(key.clone());
    }
    Source::Local(
        p.terminal
            .lock()
            .ok()
            .and_then(|t| t.cwd().map(String::from))
            .or_else(|| super::pid_cwd_fallback(p.io.process_id())),
    )
}

impl Tab {
    pub(super) fn write_layout(&self, out: &mut String) {
        use super::toml_escape_basic_string as escape;
        let focus = self.focused_index().unwrap_or(0);
        let layout = Layout::capture(&self.tree, focus, self.zoomed, source);
        // Keep the focused pane readable by older versions and for recovery.
        match layout
            .nodes
            .iter()
            .filter_map(|n| if let Node::Pane(p) = n { Some(p) } else { None })
            .nth(focus)
        {
            Some(Source::Tmux(k)) => out.push_str(&format!("tmux_key = \"{}\"\n", escape(k))),
            Some(Source::Local(Some(c))) => out.push_str(&format!("cwd = \"{}\"\n", escape(c))),
            _ => {}
        }
        if layout.nodes.len() > 1 {
            if let Ok(raw) = serde_json::to_string(&layout) {
                out.push_str(&format!("layout_v1 = \"{}\"\n", escape(&raw)));
            }
        }
    }
}

impl App {
    pub(super) fn restore_tab(
        &mut self,
        entry: &RestoredTab,
        extra: &mut usize,
        targets: &mut HashMap<String, u64>,
    ) -> bool {
        let layout = entry
            .layout_v1
            .as_deref()
            .and_then(|raw| Layout::decode(raw, extra));
        let fallback = layout.is_none() && entry.layout_v1.is_some();
        let layout = layout.unwrap_or_else(|| Layout {
            nodes: vec![Node::Pane(match &entry.tmux_key {
                Some(key) => Source::Tmux(key.clone()),
                None => Source::Local(entry.cwd.clone()),
            })],
            ..Default::default()
        });
        let mut directories = HashMap::new();
        let Some((tree, path, zoomed)) = layout.spawn(|i, source| {
            let pane = match source {
                Source::Tmux(key) => self
                    .spawner
                    .restore_tmux(&key)
                    .map_err(|e| tracing::warn!("skipping saved SSH session: {e}"))
                    .ok()?,
                Source::Local(cwd) => {
                    let p = self.spawn_pane(cwd.as_deref())?;
                    directories.insert(p.uid, cwd);
                    p
                }
            };
            if let Some(key) = &entry.chat_key {
                if !fallback {
                    targets.insert(format!("{key}-{i}"), pane.uid);
                }
            }
            Some(pane)
        }) else {
            return false;
        };
        let pane = tree.leaf_at(&path).expect("restored focus");
        if let Some(key) = &entry.chat_key {
            targets.insert(key.clone(), pane.uid);
        }
        let cwd = directories.remove(&pane.uid).flatten();
        self.push_tab_tree(tree, path, zoomed, cwd.as_deref());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tests::{test_pane, test_tab};

    #[test]
    fn nested_layout_preserves_focus_zoom_and_original_pane_numbers() {
        let local = test_pane("left");
        local
            .terminal
            .lock()
            .unwrap()
            .advance(b"\x1b]7;file:///tmp/work\x07");
        let mut ssh = test_pane("server");
        ssh.tmux_key = Some("lab".into());
        let mut tree = Tree::new(local);
        tree.split_leaf(&[], ssh, SplitDir::Horizontal, 0.31);
        tree.split_leaf(&[true], test_pane("bottom"), SplitDir::Vertical, 0.72);
        let mut tab = test_tab(tree, vec![true, true]);
        tab.zoomed = true;
        let mut out = String::new();
        tab.write_layout(&mut out);
        let raw: String = serde_json::from_str(out.split_once("layout_v1 = ").unwrap().1).unwrap();
        let mut budget = 2;
        let layout = Layout::decode(&raw, &mut budget).unwrap();
        assert_eq!(budget, 0);
        let (tree, path, zoomed) = layout
            .spawn(|i, p| {
                match (i, p) {
                    (0, Source::Local(Some(s))) => assert_eq!(s, "/tmp/work"),
                    (1, Source::Tmux(s)) => assert_eq!(s, "lab"),
                    (2, Source::Local(None)) => (),
                    _ => panic!("wrong session source"),
                }
                Some(i)
            })
            .unwrap();
        assert!(zoomed);
        assert_eq!(path, vec![true, true]);
        assert_eq!(tree.split_info(&[]), Some((SplitDir::Horizontal, 0.31)));
        assert_eq!(tree.split_info(&[true]), Some((SplitDir::Vertical, 0.72)));

        let (tree, path, zoomed) = Layout::decode(&raw, &mut 2)
            .unwrap()
            .spawn(|i, _| (i != 1).then_some(i))
            .unwrap();
        assert!(zoomed);
        assert_eq!(path, vec![true]);
        assert_eq!(tree.leaf_at(&path), Some(&2));
        let (_, path, zoomed) = Layout::decode(&raw, &mut 2)
            .unwrap()
            .spawn(|i, _| (i != 2).then_some(i))
            .unwrap();
        assert!(!zoomed);
        assert_eq!(path, vec![false]);
        assert!(Layout::decode(&raw, &mut 1).is_none());
    }

    #[test]
    fn malformed_layout_never_charges_the_spawn_budget() {
        let mut extra = 255;
        for nodes in [
            r#"[]"#,
            r#"[{"Horizontal":0.5}]"#,
            r#"[{"Pane":{"Local":null}},{"Pane":{"Local":null}}]"#,
            r#"[{"Pane":{"Local":null}},{"Pane":{"Local":null}},{"Vertical":1.1}]"#,
        ] {
            let raw = format!(r#"{{"nodes":{nodes},"focus":0,"zoomed":false}}"#);
            assert!(Layout::decode(&raw, &mut extra).is_none());
            assert_eq!(extra, 255);
        }
    }
}
