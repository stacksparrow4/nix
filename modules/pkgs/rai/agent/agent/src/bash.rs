use rai_ai::Tool;
use rai_sandbox::{ExecRequest, ExecStatus, Sandbox};
use rai_tree::ToolResult;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{SANDBOX_GONE, ToolEnd};

pub const NAME: &str = "bash";
pub const DEFAULT_TIMEOUT: f64 = 10.0;
pub const MAX_TIMEOUT: f64 = 60.0;
pub const MAX_LINES: usize = 2000;
pub const MAX_BYTES: usize = 50 * 1024;

pub fn tool() -> Tool {
    Tool {
        name: NAME.to_string(),
        description: format!(
            "Execute a bash command in the current working directory. Returns stdout and stderr. \
            Output is truncated to the last {MAX_LINES} lines or {}KB (whichever is hit first). \
            If no timeout is given, a default of {DEFAULT_TIMEOUT}s is applied. The maximum \
            timeout is {MAX_TIMEOUT}s.",
            MAX_BYTES / 1024
        ),
        parameters: json!({
            "type": "object",
            "properties": {
                "command": {"type": "string", "description": "Bash command to execute"},
                "timeout": {
                    "type": "number",
                    "description": format!("Timeout in seconds (optional, defaults to {DEFAULT_TIMEOUT}s, maximum {MAX_TIMEOUT}s)"),
                },
            },
            "required": ["command"],
        }),
    }
}

fn error(content: impl Into<String>) -> ToolResult {
    ToolResult {
        content: content.into(),
        is_error: true,
        duration_ms: None,
    }
}

pub struct BashOutcome {
    pub result: ToolResult,
    pub end: ToolEnd,
}

pub async fn run(sandbox: &dyn Sandbox, args: &Value, cancel: &CancellationToken) -> BashOutcome {
    let done = |result| BashOutcome {
        result,
        end: ToolEnd::Done,
    };

    if let Value::String(raw) = args {
        return done(error(format!("Invalid JSON arguments: {raw}")));
    }

    let Some(command) = args.get("command").and_then(Value::as_str) else {
        return done(error(
            "Invalid arguments: expected {\"command\": string, \"timeout\"?: number}",
        ));
    };

    let timeout = match args.get("timeout").and_then(Value::as_f64) {
        Some(t) if t > 0.0 => t.min(MAX_TIMEOUT),
        _ => DEFAULT_TIMEOUT,
    };

    let out = sandbox
        .exec(
            ExecRequest {
                command: command.to_string(),
                timeout: Some(timeout),
            },
            cancel.clone(),
        )
        .await;

    let text = String::from_utf8_lossy(&out.output);
    let mut body = truncate_tail(&text, out.dropped_bytes > 0);

    let (suffix, is_error, end) = match &out.status {
        ExecStatus::Exited(0) => (None, false, ToolEnd::Done),
        ExecStatus::Exited(code) => (
            Some(format!("Command exited with code {code}")),
            true,
            ToolEnd::Done,
        ),
        ExecStatus::TimedOut(_) => (
            Some(format!("Command timed out after {timeout} seconds")),
            true,
            ToolEnd::Done,
        ),
        ExecStatus::Aborted => (Some("Command aborted".to_string()), true, ToolEnd::Aborted),
        ExecStatus::Error(message) => (Some(format!("Error: {message}")), true, ToolEnd::Done),
        ExecStatus::Gone => (
            Some(format!("Error: {SANDBOX_GONE}")),
            true,
            ToolEnd::SandboxGone,
        ),
    };

    if let Some(suffix) = suffix {
        if !body.is_empty() {
            body.push_str("\n\n");
        }
        body.push_str(&suffix);
    } else if body.is_empty() {
        body.push_str("(no output)");
    }

    BashOutcome {
        result: ToolResult {
            content: body,
            is_error,
            duration_ms: None,
        },
        end,
    }
}

fn truncate_tail(text: &str, already_truncated: bool) -> String {
    let text = text.strip_suffix('\n').unwrap_or(text);
    if text.is_empty() {
        return String::new();
    }

    let lines: Vec<&str> = text.split('\n').collect();
    let total = lines.len();

    let mut kept: Vec<&str> = vec![];
    let mut bytes = 0usize;
    let mut partial: Option<String> = None;

    for line in lines.iter().rev() {
        if kept.len() >= MAX_LINES {
            break;
        }
        let cost = line.len() + 1;
        if bytes + cost > MAX_BYTES {
            if kept.is_empty() {
                let mut start = line.len().saturating_sub(MAX_BYTES);
                while !line.is_char_boundary(start) {
                    start += 1;
                }
                partial = Some(line[start..].to_string());
            }
            break;
        }
        bytes += cost;
        kept.push(line);
    }

    let output = match partial {
        Some(p) => p,
        None => {
            kept.reverse();
            kept.join("\n")
        }
    };

    let shown = if output.is_empty() { 0 } else { output.split('\n').count() };
    if shown < total || already_truncated {
        let note = if already_truncated {
            format!("[Output truncated: showing the last {shown} lines]")
        } else {
            format!("[Output truncated: showing the last {shown} of {total} lines]")
        };
        format!("{note}\n{output}")
    } else {
        output
    }
}
