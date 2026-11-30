use std::path::PathBuf;

use async_trait::async_trait;
use base64::prelude::*;
use rai_tools::{ABORTED, Message, Request, TIMEOUT_PREFIX};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
};
use tokio_util::sync::CancellationToken;

const MAX_BUFFERED: usize = 512 * 1024;

#[derive(Clone, Debug)]
pub struct ExecRequest {
    pub command: String,
    pub timeout: Option<f64>,
}

#[derive(Clone, Debug, PartialEq)]
pub enum ExecStatus {
    Exited(i32),
    TimedOut(String),
    Aborted,
    Error(String),
}

#[derive(Clone, Debug)]
pub struct ExecOutput {
    pub output: Vec<u8>,
    pub dropped_bytes: u64,
    pub status: ExecStatus,
}

#[derive(Default)]
struct TailBuffer {
    data: Vec<u8>,
    dropped: u64,
}

impl TailBuffer {
    fn push(&mut self, bytes: &[u8]) {
        self.data.extend_from_slice(bytes);
        if self.data.len() > 2 * MAX_BUFFERED {
            let excess = self.data.len() - MAX_BUFFERED;
            self.data.drain(..excess);
            self.dropped += excess as u64;
        }
    }

    fn finish(mut self, status: ExecStatus) -> ExecOutput {
        if self.data.len() > MAX_BUFFERED {
            let excess = self.data.len() - MAX_BUFFERED;
            self.data.drain(..excess);
            self.dropped += excess as u64;
        }
        ExecOutput {
            output: self.data,
            dropped_bytes: self.dropped,
            status,
        }
    }
}

#[async_trait]
pub trait Sandbox: Send + Sync {
    async fn exec(&self, req: ExecRequest, cancel: CancellationToken) -> ExecOutput;
}

pub struct UnixSocketSandbox {
    path: PathBuf,
}

impl UnixSocketSandbox {
    pub fn new(path: impl Into<PathBuf>) -> UnixSocketSandbox {
        UnixSocketSandbox { path: path.into() }
    }
}

#[async_trait]
impl Sandbox for UnixSocketSandbox {
    async fn exec(&self, req: ExecRequest, cancel: CancellationToken) -> ExecOutput {
        let mut buf = TailBuffer::default();

        let stream = match UnixStream::connect(&self.path).await {
            Ok(s) => s,
            Err(e) => {
                return buf.finish(ExecStatus::Error(format!(
                    "tool bridge unavailable ({}): {e}",
                    self.path.display()
                )));
            }
        };
        let (rd, mut wr) = stream.into_split();

        let mut line = serde_json::to_string(&Request {
            command: req.command,
            timeout: req.timeout,
        })
        .expect("Failed to serialize tool request");
        line.push('\n');
        if let Err(e) = wr.write_all(line.as_bytes()).await {
            return buf.finish(ExecStatus::Error(format!("tool bridge write failed: {e}")));
        }

        let mut lines = BufReader::new(rd).lines();
        let mut status: Option<ExecStatus> = None;

        loop {
            let next = tokio::select! {
                _ = cancel.cancelled() => {
                    let _ = wr.shutdown().await;
                    return buf.finish(ExecStatus::Aborted);
                }
                next = lines.next_line() => next,
            };

            let line = match next {
                Ok(Some(line)) => line,
                Ok(None) => break,
                Err(e) => {
                    status = Some(ExecStatus::Error(format!("tool bridge read failed: {e}")));
                    break;
                }
            };

            let msg: Message = match serde_json::from_str(&line) {
                Ok(m) => m,
                Err(_) => {
                    status = Some(ExecStatus::Error(format!(
                        "bad message from tool bridge: {}",
                        line.chars().take(200).collect::<String>()
                    )));
                    continue;
                }
            };

            match msg {
                Message::Stdout { data } | Message::Stderr { data } => {
                    if let Ok(bytes) = BASE64_STANDARD.decode(data) {
                        buf.push(&bytes);
                    }
                }
                Message::Exit { code } => status = Some(ExecStatus::Exited(code)),
                Message::Error { message } => {
                    status = Some(if message.starts_with(TIMEOUT_PREFIX) {
                        ExecStatus::TimedOut(message)
                    } else if message == ABORTED {
                        ExecStatus::Aborted
                    } else {
                        ExecStatus::Error(message)
                    });
                }
            }
        }

        buf.finish(status.unwrap_or_else(|| {
            ExecStatus::Error("tool bridge closed without a result".to_string())
        }))
    }
}

pub struct StubSandbox {
    pub respond: Box<dyn Fn(&ExecRequest) -> (String, i32) + Send + Sync>,
}

#[async_trait]
impl Sandbox for StubSandbox {
    async fn exec(&self, req: ExecRequest, cancel: CancellationToken) -> ExecOutput {
        if cancel.is_cancelled() {
            return TailBuffer::default().finish(ExecStatus::Aborted);
        }
        let (out, code) = (self.respond)(&req);
        let mut buf = TailBuffer::default();
        buf.push(out.as_bytes());
        buf.finish(ExecStatus::Exited(code))
    }
}
