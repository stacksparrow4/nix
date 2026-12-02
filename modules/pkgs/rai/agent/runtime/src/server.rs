use std::{
    collections::HashMap,
    sync::{
        Arc,
        atomic::{AtomicU64, AtomicUsize, Ordering},
    },
    time::Duration,
};

use rai_protocol::{
    ClientMsg, EndpointList, Event, ExchangeView, Hello, Request, Response, ServerMsg, read_msg,
    write_msg,
};
use rai_tree::{ForkKind, Node, NodeSummary, SandboxMode, SpawnRef};
use tokio::{
    io::BufReader,
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
    sync::{Notify, broadcast::error::RecvError, mpsc},
};

use crate::{ConnId, Runtime};

const SEARCH_LIMIT: usize = 500;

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
            _ = disconnected.notified() => {}
            _ = rt.generation_finished() => {}
            _ = &mut idle, if !connected_once => {
                eprintln!("no client connected, shutting down");
                break;
            }
            _ = term.recv() => break,
            _ = int.recv() => break,
            _ = hup.recv() => break,
        }

        if connected_once && clients.load(Ordering::SeqCst) == 0 && rt.running() == 0 {
            eprintln!("no clients and no running generations, shutting down");
            break;
        }
    }
}

fn visible(rt: &Runtime, conn: ConnId, event: &Event) -> bool {
    match event {
        Event::SandboxReady(info) | Event::SandboxGone(info) => {
            info.mode != SandboxMode::Session || rt.session_of(conn).as_deref() == Some(&info.id)
        }
        _ => true,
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
        models: rt.models(),
        default_model: rt.default_model().to_string(),
        generations: rt.active_generations(),
        pins: rt.pins(),
        queues: rt.queues(),
    }));

    let events_task = {
        let out = out.clone();
        let rt = rt.clone();
        tokio::spawn(async move {
            loop {
                let event = match events.recv().await {
                    Ok(event) => event,
                    Err(RecvError::Lagged(_)) => Event::Resync,
                    Err(RecvError::Closed) => break,
                };
                if !visible(&rt, conn, &event) {
                    continue;
                }
                if out.send(ServerMsg::Event { event }).is_err() {
                    break;
                }
            }
        })
    };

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

        let rt = rt.clone();
        let out = out.clone();
        tokio::spawn(async move {
            let result = handle_request(&rt, conn, msg.request).await;
            let _ = out.send(ServerMsg::Response { id: msg.id, result });
        });
    }

    events_task.abort();
    rt.disconnect(conn);
    drop(out);
    let _ = events_task.await;
    let _ = writer.await;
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
        Request::Subagents { turn } => {
            let nodes = rt.read(move |s| s.subagents_of(&turn)).await?;
            Ok(Response::Summaries(summaries(nodes)))
        }
        Request::Search { query } => {
            let hits = rt
                .read(move |s| {
                    let mut roots: HashMap<String, Option<SpawnRef>> = HashMap::new();
                    let mut hits = vec![];
                    for node in s.search(&query, SEARCH_LIMIT)? {
                        let mut summary = node.summary();
                        if summary.spawned_by.is_none() && node.exchange_root_id != node.id {
                            let root = node.exchange_root_id.clone();
                            if !roots.contains_key(&root) {
                                let spawn = s.node(&root)?.and_then(|r| r.spawned_by);
                                roots.insert(root.clone(), spawn);
                            }
                            summary.spawned_by = roots[&root].clone();
                        }
                        hits.push(summary);
                    }
                    Ok(hits)
                })
                .await?;
            Ok(Response::Summaries(hits))
        }
        Request::Attach { session } => Ok(Response::Sandboxes(rt.attach(conn, session).await?)),
        Request::Submit {
            parent,
            text,
            sandbox,
            model,
            thinking,
            daybreak,
            subagent_model,
        } => Ok(Response::Submitted(
            rt.submit(
                conn,
                parent,
                text,
                sandbox,
                model,
                thinking,
                daybreak,
                subagent_model,
            )
            .await?,
        )),
        Request::Abort { generation } => Ok(Response::Dequeued(rt.abort(&generation)?)),
        Request::Queue {
            generation,
            kind,
            text,
        } => {
            rt.queue(&generation, kind, text)?;
            Ok(Response::Ok)
        }
        Request::Dequeue { generation } => Ok(Response::Dequeued(rt.dequeue(&generation)?)),
        Request::Endpoints { model } => Ok(Response::Endpoints(EndpointList {
            rows: rt.endpoints(&model).await?,
            model,
        })),
        Request::Pin { model, pin } => {
            rt.pin(model, pin)?;
            Ok(Response::Ok)
        }
        Request::RefreshPin { model } => Ok(Response::PinCost(rt.refresh_pin(&model).await)),
        Request::Complete { sandbox, prefix } => {
            Ok(Response::Completions(rt.complete(conn, &sandbox, &prefix).await?))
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
