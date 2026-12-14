use rai_ai::Tool;
use rai_sandbox::{ImageStatus, Sandbox};
use rai_tree::{ToolImage, ToolResult};
use serde::Deserialize;
use serde_json::{Value, json};
use tokio_util::sync::CancellationToken;

use crate::{SANDBOX_GONE, ToolEnd, ToolOutput, parse_args};

pub const NAME: &str = "read_image";

pub fn tool() -> Tool {
    Tool {
        name: NAME.to_string(),
        description: "Read an image file"
            .to_string(),
        parameters: json!({
            "type": "object",
            "properties": {
                "path": {
                    "type": "string",
                    "description": "Path to the image file",
                },
            },
            "required": ["path"],
        }),
    }
}

#[derive(Deserialize)]
struct Args {
    path: String,
}

pub async fn run(sandbox: &dyn Sandbox, args: &Value, cancel: &CancellationToken) -> ToolOutput {
    let args: Args = match parse_args(args) {
        Ok(args) => args,
        Err(result) => return (result, ToolEnd::Done),
    };
    match sandbox.read_image(args.path, cancel.clone()).await {
        ImageStatus::Read(image) => {
            let mut text = format!("Read image file [{}]", image.mime_type);
            if let Some(note) = image.note {
                text.push('\n');
                text.push_str(&note);
            }
            let mut result = ToolResult::new(text, false);
            result.images.push(ToolImage {
                mime_type: image.mime_type,
                data: image.data,
            });
            (result, ToolEnd::Done)
        }
        ImageStatus::Error(message) => (ToolResult::new(message, true), ToolEnd::Done),
        ImageStatus::Aborted => (ToolResult::new("Image read aborted", true), ToolEnd::Aborted),
        ImageStatus::Gone => (ToolResult::new(SANDBOX_GONE, true), ToolEnd::SandboxGone),
    }
}
