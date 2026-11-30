use std::time::Duration;

use serde_json::{Value, json};
use tokio::sync::mpsc;

use crate::{
    AssistantBlock, Message, ModelInfo, Provider, Request, StopReason, StreamEvent, Usage,
    sse::SseParser,
};

#[derive(Clone, Debug)]
pub struct ProviderConfig {
    pub base_url: String,
    pub api_key: Option<String>,
    pub model: String,
}

impl ProviderConfig {
    pub fn from_env() -> Result<ProviderConfig, String> {
        let base_url = std::env::var("RAI_BASE_URL")
            .map_err(|_| "RAI_BASE_URL is not set".to_string())?;
        let model =
            std::env::var("RAI_MODEL").map_err(|_| "RAI_MODEL is not set".to_string())?;
        let api_key = std::env::var("RAI_API_KEY").ok().filter(|k| !k.is_empty());
        Ok(ProviderConfig {
            base_url,
            api_key,
            model,
        })
    }
}

pub struct OpenAiCompat {
    client: reqwest::Client,
    config: ProviderConfig,
}

impl OpenAiCompat {
    pub const PROVIDER: &'static str = "openai-compatible";
    pub const API: &'static str = "openai-completions";

    pub fn new(config: ProviderConfig) -> Result<OpenAiCompat, String> {
        let client = reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(30))
            .read_timeout(Duration::from_secs(300))
            .build()
            .map_err(|e| format!("Failed to create HTTP client: {e}"))?;
        Ok(OpenAiCompat { client, config })
    }
}

impl Provider for OpenAiCompat {
    fn info(&self) -> ModelInfo {
        ModelInfo {
            provider: Self::PROVIDER.to_string(),
            api: Self::API.to_string(),
            model: self.config.model.clone(),
        }
    }

    fn stream(&self, req: &Request) -> mpsc::Receiver<Result<StreamEvent, String>> {
        let (tx, rx) = mpsc::channel(256);
        let body = request_body(&self.config.model, req);
        let url = format!(
            "{}/chat/completions",
            self.config.base_url.trim_end_matches('/')
        );
        let client = self.client.clone();
        let key = self.config.api_key.clone();

        tokio::spawn(async move {
            if let Err(e) = run(client, url, key, body, &tx).await {
                let _ = tx.send(Err(e)).await;
            }
        });

        rx
    }
}

async fn run(
    client: reqwest::Client,
    url: String,
    key: Option<String>,
    body: Value,
    tx: &mpsc::Sender<Result<StreamEvent, String>>,
) -> Result<(), String> {
    let mut builder = client
        .post(&url)
        .header("content-type", "application/json")
        .header("accept", "text/event-stream")
        .body(body.to_string());
    if let Some(key) = key {
        builder = builder.bearer_auth(key);
    }

    let mut resp = tokio::select! {
        r = builder.send() => r.map_err(|e| format!("Request to {url} failed: {e}"))?,
        _ = tx.closed() => return Ok(()),
    };

    if !resp.status().is_success() {
        let status = resp.status();
        let text = resp.text().await.unwrap_or_default();
        return Err(format!("HTTP {status}: {}", truncate(&text, 4000)));
    }

    let mut parser = SseParser::default();
    let mut finished = false;

    'outer: loop {
        let chunk = tokio::select! {
            c = resp.chunk() => c.map_err(|e| format!("Stream error: {e}"))?,
            _ = tx.closed() => return Ok(()),
        };
        let done = chunk.is_none();
        let events = match chunk {
            Some(bytes) => parser.push(&bytes),
            None => parser.finish(),
        };

        for data in events {
            if data.trim() == "[DONE]" {
                break 'outer;
            }
            for event in parse_chunk(&data)? {
                if matches!(event, StreamEvent::Finish(_)) {
                    finished = true;
                }
                if tx.send(Ok(event)).await.is_err() {
                    return Ok(());
                }
            }
        }

        if done {
            break;
        }
    }

    if finished {
        Ok(())
    } else {
        Err("Stream ended before the response finished".to_string())
    }
}

