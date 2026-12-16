use std::sync::Mutex;

use async_trait::async_trait;
use rai_ai::StopReason;
use rai_agent::{
    Outcome, RunContext, SANDBOX_GONE, ToolEnd, ToolOutput,
    task::{Spawner, Task},
    truncate,
};
use rai_tree::{Body, Node, NodeStatus, SpawnRef, ToolResult, UserPayload, new_id, now_ms};
use tokio_util::sync::CancellationToken;

use crate::{Launch, LocalStore, Runtime};

const EMPTY_REPORT: &str = "(the subagent finished without a report)";
const TRUNCATED: &str = "\n\n[report truncated]";
const LENGTH: &str = "response was truncated before completion (output limit reached)";
const FINALIZED_EMPTY: &str = "(the subagent reached its context limit without writing a report)";

fn finalized_report(percent: f64, report: &str) -> String {
    let report = match report.is_empty() {
        true => FINALIZED_EMPTY,
        false => report,
    };
    format!(
        "[The subagent reached its context limit at {percent:.1}% and was forced to report early.]\n\n{report}"
    )
}

pub(crate) struct SubagentSpawner<'a> {
    pub rt: &'a Runtime,
    pub launch: &'a Launch,
    pub generation: &'a str,
}

impl SubagentSpawner<'_> {
    async fn report(&self, leaf: String) -> (String, bool) {
        let node = self.rt.read(move |s| s.node(&leaf)).await.ok().flatten();
        let truncated = node
            .as_ref()
            .is_some_and(|n| n.stop_reason == Some(StopReason::Length));
        let report = node
            .and_then(|n| n.turn().map(|t| t.message.text()))
            .filter(|t| !t.trim().is_empty())
            .unwrap_or_default();
        (report, truncated)
    }
}

fn failure(error: &str, report: &str) -> String {
    match report.is_empty() {
        true => format!("Subagent failed: {error}"),
        false => format!("Subagent failed: {error}\n\nLast output:\n{report}"),
    }
}

#[async_trait]
impl Spawner for SubagentSpawner<'_> {
    async fn spawn(&self, task: Task<'_>, cancel: CancellationToken) -> ToolOutput {
        let slots = self.rt.inner.subagent_slots.clone();
        let _permit = tokio::select! {
            permit = slots.acquire_owned() => match permit {
                Ok(permit) => permit,
                Err(e) => return (ToolResult::new(format!("Subagent failed: {e}"), true), ToolEnd::Done),
            },
            _ = cancel.cancelled() => {
                return (ToolResult::new("Subagent aborted", true), ToolEnd::Aborted);
            }
        };

        let id = new_id();
        let root = Node {
            id: id.clone(),
            parent_id: None,
            body: Body::User(UserPayload {
                text: task.prompt.to_string(),
                bash: None,
                reset: false,
            }),
            status: NodeStatus::Complete,
            stop_reason: None,
            exchange_root_id: id.clone(),
            fork_kind: None,
            created_at: now_ms(),
            spawned_by: Some(SpawnRef {
                turn_id: task.turn_id.to_string(),
                call_id: task.call_id.to_string(),
                fork: task.fork,
            }),
        };
        if let Err(e) = self.rt.insert_node(root, None).await {
            return (
                ToolResult::new(format!("Subagent failed to start: {e}"), true),
                ToolEnd::Done,
            );
        }

        let model = &self.launch.subagent;
        let host = LocalStore {
            rt: self.rt,
            generation: None,
            goal_tool: task.fork && self.rt.state().owns_goal(self.generation),
            window: model.model.context_window,
            parent: Some(self.generation),
            finalized: Mutex::new(None),
            spawner: None,
        };
        let inner = &self.rt.inner;
        let (agent, system_prompt) = match task.fork {
            true => (&inner.forked, &inner.system_prompt),
            false => (&inner.subagent, &inner.subagent_system_prompt),
        };
        let ctx = RunContext {
            host: &host,
            sandbox: &*self.launch.sandbox,
            bridge: &inner.bridge,
            model,
            system_prompt,
            cancel: &cancel,
        };
        let end = agent.run(ctx, &id).await;

        let (report, truncated) = self.report(end.leaf).await;
        let finalized = *host.finalized.lock().unwrap();
        let (content, is_error, tool_end) = match (&end.outcome, finalized) {
            (Outcome::Done, _) if truncated => (failure(LENGTH, &report), true, ToolEnd::Done),
            (Outcome::Done, Some(percent)) => {
                (finalized_report(percent, &report), false, ToolEnd::Done)
            }
            (Outcome::Done, None) if report.is_empty() => {
                (EMPTY_REPORT.to_string(), false, ToolEnd::Done)
            }
            (Outcome::Done, None) => (report, false, ToolEnd::Done),
            (Outcome::Aborted, _) => ("Subagent aborted".to_string(), true, ToolEnd::Aborted),
            (Outcome::SandboxGone, _) => (SANDBOX_GONE.to_string(), true, ToolEnd::SandboxGone),
            (other, _) => (
                failure(&other.error().unwrap_or_default(), &report),
                true,
                ToolEnd::Done,
            ),
        };

        let out = truncate::head(&content);
        let content = match out.truncated {
            true => format!("{}{TRUNCATED}", out.text),
            false => content,
        };
        let mut result = ToolResult::new(content, is_error);
        result.subagent = Some(id);
        (result, tool_end)
    }
}
