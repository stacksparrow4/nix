mod bash;

use std::{
    sync::Arc,
    time::{Duration, Instant},
};

use async_trait::async_trait;
use rai_ai::{Accumulator, Message, Provider, Request, StopReason};
use rai_sandbox::Sandbox;
use rai_tree::{
    ABORTED_RESULT, Body, Node, NodeStatus, ToolResult, TurnPayload, new_id, now_ms,
};
use tokio_util::sync::CancellationToken;

const FLUSH_INTERVAL: Duration = Duration::from_millis(100);

#[async_trait]
pub trait TurnStore: Send + Sync {
    async fn path(&self, leaf: &str) -> Result<Vec<Node>, String>;
    async fn insert_turn(&self, node: &Node) -> Result<(), String>;
    async fn update_turn(&self, node: &Node) -> Result<(), String>;
}

#[derive(Clone, Debug, PartialEq)]
pub enum Outcome {
    Done,
    Aborted,
    Error(String),
}

pub struct Agent {
    pub provider: Arc<dyn Provider>,
    pub sandbox: Arc<dyn Sandbox>,
    pub system_prompt: String,
    pub max_turns: usize,
}

enum StreamEnd {
    Finished(Option<StopReason>),
    Aborted,
    Error(String),
}

pub fn build_messages(path: &[Node]) -> Vec<Message> {
    let mut messages = vec![];
    for node in path {
        match &node.body {
            Body::User(u) => messages.push(Message::User {
                text: u.text.clone(),
            }),
            Body::Turn(t) => {
                messages.push(Message::Assistant {
                    content: t.content.clone(),
                });
                for call in t.tool_calls() {
                    let (content, is_error) = match t.tool_results.get(call.id) {
                        Some(r) => (r.content.clone(), r.is_error),
                        None => (ABORTED_RESULT.to_string(), true),
                    };
                    messages.push(Message::ToolResult {
                        call_id: call.id.to_string(),
                        content,
                        is_error,
                    });
                }
            }
        }
    }
    messages
}

fn turn(node: &mut Node) -> &mut TurnPayload {
    node.turn_mut().expect("turn node")
}

fn apply_snapshot(node: &mut Node, acc: &Accumulator, complete: bool) {
    let t = turn(node);
    t.content = acc.snapshot(complete);
    t.usage = acc.usage.clone();
}

impl Agent {
    pub async fn run(
        &self,
        store: &dyn TurnStore,
        user_id: &str,
        cancel: &CancellationToken,
    ) -> Outcome {
        match self.run_inner(store, user_id, cancel).await {
            Ok(outcome) => outcome,
            Err(e) => Outcome::Error(e),
        }
    }