fn truncate(s: &str, max: usize) -> &str {
    if s.len() <= max {
        return s;
    }
    let mut end = max;
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn parse_chunk(data: &str) -> Result<Vec<StreamEvent>, String> {
    let value: Value =
        serde_json::from_str(data).map_err(|e| format!("Invalid stream chunk ({e}): {data}"))?;

    if let Some(err) = value.get("error").filter(|e| !e.is_null()) {
        let message = err
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_string)
            .unwrap_or_else(|| err.to_string());
        return Err(format!("Provider error: {message}"));
    }

    let mut events = vec![];

    if let Some(choice) = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|c| c.first())
    {
        if let Some(delta) = choice.get("delta") {
            for key in ["reasoning_content", "reasoning"] {
                if let Some(text) = delta.get(key).and_then(Value::as_str)
                    && !text.is_empty()
                {
                    events.push(StreamEvent::ThinkingDelta(text.to_string()));
                    break;
                }
            }

            if let Some(text) = delta.get("content").and_then(Value::as_str)
                && !text.is_empty()
            {
                events.push(StreamEvent::TextDelta(text.to_string()));
            }

            if let Some(calls) = delta.get("tool_calls").and_then(Value::as_array) {
                for (pos, call) in calls.iter().enumerate() {
                    let index = call
                        .get("index")
                        .and_then(Value::as_u64)
                        .map(|i| i as usize)
                        .unwrap_or(pos);
                    let function = call.get("function");
                    events.push(StreamEvent::ToolCallDelta {
                        index,
                        id: call.get("id").and_then(Value::as_str).map(str::to_string),
                        name: function
                            .and_then(|f| f.get("name"))
                            .and_then(Value::as_str)
                            .map(str::to_string),
                        arguments: function
                            .and_then(|f| f.get("arguments"))
                            .and_then(Value::as_str)
                            .unwrap_or_default()
                            .to_string(),
                    });
                }
            }
        }

        if let Some(reason) = choice.get("finish_reason").and_then(Value::as_str) {
            events.push(StreamEvent::Finish(match reason {
                "length" => StopReason::Length,
                "tool_calls" | "function_call" => StopReason::ToolUse,
                "content_filter" => StopReason::Error,
                _ => StopReason::Stop,
            }));
        }
    }

    if let Some(usage) = value.get("usage").filter(|u| u.is_object()) {
        let get = |k: &str| usage.get(k).and_then(Value::as_u64).unwrap_or(0);
        let cache_read = usage
            .get("prompt_tokens_details")
            .and_then(|d| d.get("cached_tokens"))
            .and_then(Value::as_u64)
            .unwrap_or(0);
        events.insert(
            0,
            StreamEvent::Usage(Usage {
                input: get("prompt_tokens"),
                output: get("completion_tokens"),
                cache_read,
                total: get("total_tokens"),
            }),
        );
    }

    Ok(events)
}

fn request_body(model: &str, req: &Request) -> Value {
    let mut messages = vec![json!({"role": "system", "content": req.system})];

    for message in &req.messages {
        match message {
            Message::User { text } => messages.push(json!({"role": "user", "content": text})),
            Message::Assistant { content } => {
                let text: String = content
                    .iter()
                    .filter_map(|b| match b {
                        AssistantBlock::Text { text } => Some(text.as_str()),
                        _ => None,
                    })
                    .collect();
                let calls: Vec<Value> = content
                    .iter()
                    .filter_map(|b| match b {
                        AssistantBlock::ToolCall {
                            id,
                            name,
                            arguments,
                        } => Some(json!({
                            "id": id,
                            "type": "function",
                            "function": {
                                "name": name,
                                "arguments": match arguments {
                                    Value::String(raw) => raw.clone(),
                                    other => other.to_string(),
                                },
                            },
                        })),
                        _ => None,
                    })
                    .collect();

                if text.is_empty() && calls.is_empty() {
                    continue;
                }

                let mut msg = json!({
                    "role": "assistant",
                    "content": if text.is_empty() { Value::Null } else { Value::String(text) },
                });
                if !calls.is_empty() {
                    msg["tool_calls"] = Value::Array(calls);
                }
                messages.push(msg);
            }
            Message::ToolResult {
                call_id,
                content,
                is_error: _,
            } => messages.push(json!({
                "role": "tool",
                "tool_call_id": call_id,
                "content": content,
            })),
        }
    }

    let tools: Vec<Value> = req
        .tools
        .iter()
        .map(|t| {
            json!({
                "type": "function",
                "function": {
                    "name": t.name,
                    "description": t.description,
                    "parameters": t.parameters,
                },
            })
        })
        .collect();

    let mut body = json!({
        "model": model,
        "messages": messages,
        "stream": true,
        "stream_options": {"include_usage": true},
    });
    if !tools.is_empty() {
        body["tools"] = Value::Array(tools);
    }
    body
}
