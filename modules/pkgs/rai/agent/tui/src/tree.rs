use std::collections::HashSet;

use rai_tree::{ForkKind, NodeId, NodeKind, NodeStatus, NodeSummary, StopReason, ToolState};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};

use crate::{app::App, text::truncate};

const MAX_CHILDREN: usize = 8;
const MAX_GRANDCHILDREN: usize = 4;
const MAX_ANCESTORS: usize = 3;

enum Row {
    Text(String),
    Ancestor(NodeId),
    Item {
        id: NodeId,
        prefix: String,
        selected: bool,
        parent: Option<NodeId>,
    },
}

fn status_span(status: NodeStatus, stop: Option<StopReason>, kind: NodeKind) -> Span<'static> {
    match status {
        NodeStatus::Streaming | NodeStatus::RunningTools => {
            Span::styled("● ", Style::default().fg(Color::Yellow))
        }
        NodeStatus::Error => Span::styled("✗ ", Style::default().fg(Color::Red)),
        NodeStatus::Aborted => Span::styled("◌ ", Style::default().fg(Color::Yellow)),
        NodeStatus::Complete if kind == NodeKind::User => {
            Span::styled("› ", Style::default().fg(Color::Cyan))
        }
        NodeStatus::Complete if stop == Some(StopReason::Length) => {
            Span::styled("… ", Style::default().fg(Color::Yellow))
        }
        NodeStatus::Complete => Span::styled("✓ ", Style::default().fg(Color::Green)),
    }
}

fn tool_mark(state: ToolState) -> &'static str {
    match state {
        ToolState::Ok => "✓",
        ToolState::Error => "✗",
        ToolState::Pending => "…",
    }
}

impl App {
    fn ensure_tree_sel(&mut self) -> Option<NodeId> {
        if let Some(sel) = &self.tree_sel {
            return Some(sel.clone());
        }
        let top = self.children_of(None)?;
        let last = top.last()?.clone();
        self.tree_sel = Some(last.clone());
        Some(last)
    }

    fn tree_skeleton(&mut self, sel: &NodeId) -> Vec<Row> {
        let mut rows = vec![];
        let parent = self.tree_parent(sel);

        if let Some(ancestors) = self.ancestors(sel) {
            let list: Vec<NodeId> = ancestors
                .into_iter()
                .filter(|id| id != sel)
                .filter(|id| {
                    self.detailed
                        || self
                            .cache
                            .nodes
                            .get(id)
                            .is_some_and(|s| s.kind == NodeKind::User)
                })
                .collect();
            let shown = list.len().min(MAX_ANCESTORS);
            if list.len() > shown {
                rows.push(Row::Text(format!("⋮ {} more", list.len() - shown)));
            }
            for id in &list[list.len() - shown..] {
                rows.push(Row::Ancestor(id.clone()));
            }
        }

        let parent_item = parent.clone().flatten();
        let mut siblings = match &parent {
            Some(p) => self.tree_children(p.as_ref()).unwrap_or_default(),
            None => vec![],
        };
        if !siblings.contains(sel) {
            siblings.push(sel.clone());
        }

        for (i, sib) in siblings.iter().enumerate() {
            let last = i + 1 == siblings.len();
            let selected = sib == sel;
            rows.push(Row::Item {
                id: sib.clone(),
                prefix: if last { "└─ " } else { "├─ " }.to_string(),
                selected,
                parent: parent_item.clone(),
            });
            if !selected {
                continue;
            }

            let cont = if last { "   " } else { "│  " };
            let Some(children) = self.tree_children(Some(sel)) else {
                rows.push(Row::Text(format!("{cont}└─ …")));
                continue;
            };
            let shown = children.len().min(MAX_CHILDREN);
            for (j, child) in children.iter().take(shown).enumerate() {
                let clast = j + 1 == shown && children.len() <= shown;
                rows.push(Row::Item {
                    id: child.clone(),
                    prefix: format!("{cont}{}", if clast { "└─ " } else { "├─ " }),
                    selected: false,
                    parent: Some(sel.clone()),
                });
                let gcont = format!("{cont}{}", if clast { "   " } else { "│  " });
                if let Some(grand) = self.tree_children(Some(child)) {
                    let gshown = grand.len().min(MAX_GRANDCHILDREN);
                    for (k, g) in grand.iter().take(gshown).enumerate() {
                        let glast = k + 1 == gshown && grand.len() <= gshown;
                        rows.push(Row::Item {
                            id: g.clone(),
                            prefix: format!("{gcont}{}", if glast { "└─ " } else { "├─ " }),
                            selected: false,
                            parent: Some(child.clone()),
                        });
                    }
                    if grand.len() > gshown {
                        rows.push(Row::Text(format!(
                            "{gcont}└─ … {} more",
                            grand.len() - gshown
                        )));
                    }
                }
            }
            if children.len() > shown {
                rows.push(Row::Text(format!(
                    "{cont}└─ … {} more",
                    children.len() - shown
                )));
            }
        }

        rows
    }

