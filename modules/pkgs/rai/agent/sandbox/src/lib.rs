use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use async_trait::async_trait;
use base64::prelude::*;
use rai_tools::{Message, Request};
use tokio::{
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    sync::mpsc,
};
use tokio_util::sync::CancellationToken;

const MAX_BUFFERED: usize = 512 * 1024;

#[derive(Clone, Debug)]
pub struct ExecRequest {
    pub command: String,
    pub timeout: Option<f64>,
}

#[derive(Clone, Debug)]
pub enum ExecStatus {
    Exited(i32),
    TimedOut(f64),
    Aborted,
    Error(String),
    Gone,
}

#[derive(Clone, Debug)]
pub struct ExecOutput {
    pub output: Vec<u8>,
    pub dropped_bytes: u64,
    pub status: ExecStatus,
}

#[derive(Clone, Debug)]
pub struct ImageRead {
    pub mime_type: String,
    pub data: String,
    pub note: Option<String>,
}

#[derive(Clone, Debug)]
pub enum ImageStatus {
    Read(ImageRead),
    Aborted,
    Error(String),
    Gone,
}

enum Received {
    Message(Message),
    Aborted,
    Gone,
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
    async fn read_image(&self, path: String, cancel: CancellationToken) -> ImageStatus;
}

type Calls = Arc<Mutex<HashMap<u64, mpsc::UnboundedSender<Message>>>>;

pub struct UnixSocketSandbox {
    out: mpsc::UnboundedSender<Request>,
    calls: Calls,
    next_id: AtomicU64,
    closed: CancellationToken,
}

impl UnixSocketSandbox {
    pub async fn connect(path: &Path) -> std::io::Result<UnixSocketSandbox> {
        let stream = UnixStream::connect(path).await?;
        let (rd, mut wr) = stream.into_split();
        let (out, mut out_rx) = mpsc::unbounded_channel::<Request>();
        let calls: Calls = Arc::new(Mutex::new(HashMap::new()));
        let closed = CancellationToken::new();

        let writer_closed = closed.clone();
        tokio::spawn(async move {
            loop {
                let request = tokio::select! {
                    request = out_rx.recv() => request,
                    _ = writer_closed.cancelled() => None,
                };
                let Some(request) = request else { break };
                let mut line =
                    serde_json::to_vec(&request).expect("Failed to serialize tool request");
                line.push(b'\n');
                if wr.write_all(&line).await.is_err() {
                    break;
                }
            }
            let _ = wr.shutdown().await;
        });

        let reader_calls = calls.clone();
        let reader_closed = closed.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(rd).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let msg: Message = match serde_json::from_str(&line) {
                    Ok(m) => m,
                    Err(e) => {
                        eprintln!("bad message from tool bridge: {e}");
                        continue;
                    }
                };
                let mut calls = reader_calls.lock().unwrap();
                let id = msg.id();
                let last = msg.is_final();
                if let Some(tx) = calls.get(&id) {
                    let _ = tx.send(msg);
                }
                if last {
                    calls.remove(&id);
                }
            }
            reader_closed.cancel();
            reader_calls.lock().unwrap().clear();
        });

        Ok(UnixSocketSandbox {
            out,
            calls,
            next_id: AtomicU64::new(1),
            closed,
        })
    }

    pub fn closed(&self) -> CancellationToken {
        self.closed.clone()
    }

    fn register(&self) -> (u64, mpsc::UnboundedReceiver<Message>) {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        let (tx, rx) = mpsc::unbounded_channel();
        self.calls.lock().unwrap().insert(id, tx);
        (id, rx)
    }

    async fn recv(
        &self,
        id: u64,
        rx: &mut mpsc::UnboundedReceiver<Message>,
        cancel: &CancellationToken,
    ) -> Received {
        tokio::select! {
            biased;
            _ = cancel.cancelled() => {
                self.calls.lock().unwrap().remove(&id);
                let _ = self.out.send(Request::Abort { id });
                Received::Aborted
            }
            msg = rx.recv() => msg.map_or(Received::Gone, Received::Message),
            _ = self.closed.cancelled() => Received::Gone,
        }
    }
}

#[async_trait]
impl Sandbox for UnixSocketSandbox {
    async fn exec(&self, req: ExecRequest, cancel: CancellationToken) -> ExecOutput {
        let mut buf = TailBuffer::default();
        if self.closed.is_cancelled() {
            return buf.finish(ExecStatus::Gone);
        }

        let (id, mut rx) = self.register();
        let _ = self.out.send(Request::Exec {
            id,
            command: req.command,
            timeout: req.timeout,
        });

        let status = loop {
            let msg = match self.recv(id, &mut rx, &cancel).await {
                Received::Message(msg) => msg,
                Received::Aborted => break ExecStatus::Aborted,
                Received::Gone => break ExecStatus::Gone,
            };

            match msg {
                Message::Output { data, .. } => {
                    if let Ok(bytes) = BASE64_STANDARD.decode(data) {
                        buf.push(&bytes);
                    }
                }
                Message::Exit { code, .. } => break ExecStatus::Exited(code),
                Message::TimedOut { secs, .. } => break ExecStatus::TimedOut(secs),
                Message::Aborted { .. } => break ExecStatus::Aborted,
                Message::Error { message, .. } => break ExecStatus::Error(message),
                Message::Image { .. } => {
                    break ExecStatus::Error("unexpected image reply".to_string());
                }
            }
        };

        buf.finish(status)
    }

    async fn read_image(&self, path: String, cancel: CancellationToken) -> ImageStatus {
        if self.closed.is_cancelled() {
            return ImageStatus::Gone;
        }

        let (id, mut rx) = self.register();
        let _ = self.out.send(Request::ReadImage { id, path });

        loop {
            let msg = match self.recv(id, &mut rx, &cancel).await {
                Received::Message(msg) => msg,
                Received::Aborted => return ImageStatus::Aborted,
                Received::Gone => return ImageStatus::Gone,
            };
            match msg {
                Message::Image {
                    mime_type,
                    data,
                    note,
                    ..
                } => {
                    return ImageStatus::Read(ImageRead {
                        mime_type,
                        data,
                        note,
                    });
                }
                Message::Error { message, .. } => return ImageStatus::Error(message),
                Message::Aborted { .. } => return ImageStatus::Aborted,
                Message::Output { .. } => {}
                Message::Exit { .. } | Message::TimedOut { .. } => {
                    return ImageStatus::Error("unexpected reply to image read".to_string());
                }
            }
        }
    }
}

const NO_SANDBOX: &str = "This workspace has no sandbox";

pub struct NullSandbox;

#[async_trait]
impl Sandbox for NullSandbox {
    async fn exec(&self, _req: ExecRequest, _cancel: CancellationToken) -> ExecOutput {
        TailBuffer::default().finish(ExecStatus::Error(NO_SANDBOX.to_string()))
    }

    async fn read_image(&self, _path: String, _cancel: CancellationToken) -> ImageStatus {
        ImageStatus::Error(NO_SANDBOX.to_string())
    }
}
