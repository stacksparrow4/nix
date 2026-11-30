use std::{
    collections::HashMap,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use rai_protocol::{
    ClientMsg, Event, ExchangeView, Hello, Request, Response, ServerMsg, read_msg, write_msg,
};
use rai_tree::{ForkKind, Node, NodeSummary};
use tokio::{
    io::BufReader,
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
    sync::{Notify, broadcast::error::RecvError, mpsc},
    task::AbortHandle,
};

use crate::{ConnId, Runtime};

const SEARCH_LIMIT: usize = 500;

type Out = mpsc::UnboundedSender<ServerMsg>;
type Streams = Arc<Mutex<HashMap<u64, AbortHandle>>>;

pub async fn serve(rt: Runtime, listener: UnixListener, idle_timeout: Duration) {
    let clients = Arc::new(AtomicUsize::new(0));
    let next_conn = AtomicU64::new(0);
    let disconnected = Arc::new(Notify::new());
    let mut connected_once = false;

    let mut term = signal(SignalKind::terminate()).expect("failed to install SIGTERM handler");
    let mut int = signal(SignalKind::interrupt()).expect("failed to install SIGINT handler");
    let mut hup = signal(SignalKind::hangup()).expect("failed to install SIGHUP handler");

    let idle = tokio::time::sleep(idle_timeout);
    tokio::pin!(idle);

    loop {
        tokio::select! {
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => {
                    connected_once = true;
                    clients.fetch_add(1, Ordering::SeqCst);
                    let conn = next_conn.fetch_add(1, Ordering::SeqCst);
                    let rt = rt.clone();
                    let clients = clients.clone();
                    let disconnected = disconnected.clone();
                    tokio::spawn(async move {
                        handle_connection(rt, stream, conn).await;
                        clients.fetch_sub(1, Ordering::SeqCst);
                        disconnected.notify_one();
                    });
                }
                Err(e) => eprintln!("accept failed: {e}"),
            },
            _ = disconnected.notified() => {
                if clients.load(Ordering::SeqCst) == 0 {
                    eprintln!("last client disconnected, shutting down");
                    break;
                }
            }
            _ = &mut idle, if !connected_once => {
                eprintln!("no client connected, shutting down");
                break;
            }
            _ = term.recv() => break,
            _ = int.recv() => break,
            _ = hup.recv() => break,
        }
    }
}

async fn handle_connection(rt: Runtime, stream: UnixStream, conn: ConnId) {
    let (rd, mut wr) = stream.into_split();
    let (out, mut out_rx) = mpsc::unbounded_channel::<ServerMsg>();

    let writer = tokio::spawn(async move {
        while let Some(msg) = out_rx.recv().await {
            if write_msg(&mut wr, &msg).await.is_err() {
                break;
            }
        }
    });

    let mut events = rt.subscribe();
    let _ = out.send(ServerMsg::Hello(Hello {
        workspace: rt.workspace().to_string(),
        model: rt.model(),
        generations: rt.active_generations(),
    }));

    let events_task = {
        let out = out.clone();
        tokio::spawn(async move {
            loop {
                let event = match events.recv().await {
                    Ok(event) => event,
                    Err(RecvError::Lagged(_)) => Event::Resync,
                    Err(RecvError::Closed) => break,
                };
                if out.send(ServerMsg::Event { event }).is_err() {
                    break;
                }
            }
        })
    };

    let streams: Streams = Arc::new(Mutex::new(HashMap::new()));
    let mut reader = BufReader::new(rd);
    let mut buf = String::new();
    loop {
        let msg = match read_msg::<_, ClientMsg>(&mut reader, &mut buf).await {
            Ok(Some(msg)) => msg,
            Ok(None) => break,
            Err(e) => {
                eprintln!("bad client message: {e}");
                break;
            }
        };

        match msg.request {
            Request::Stream { request } => {
                let mut streams_guard = streams.lock().unwrap();
                let task = tokio::spawn(proxy_stream(
                    rt.clone(),
                    msg.id,
                    request,
                    out.clone(),
                    streams.clone(),
                ));
                streams_guard.insert(msg.id, task.abort_handle());
            }
            Request::Cancel { stream } => {
                if let Some(task) = streams.lock().unwrap().remove(&stream) {
                    task.abort();
                }
                let _ = out.send(ServerMsg::Response {
                    id: msg.id,
                    result: Ok(Response::Ok),
                });
            }
            request => {
                let rt = rt.clone();
                let out = out.clone();
                tokio::spawn(async move {
                    let result = handle_request(&rt, conn, request).await;
                    let _ = out.send(ServerMsg::Response { id: msg.id, result });
                });
            }
        }
    }

    for (_, task) in streams.lock().unwrap().drain() {
        task.abort();
    }
    events_task.abort();
    rt.disconnect(conn).await;
    drop(out);
    let _ = events_task.await;
    let _ = writer.await;
}

