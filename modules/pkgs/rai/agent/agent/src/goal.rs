use rai_ai::Tool;
use rai_sandbox::Sandbox;
use rai_tree::{ABORTED_RESULT, ToolResult};
use serde_json::json;
use tokio_util::sync::CancellationToken;

use crate::{Host, ToolEnd, ToolOutput, bash};

const CHECK_TIMEOUT: f64 = 600.0;

pub const NAME: &str = "complete_goal";
pub const RESULT: &str = "Goal marked complete.";
pub const SUBAGENT_ERROR: &str =
    "Subagents cannot complete the goal. Report back to the delegating agent instead.";

pub fn tool() -> Tool {
    Tool {
        name: NAME.to_string(),
        description: "Mark the current active goal complete. Call this only once the goal's \
            objective is fully achieved and verified."
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {},
        }),
    }
}

pub struct Attempt {
    pub check: Option<String>,
    pub cancel: CancellationToken,
}

pub async fn run(host: &dyn Host, sandbox: &dyn Sandbox, cancel: &CancellationToken) -> ToolOutput {
    let aborted = || {
        let end = if cancel.is_cancelled() {
            ToolEnd::Aborted
        } else {
            ToolEnd::Done
        };
        (ToolResult::new(ABORTED_RESULT, true), end)
    };
    let Some(attempt) = host.goal_attempt() else {
        return aborted();
    };
    if let Some(script) = &attempt.check {
        let command = format!("set -eo pipefail\n{script}");
        let (result, end) =
            bash::exec(sandbox, &command, Some(CHECK_TIMEOUT), &attempt.cancel).await;
        if result.cancelled {
            return aborted();
        }
        if result.exit_code != Some(0) {
            let output = bash::render(&result);
            let message = format!("Failed to complete goal - goal check failure.\n\n{output}");
            return (ToolResult::new(message, true), end);
        }
    }
    if !host.goal_complete(&attempt) {
        return aborted();
    }
    (ToolResult::new(RESULT, false), ToolEnd::Done)
}