    pub fn tree_lines(&mut self, height: usize, width: usize) -> Vec<Line<'static>> {
        let Some(sel) = self.ensure_tree_sel() else {
            let msg = if self.cache.children.get(&None).is_some() {
                "(empty — submit a prompt to start)"
            } else {
                "loading…"
            };
            return vec![Line::from(Span::styled(
                msg,
                Style::default().fg(Color::DarkGray),
            ))];
        };

        let rows = self.tree_skeleton(&sel);
        let sel_idx = rows
            .iter()
            .position(|r| matches!(r, Row::Item { selected: true, .. }))
            .unwrap_or(0);
        let start = sel_idx
            .saturating_sub(height / 2)
            .min(rows.len().saturating_sub(height));
        let markers = self.active_markers();

        rows.into_iter()
            .skip(start)
            .take(height)
            .map(|row| match row {
                Row::Text(text) => Line::from(Span::styled(
                    truncate(&text, width),
                    Style::default().fg(Color::DarkGray),
                )),
                Row::Ancestor(id) => {
                    let label = self
                        .cache
                        .nodes
                        .get(&id)
                        .map(|s| s.label.clone())
                        .unwrap_or_else(|| "…".to_string());
                    Line::from(Span::styled(
                        truncate(&format!("↑ {label}"), width),
                        Style::default().fg(Color::DarkGray),
                    ))
                }
                Row::Item {
                    id,
                    prefix,
                    selected,
                    parent,
                } => self.item_line(&id, prefix, selected, parent.as_ref(), width, &markers),
            })
            .collect()
    }

    fn item_line(
        &mut self,
        id: &NodeId,
        prefix: String,
        selected: bool,
        parent: Option<&NodeId>,
        width: usize,
        markers: &HashSet<NodeId>,
    ) -> Line<'static> {
        let mut spans = vec![Span::styled(prefix.clone(), Style::default().fg(Color::DarkGray))];
        let budget = width.saturating_sub(crate::text::width(&prefix) + 2);

        let Some(summary) = self.cache.nodes.get(id).cloned() else {
            spans.push(Span::raw("…"));
            return Line::from(spans);
        };

        let marker = markers.contains(id) && !summary.status.is_running();

        let mut label = if self.detailed {
            spans.push(status_span(summary.status, summary.stop_reason, summary.kind));
            self.detailed_label(&summary)
        } else {
            self.compact_label(&summary, parent, &mut spans)
        };
        if marker {
            label.push_str(" ◆");
        }

        let style = if selected {
            Style::default()
                .add_modifier(Modifier::REVERSED)
                .add_modifier(Modifier::BOLD)
        } else if summary.status.is_running() {
            Style::default().fg(Color::Yellow)
        } else {
            Style::default()
        };
        spans.push(Span::styled(truncate(&label, budget), style));
        Line::from(spans)
    }

    fn detailed_label(&self, s: &NodeSummary) -> String {
        let mut label = if s.label.is_empty() && s.kind == NodeKind::Turn {
            "(no text)".to_string()
        } else {
            s.label.clone()
        };
        for tool in &s.tools {
            label.push_str(&format!(" · {} {}", tool.label, tool_mark(tool.state)));
        }
        if let Some(error) = &s.error {
            label.push_str(&format!(" · {error}"));
        }
        label
    }

    fn compact_label(
        &mut self,
        s: &NodeSummary,
        parent: Option<&NodeId>,
        spans: &mut Vec<Span<'static>>,
    ) -> String {
        let exchange = self.exchange(&s.id);
        let running = self.gens.values().any(|g| g.root_user_id == s.id);

        let last = exchange
            .as_ref()
            .and_then(|e| e.chain.last())
            .and_then(|id| self.cache.nodes.get(id))
            .cloned();

        let span = match &last {
            _ if running => status_span(NodeStatus::Streaming, None, NodeKind::Turn),
            Some(l) if l.kind == NodeKind::Turn => status_span(l.status, l.stop_reason, l.kind),
            _ => Span::styled("· ", Style::default().fg(Color::DarkGray)),
        };
        spans.push(span);

        let mut label = String::new();

        if s.fork_kind == Some(ForkKind::Interior)
            && let Some(parent) = parent
            && let Some(pex) = self.cache.exchanges.get(parent)
            && let Some(fork_point) = &s.parent_id
            && let Some(pos) = pex.chain.iter().position(|id| id == fork_point)
        {
            if pos == 0 {
                label.push_str("↳ after prompt: ");
            } else {
                let tool = self
                    .cache
                    .nodes
                    .get(fork_point)
                    .and_then(|n| n.tools.last())
                    .map(|t| format!(" ({})", t.label))
                    .unwrap_or_default();
                label.push_str(&format!("↳ after turn {pos}{tool}: "));
            }
        }

        label.push_str(&s.label);

        if let Some(ex) = &exchange {
            let turns = ex.chain.len().saturating_sub(1);
            let tools: usize = ex
                .chain
                .iter()
                .filter_map(|id| self.cache.nodes.get(id))
                .map(|n| n.tools.len())
                .sum();
            if turns > 0 {
                label.push_str(&format!("  [{turns}t"));
                if tools > 0 {
                    label.push_str(&format!(" {tools}⚒"));
                }
                label.push(']');
            }
        }

        label
    }
}