async fn proxy_stream(rt: Runtime, id: u64, request: rai_ai::Request, out: Out, streams: Streams) {
    let mut rx = rt.stream(&request);
    let mut result = Ok(Response::Ok);
    while let Some(event) = rx.recv().await {
        match event {
            Ok(event) => {
                if out.send(ServerMsg::Stream { id, event }).is_err() {
                    break;
                }
            }
            Err(e) => {
                result = Err(e);
                break;
            }
        }
    }
    streams.lock().unwrap().remove(&id);
    let _ = out.send(ServerMsg::Response { id, result });
}

fn summaries(nodes: Vec<Node>) -> Vec<NodeSummary> {
    nodes.iter().map(Node::summary).collect()
}

async fn handle_request(rt: &Runtime, conn: ConnId, request: Request) -> Result<Response, String> {
    match request {
        Request::Children { parent } => {
            let nodes = rt.read(move |s| s.children(parent.as_deref())).await?;
            Ok(Response::Summaries(summaries(nodes)))
        }
        Request::Exchange { user_id } => {
            let id = user_id.clone();
            let (chain, forks) = rt
                .read(move |s| Ok((s.exchange_chain(&id)?, s.exchange_forks(&id)?)))
                .await?;
            Ok(Response::Exchange(exchange_view(user_id, chain, forks)))
        }
        Request::Path { node } => Ok(Response::Path(rt.read(move |s| s.path(&node)).await?)),
        Request::PathSummaries { node } => {
            let nodes = rt.read(move |s| s.path(&node)).await?;
            Ok(Response::Summaries(summaries(nodes)))
        }
        Request::Node { id } => Ok(Response::Node(rt.read(move |s| s.node(&id)).await?)),
        Request::Search { query } => {
            let nodes = rt.read(move |s| s.search(&query, SEARCH_LIMIT)).await?;
            Ok(Response::Summaries(summaries(nodes)))
        }
        Request::InsertNode { node, generation } => {
            Ok(Response::Node(Some(rt.insert_node(node, generation).await?)))
        }
        Request::UpdateNode { node } => {
            rt.update_node(node).await?;
            Ok(Response::Ok)
        }
        Request::InsertGeneration { generation } => {
            rt.insert_generation(conn, generation).await?;
            Ok(Response::Ok)
        }
        Request::UpdateGeneration { generation } => {
            rt.update_generation(generation).await?;
            Ok(Response::Ok)
        }
        Request::Stream { .. } | Request::Cancel { .. } => {
            Err("Stream requests are handled by the connection".to_string())
        }
    }
}

fn exchange_view(user_id: String, chain: Vec<Node>, forks: Vec<Node>) -> ExchangeView {
    let position: HashMap<&str, usize> = chain
        .iter()
        .enumerate()
        .map(|(i, n)| (n.id.as_str(), i))
        .collect();

    let mut forks: Vec<(usize, usize, Node)> = forks
        .into_iter()
        .enumerate()
        .map(|(order, n)| {
            let interior = n.fork_kind != Some(ForkKind::Tail);
            let pos = n
                .parent_id
                .as_deref()
                .and_then(|p| position.get(p).copied())
                .unwrap_or(usize::MAX);
            let group = if interior { pos } else { usize::MAX };
            (group, order, n)
        })
        .collect();
    forks.sort_by_key(|(group, order, _)| (*group, *order));

    ExchangeView {
        user_id,
        chain: summaries(chain),
        forks: forks.into_iter().map(|(_, _, n)| n.summary()).collect(),
    }
}