    async fn run_inner(
        &self,
        store: &dyn TurnStore,
        user_id: &str,
        cancel: &CancellationToken,
    ) -> Result<Outcome, String> {
        let mut leaf = user_id.to_string();
        let mut turns = 0usize;

        loop {
            if turns >= self.max_turns {
                return Ok(Outcome::Error(format!(
                    "Turn limit of {} reached",
                    self.max_turns
                )));
            }
            if cancel.is_cancelled() {
                return Ok(Outcome::Aborted);
            }

            let path = store.path(&leaf).await?;
            let exchange_root_id = path
                .last()
                .map(|n| n.exchange_root_id.clone())
                .ok_or_else(|| format!("node {leaf} not found"))?;

            let info = self.provider.info();
            let request = Request {
                system: self.system_prompt.clone(),
                messages: build_messages(&path),
                tools: vec![bash::tool()],
            };

            let mut node = Node {
                id: new_id(),
                parent_id: Some(leaf.clone()),
                body: Body::Turn(TurnPayload {
                    provider: info.provider,
                    api: info.api,
                    model: info.model,
                    content: vec![],
                    tool_results: Default::default(),
                    usage: None,
                    stop_reason: None,
                    error: None,
                }),
                status: NodeStatus::Streaming,
                stop_reason: None,
                exchange_root_id,
                fork_kind: None,
                created_at: now_ms(),
            };
            store.insert_turn(&node).await?;

            let stop = match self.stream_turn(&request, &mut node, store, cancel).await? {
                StreamEnd::Finished(stop) => stop.unwrap_or(StopReason::Stop),
                StreamEnd::Aborted => {
                    finalize(&mut node, NodeStatus::Aborted, StopReason::Aborted, None);
                    store.update_turn(&node).await?;
                    return Ok(Outcome::Aborted);
                }
                StreamEnd::Error(e) => {
                    finalize(&mut node, NodeStatus::Error, StopReason::Error, Some(e.clone()));
                    store.update_turn(&node).await?;
                    return Ok(Outcome::Error(e));
                }
            };

            let calls: Vec<(String, String, serde_json::Value)> = turn(&mut node)
                .tool_calls()
                .iter()
                .map(|c| (c.id.to_string(), c.name.to_string(), c.arguments.clone()))
                .collect();

            if calls.is_empty() {
                let (status, error) = match stop {
                    StopReason::Error => (
                        NodeStatus::Error,
                        Some("The provider stopped the response".to_string()),
                    ),
                    _ => (NodeStatus::Complete, None),
                };
                node.status = status;
                node.stop_reason = Some(stop);
                let t = turn(&mut node);
                t.stop_reason = Some(stop);
                t.error = error.clone();
                store.update_turn(&node).await?;
                return Ok(match error {
                    Some(e) => Outcome::Error(e),
                    None => Outcome::Done,
                });
            }

            node.status = NodeStatus::RunningTools;
            node.stop_reason = Some(StopReason::ToolUse);
            turn(&mut node).stop_reason = Some(StopReason::ToolUse);
            store.update_turn(&node).await?;

            for (id, name, args) in calls {
                if cancel.is_cancelled() {
                    finalize(&mut node, NodeStatus::Aborted, StopReason::Aborted, None);
                    store.update_turn(&node).await?;
                    return Ok(Outcome::Aborted);
                }

                let started = Instant::now();
                let (mut result, aborted) = self.run_tool(&name, &args, cancel).await;
                result.duration_ms = Some(started.elapsed().as_millis() as u64);
                turn(&mut node).tool_results.insert(id, result);

                if aborted {
                    finalize(&mut node, NodeStatus::Aborted, StopReason::Aborted, None);
                    store.update_turn(&node).await?;
                    return Ok(Outcome::Aborted);
                }

                store.update_turn(&node).await?;
            }

            node.status = NodeStatus::Complete;
            store.update_turn(&node).await?;

            leaf = node.id.clone();
            turns += 1;
        }
    }

    async fn stream_turn(
        &self,
        request: &Request,
        node: &mut Node,
        store: &dyn TurnStore,
        cancel: &CancellationToken,
    ) -> Result<StreamEnd, String> {
        let mut rx = self.provider.stream(request);
        let mut acc = Accumulator::default();
        let mut tick = tokio::time::interval(FLUSH_INTERVAL);
        tick.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Skip);
        let mut dirty = false;

        loop {
            tokio::select! {
                _ = cancel.cancelled() => {
                    apply_snapshot(node, &acc, false);
                    return Ok(StreamEnd::Aborted);
                }
                ev = rx.recv() => match ev {
                    None => break,
                    Some(Ok(ev)) => {
                        acc.apply(ev);
                        dirty = true;
                    }
                    Some(Err(e)) => {
                        apply_snapshot(node, &acc, false);
                        return Ok(StreamEnd::Error(e));
                    }
                },
                _ = tick.tick(), if dirty => {
                    apply_snapshot(node, &acc, false);
                    store.update_turn(node).await?;
                    dirty = false;
                }
            }
        }

        if acc.finish.is_none() {
            apply_snapshot(node, &acc, false);
            return Ok(StreamEnd::Error(
                "Stream ended before the response finished".to_string(),
            ));
        }

        apply_snapshot(node, &acc, true);
        Ok(StreamEnd::Finished(acc.finish))
    }

    async fn run_tool(
        &self,
        name: &str,
        args: &serde_json::Value,
        cancel: &CancellationToken,
    ) -> (ToolResult, bool) {
        match name {
            bash::NAME => {
                let out = bash::run(&*self.sandbox, args, cancel).await;
                (out.result, out.aborted)
            }
            other => (
                ToolResult {
                    content: format!("Unknown tool: {other}"),
                    is_error: true,
                    duration_ms: None,
                },
                false,
            ),
        }
    }
}

fn finalize(node: &mut Node, status: NodeStatus, stop: StopReason, error: Option<String>) {
    node.status = status;
    node.stop_reason = Some(stop);
    let t = turn(node);
    t.fill_missing_results();
    t.stop_reason = Some(stop);
    if error.is_some() {
        t.error = error;
    }
}
