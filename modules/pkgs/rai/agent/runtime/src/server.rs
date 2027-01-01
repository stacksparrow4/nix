use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
    time::Duration,
};

use rai_ai::{LoginControl, LoginEvent};
use rai_protocol::{
    AuthMethod, ClientMsg, CostEntry, EndpointList, Event, ExchangeView, Hello, Request, Response, ServerMsg,
    read_msg, write_msg,
};
use rai_tree::{ForkKind, Node, NodeSummary, SandboxMode};
use tokio::{
    io::BufReader,
    net::{UnixListener, UnixStream},
    signal::unix::{SignalKind, signal},
    sync::{broadcast::error::RecvError, mpsc},
    task::JoinSet,
};

use crate::{ConnId, Runtime};

const SEARCH_LIMIT: usize = 500;
const LOGIN_GONE: &str = "Login is no longer running";

type Logins = Arc<Mutex<HashMap<u64, LoginControl>>>;

pub async fn serve(rt: Runtime, listener: UnixListener, idle_timeout: Duration) {
    let mut conns = JoinSet::new();
    let mut next_conn: ConnId = 0;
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
                    conns.spawn(handle_connection(rt.clone(), stream, next_conn));
                    next_conn += 1;
                }
                Err(e) => eprintln!("accept failed: {e}"),
            },
            Some(_) = conns.join_next(), if !conns.is_empty() => {}
            _ = rt.generation_finished() => {}
            _ = &mut idle, if !connected_once => {
                eprintln!("no client connected, shutting down");
                break;
            }
            _ = term.recv() => break,
            _ = int.recv() => break,
            _ = hup.recv() => break,
        }

        if connected_once && conns.is_empty() && rt.running() == 0 {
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
    let (goal, goal_config) = rt.goal_info();
    let _ = out.send(ServerMsg::Hello(Hello {
        workspace: rt.workspace().to_string(),
        models: rt.models(),
        scoped_models: rt.scoped_models().to_vec(),
        default_model: rt.default_model(),
        default_hide_thinking: rt.default_hide_thinking(),
        notices: rt.model_notices(),
        generations: rt.active_generations(),
        pins: rt.pins(),
        queues: rt.queues(),
        goal,
        goal_config,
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

    let logins = Logins::default();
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

        let id = msg.id;
        let request = match msg.request {
            request @ Request::GoalConfigure { .. } => {
                let result = handle_request(&rt, conn, request).await;
                let _ = out.send(ServerMsg::Response { id, result });
                continue;
            }
            Request::Login { provider, method } => {
                tokio::spawn(run_login(
                    rt.clone(),
                    out.clone(),
                    logins.clone(),
                    id,
                    provider,
                    method,
                ));
                continue;
            }
            Request::LoginAnswer {
                login,
                prompt,
                value,
            } => {
                let result = match logins.lock().unwrap().get(&login) {
                    Some(control) => {
                        control.answer(prompt, &value);
                        Ok(Response::Ok)
                    }
                    None => Err(LOGIN_GONE.to_string()),
                };
                let _ = out.send(ServerMsg::Response { id, result });
                continue;
            }
            Request::LoginCancel { login } => {
                if let Some(control) = logins.lock().unwrap().get(&login) {
                    control.cancel();
                }
                let _ = out.send(ServerMsg::Response {
                    id,
                    result: Ok(Response::Ok),
                });
                continue;
            }
            request => request,
        };

        let rt = rt.clone();
        let out = out.clone();
        tokio::spawn(async move {
            let result = handle_request(&rt, conn, request).await;
            let _ = out.send(ServerMsg::Response { id, result });
        });
    }

    for control in logins.lock().unwrap().values() {
        control.cancel();
    }
    events_task.abort();
    rt.disconnect(conn);
    drop(out);
    let _ = events_task.await;
    let _ = writer.await;
}

async fn run_login(
    rt: Runtime,
    out: mpsc::UnboundedSender<ServerMsg>,
    logins: Logins,
    id: u64,
    provider: String,
    method: AuthMethod,
) {
    let result = match rt.bridge().login(&provider, method).await {
        Err(e) => Err(e),
        Ok(mut login) => {
            logins.lock().unwrap().insert(id, login.control.clone());
            let mut result = Err(LOGIN_GONE.to_string());
            while let Some(event) = login.events.recv().await {
                match event {
                    LoginEvent::Update(update) => {
                        let event = Event::Login { login: id, update };
                        let _ = out.send(ServerMsg::Event { event });
                    }
                    LoginEvent::Done => {
                        result = Ok(Response::Models(rt.model_list()));
                        break;
                    }
                    LoginEvent::Failed(e) => {
                        result = Err(e);
                        break;
                    }
                }
            }
            logins.lock().unwrap().remove(&id);
            result
        }
    };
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
        Request::Path { node } => Ok(Response::Path(
            rt.read(move |s| s.display_path(&node)).await?,
        )),
        Request::Costs { node } => {
            let nodes = rt.read(move |s| s.cost_nodes(&node)).await?;
            Ok(Response::Costs(
                nodes
                    .into_iter()
                    .map(|n| CostEntry {
                        exchange_root_id: n.exchange_root_id.clone(),
                        spawned_by_turn: n.spawned_by.as_ref().map(|s| s.turn_id.clone()),
                        cost: n
                            .turn()
                            .and_then(|t| t.message.usage())
                            .map_or(0.0, |u| u.cost.total),
                        id: n.id,
                    })
                    .collect(),
            ))
        }
        Request::PathSummaries { node } => {
            let nodes = rt.read(move |s| s.graph_path(&node)).await?;
            Ok(Response::Summaries(summaries(nodes)))
        }
        Request::Node { id } => Ok(Response::Node(rt.read(move |s| s.node(&id)).await?)),
        Request::Subagents { turn } => {
            let nodes = rt.read(move |s| s.subagents_of(&turn)).await?;
            Ok(Response::Summaries(summaries(nodes)))
        }
        Request::Search { query } => {
            let hits = rt.read(move |s| s.search(&query, SEARCH_LIMIT)).await?;
            Ok(Response::Summaries(summaries(hits)))
        }
        Request::Attach { session } => Ok(Response::Sandboxes(rt.attach(conn, session)?)),
        Request::Submit {
            parent,
            text,
            images,
            launch,
            reset,
        } => Ok(Response::Submitted(
            rt.submit(conn, parent, text, images, launch, reset).await?,
        )),
        Request::GoalStart {
            parent,
            generation,
            launch,
        } => Ok(
            match rt.goal_start(conn, parent, generation, launch).await?
            {
                Some(submitted) => Response::Submitted(submitted),
                None => Response::Ok,
            },
        ),
        Request::GoalLastLap { value } => rt.goal_last_lap(value).map(|()| Response::Ok),
        Request::GoalConfigure { config } => rt.goal_configure(config).map(|()| Response::Ok),
        Request::SubagentLimit { limit } => {
            rt.subagent_limit(conn, limit);
            Ok(Response::Ok)
        }
        Request::GoalHandover => rt.goal_handover().map(|()| Response::Ok),
        Request::GoalCancel => rt.goal_cancel().map(|()| Response::Ok),
        Request::Abort { generation } => Ok(Response::Dequeued(rt.abort(&generation)?)),
        Request::Queue { generation, message } => rt.queue(&generation, message).map(|()| Response::Ok),
        Request::Dequeue { generation } => Ok(Response::Dequeued(rt.dequeue(&generation)?)),
        Request::Endpoints { model } => Ok(Response::Endpoints(EndpointList {
            rows: rt.endpoints(&model).await?,
            model,
        })),
        Request::Usage { model } => Ok(Response::Usage(rt.usage(&model).await)),
        Request::Pin { model, pin } => rt.pin(model, pin).map(|()| Response::Ok),
        Request::RefreshPin { model } => Ok(Response::PinCost(rt.refresh_pin(&model).await)),
        Request::Complete { sandbox, prefix } => Ok(Response::Completions(
            rt.complete(conn, &sandbox, &prefix).await?,
        )),
        Request::AuthProviders => Ok(Response::AuthProviders(
            rt.bridge().auth_providers().await?,
        )),
        Request::Logout { provider } => {
            rt.bridge().logout(&provider).await?;
            Ok(Response::Models(rt.model_list()))
        }
        Request::Login { .. } | Request::LoginAnswer { .. } | Request::LoginCancel { .. } => {
            Err(LOGIN_GONE.to_string())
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
                .or(n.spawned_by.as_ref().map(|s| s.turn_id.as_str()))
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
