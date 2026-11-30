use std::{
    collections::HashMap,
    path::Path,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use rai_ai::StreamEvent;
use rai_protocol::{ClientMsg, Event, Hello, Request, Response, ServerMsg, read_msg, write_msg};
use tokio::{
    io::BufReader,
    net::UnixStream,
    sync::{mpsc, oneshot},
};

pub enum Incoming {
    Event(Event),
    Response {
        id: u64,
        result: Result<Response, String>,
    },
    Error(String),
}

enum Waiter {
    Reply(oneshot::Sender<Result<Response, String>>),
    Stream(mpsc::UnboundedSender<Result<StreamEvent, String>>),
    Forward,
}

type Waiters = Arc<Mutex<HashMap<u64, Waiter>>>;

pub struct Connection {
    out: mpsc::UnboundedSender<ClientMsg>,
    waiters: Waiters,
    next_id: AtomicU64,
}

impl Connection {
    pub async fn connect(
        socket: &Path,
    ) -> Result<(Arc<Connection>, Hello, mpsc::UnboundedReceiver<Incoming>), String> {
        let stream = UnixStream::connect(socket)
            .await
            .map_err(|e| format!("Failed to connect to {}: {e}", socket.display()))?;
        let (rd, mut wr) = stream.into_split();
        let mut reader = BufReader::new(rd);
        let mut buf = String::new();

        let hello = match read_msg::<_, ServerMsg>(&mut reader, &mut buf).await {
            Ok(Some(ServerMsg::Hello(hello))) => hello,
            Ok(_) => return Err("Server did not greet".to_string()),
            Err(e) => return Err(format!("Bad message from server: {e}")),
        };

        let (out, mut out_rx) = mpsc::unbounded_channel::<ClientMsg>();
        tokio::spawn(async move {
            while let Some(msg) = out_rx.recv().await {
                if write_msg(&mut wr, &msg).await.is_err() {
                    break;
                }
            }
        });

        let waiters: Waiters = Arc::new(Mutex::new(HashMap::new()));
        let (in_tx, in_rx) = mpsc::unbounded_channel();
        let reader_waiters = waiters.clone();
        tokio::spawn(async move {
            loop {
                match read_msg::<_, ServerMsg>(&mut reader, &mut buf).await {
                    Ok(Some(msg)) => route(&reader_waiters, &in_tx, msg),
                    Ok(None) => break,
                    Err(e) => {
                        let _ = in_tx.send(Incoming::Error(format!("Bad message from server: {e}")));
                        break;
                    }
                }
            }
            reader_waiters.lock().unwrap().clear();
        });

        let conn = Connection {
            out,
            waiters,
            next_id: AtomicU64::new(1),
        };
        Ok((Arc::new(conn), hello, in_rx))
    }

    fn send_with(&self, request: Request, waiter: Option<Waiter>) -> u64 {
        let id = self.next_id.fetch_add(1, Ordering::SeqCst);
        if let Some(waiter) = waiter {
            self.waiters.lock().unwrap().insert(id, waiter);
        }
        let _ = self.out.send(ClientMsg { id, request });
        id
    }

    pub fn send(&self, request: Request) -> u64 {
        self.send_with(request, Some(Waiter::Forward))
    }

    pub async fn request(&self, request: Request) -> Result<Response, String> {
        let (tx, rx) = oneshot::channel();
        self.send_with(request, Some(Waiter::Reply(tx)));
        rx.await
            .map_err(|_| "Server disconnected".to_string())?
    }

    pub fn stream(
        &self,
        request: rai_ai::Request,
    ) -> (u64, mpsc::UnboundedReceiver<Result<StreamEvent, String>>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let id = self.send_with(Request::Stream { request }, Some(Waiter::Stream(tx)));
        (id, rx)
    }

    pub fn cancel(&self, stream: u64) {
        self.waiters.lock().unwrap().remove(&stream);
        self.send_with(Request::Cancel { stream }, None);
    }
}

fn route(waiters: &Waiters, incoming: &mpsc::UnboundedSender<Incoming>, msg: ServerMsg) {
    match msg {
        ServerMsg::Hello(_) => {}
        ServerMsg::Event { event } => {
            let _ = incoming.send(Incoming::Event(event));
        }
        ServerMsg::Stream { id, event } => {
            if let Some(Waiter::Stream(tx)) = waiters.lock().unwrap().get(&id) {
                let _ = tx.send(Ok(event));
            }
        }
        ServerMsg::Response { id, result } => {
            let waiter = waiters.lock().unwrap().remove(&id);
            match waiter {
                Some(Waiter::Reply(tx)) => {
                    let _ = tx.send(result);
                }
                Some(Waiter::Stream(tx)) => {
                    if let Err(e) = result {
                        let _ = tx.send(Err(e));
                    }
                }
                Some(Waiter::Forward) => {
                    let _ = incoming.send(Incoming::Response { id, result });
                }
                None => {}
            }
        }
    }
}
