use rai_tree::{AssistantBlock, Body, Node, NodeId, NodeKind, NodeStatus};
use ratatui::{
    style::{Color, Modifier, Style},
    text::{Line, Span},
};
use serde_json::Value;

use crate::text::{sanitize, width, wrap};

const TOOL_OUTPUT_LINES: usize = 12;

pub struct ConvLine {
    pub line: Line<'static>,
    pub raw: String,
    pub node: Option<usize>,
}

#[derive(Default)]
pub struct Conversation {
    pub nodes: Vec<Node>,
    loaded: Option<Option<NodeId>>,
    version: u64,
    pub lines: Vec<ConvLine>,
    lines_key: Option<(u64, usize)>,
    pub scroll: usize,
    pub line: usize,
    pub jump_bottom: bool,
}

impl Conversation {
    pub fn set(&mut self, cursor: Option<NodeId>, nodes: Vec<Node>) {
        self.nodes = nodes;
        self.loaded = Some(cursor);
        self.version += 1;
    }

    pub fn loading_for(&mut self, _cursor: Option<NodeId>) {
        self.loaded = None;
    }

    pub fn is_loaded_for(&self, cursor: &Option<NodeId>) -> bool {
        self.loaded.as_ref() == Some(cursor)
    }

    pub fn is_loading(&self) -> bool {
        self.loaded.is_none()
    }

    pub fn update(&mut self, node: Node) {
        if let Some(existing) = self.nodes.iter_mut().find(|n| n.id == node.id) {
            *existing = node;
            self.version += 1;
        }
    }

    pub fn ensure_lines(&mut self, width: usize) {
        let key = (self.version, width);
        if self.lines_key == Some(key) {
            return;
        }
        self.lines = build(&self.nodes, width);
        self.lines_key = Some(key);
    }

    pub fn message_text(&self, line: usize) -> Option<String> {
        let idx = self.lines.get(line)?.node?;
        let node = self.nodes.get(idx)?;
        Some(match &node.body {
            Body::User(u) => u.text.clone(),
            Body::Turn(t) => t.text(),
        })
    }
}

struct Builder {
    lines: Vec<ConvLine>,
    width: usize,
}

impl Builder {
    fn blank(&mut self) {
        self.lines.push(ConvLine {
            line: Line::default(),
            raw: String::new(),
            node: None,
        });
    }

    fn header(&mut self, text: String, color: Color, node: usize) {
        self.lines.push(ConvLine {
            line: Line::from(Span::styled(
                format!("▍ {text}"),
                Style::default().fg(color).add_modifier(Modifier::BOLD),
            )),
            raw: text,
            node: Some(node),
        });
    }

    fn text(&mut self, text: &str, prefix: &str, prefix_style: Style, style: Style, node: usize) {
        let avail = self.width.saturating_sub(width(prefix)).max(1);
        for row in wrap(&sanitize(text), avail) {
            self.lines.push(ConvLine {
                line: Line::from(vec![
                    Span::styled(prefix.to_string(), prefix_style),
                    Span::styled(row.clone(), style),
                ]),
                raw: row,
                node: Some(node),
            });
        }
    }
}

fn tool_call_label(name: &str, arguments: &Value) -> String {
    if name == "bash"
        && let Some(command) = arguments.get("command").and_then(Value::as_str)
    {
        return format!("$ {command}");
    }
    match arguments {
        Value::String(raw) => format!("{name} {raw}"),
        other => format!("{name} {other}"),
    }
}

fn build(nodes: &[Node], width: usize) -> Vec<ConvLine> {
    let mut b = Builder {
        lines: vec![],
        width,
    };

    let dim = Style::default().fg(Color::DarkGray);
    let plain = Style::default();

    for (i, node) in nodes.iter().enumerate() {
        match &node.body {
            Body::User(u) => {
                if i > 0 {
                    b.blank();
                }
                b.header("You".to_string(), Color::Cyan, i);
                b.text(&u.text, "  ", plain, plain, i);
            }
            Body::Turn(t) => {
                let first = i == 0 || nodes[i - 1].kind() == NodeKind::User;
                if first {
                    b.blank();
                    b.header(t.model.clone(), Color::Magenta, i);
                }

                for block in &t.content {
                    match block {
                        AssistantBlock::Thinking { thinking, .. } => {
                            if !thinking.trim().is_empty() {
                                b.text(
                                    thinking.trim(),
                                    "  ┊ ",
                                    dim,
                                    dim.add_modifier(Modifier::ITALIC),
                                    i,
                                );
                            }
                        }
                        AssistantBlock::Text { text } => {
                            if !text.trim().is_empty() {
                                b.text(text.trim_matches('\n'), "  ", plain, plain, i);
                            }
                        }
                        AssistantBlock::ToolCall {
                            id,
                            name,
                            arguments,
                        } => {
                            let label = tool_call_label(name, arguments);
                            b.text(
                                &label,
                                "  ",
                                plain,
                                Style::default()
                                    .fg(Color::Yellow)
                                    .add_modifier(Modifier::BOLD),
                                i,
                            );
                            match t.tool_results.get(id) {
                                Some(result) => {
                                    let style = if result.is_error {
                                        Style::default().fg(Color::Red)
                                    } else {
                                        dim
                                    };
                                    let content = sanitize(&result.content);
                                    let all: Vec<&str> = content.lines().collect();
                                    let skip = all.len().saturating_sub(TOOL_OUTPUT_LINES);
                                    if skip > 0 {
                                        b.text(
                                            &format!("… {skip} earlier lines"),
                                            "    │ ",
                                            dim,
                                            dim.add_modifier(Modifier::ITALIC),
                                            i,
                                        );
                                    }
                                    b.text(&all[skip..].join("\n"), "    │ ", dim, style, i);
                                }
                                None if node.status == NodeStatus::RunningTools => {
                                    b.text("running…", "    ", dim, Style::default().fg(Color::Yellow), i)
                                }
                                None => {}
                            }
                        }
                    }
                }

                if let Some(error) = &t.error {
                    b.text(
                        &format!("✗ {error}"),
                        "  ",
                        plain,
                        Style::default().fg(Color::Red),
                        i,
                    );
                }

                match node.status {
                    NodeStatus::Streaming => b.text("▌", "  ", plain, Style::default().fg(Color::Yellow), i),
                    NodeStatus::Aborted => b.text("◌ aborted", "  ", plain, Style::default().fg(Color::Yellow), i),
                    _ => {}
                }
            }
        }
    }

    b.lines
}
