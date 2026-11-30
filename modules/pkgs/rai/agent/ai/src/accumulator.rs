use serde_json::Value;

use crate::{AssistantBlock, StopReason, StreamEvent, Usage};

enum Partial {
    Text(String),
    Thinking(String),
    Call {
        index: usize,
        id: String,
        name: String,
        args: String,
    },
}

#[derive(Default)]
pub struct Accumulator {
    parts: Vec<Partial>,
    pub usage: Option<Usage>,
    pub finish: Option<StopReason>,
}

impl Accumulator {
    pub fn apply(&mut self, event: StreamEvent) {
        match event {
            StreamEvent::TextDelta(delta) => match self.parts.last_mut() {
                Some(Partial::Text(text)) => text.push_str(&delta),
                _ => self.parts.push(Partial::Text(delta)),
            },
            StreamEvent::ThinkingDelta(delta) => match self.parts.last_mut() {
                Some(Partial::Thinking(text)) => text.push_str(&delta),
                _ => self.parts.push(Partial::Thinking(delta)),
            },
            StreamEvent::ToolCallDelta {
                index,
                id,
                name,
                arguments,
            } => {
                let existing = self.parts.iter_mut().find_map(|p| match p {
                    Partial::Call {
                        index: i,
                        id,
                        name,
                        args,
                    } if *i == index => Some((id, name, args)),
                    _ => None,
                });
                match existing {
                    Some((cid, cname, cargs)) => {
                        if let Some(id) = id.filter(|s| !s.is_empty()) {
                            *cid = id;
                        }
                        if let Some(name) = name.filter(|s| !s.is_empty()) {
                            cname.push_str(&name);
                        }
                        cargs.push_str(&arguments);
                    }
                    None => self.parts.push(Partial::Call {
                        index,
                        id: id.unwrap_or_default(),
                        name: name.unwrap_or_default(),
                        args: arguments,
                    }),
                }
            }
            StreamEvent::Usage(usage) => self.usage = Some(usage),
            StreamEvent::Finish(reason) => self.finish = Some(reason),
        }
    }

    pub fn snapshot(&self, complete: bool) -> Vec<AssistantBlock> {
        let mut blocks = vec![];
        for (n, part) in self.parts.iter().enumerate() {
            match part {
                Partial::Text(text) => blocks.push(AssistantBlock::Text { text: text.clone() }),
                Partial::Thinking(thinking) => blocks.push(AssistantBlock::Thinking {
                    thinking: thinking.clone(),
                    signature: None,
                }),
                Partial::Call {
                    index,
                    id,
                    name,
                    args,
                } => {
                    let parsed = parse_args(args);
                    let arguments = match (parsed, complete) {
                        (Some(value), _) => value,
                        (None, true) if args.trim().is_empty() => {
                            Value::Object(Default::default())
                        }
                        (None, true) => Value::String(args.clone()),
                        (None, false) => continue,
                    };
                    let id = if id.is_empty() {
                        format!("call_{index}_{n}")
                    } else {
                        id.clone()
                    };
                    blocks.push(AssistantBlock::ToolCall {
                        id,
                        name: name.clone(),
                        arguments,
                    });
                }
            }
        }
        blocks
    }
}

fn parse_args(args: &str) -> Option<Value> {
    if args.trim().is_empty() {
        return None;
    }
    match serde_json::from_str::<Value>(args) {
        Ok(v @ Value::Object(_)) => Some(v),
        _ => None,
    }
}
