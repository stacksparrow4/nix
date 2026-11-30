mod connection;

use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use rai_agent::{Agent, Outcome, TurnStore};
use rai_ai::{ModelInfo, Provider, StreamEvent};
use rai_protocol::{Request, Response};
use rai_tree::{
    Body, Generation, GenerationState, Node, NodeId, NodeStatus, UserPayload, new_id, now_ms,
};
use tokio::sync::mpsc;

pub use connection::{Connection, Incoming};
pub use tokio_util::sync::CancellationToken;

fn unexpected(response: Response) -> String {
    format!("Unexpected response from server: {response:?}")
}

fn expect_ok(response: Response) -> Result<(), String> {
    match response {
        Response::Ok => Ok(()),
        other => Err(unexpected(other)),
    }
}

pub struct RemoteProvider {
    pub conn: Arc<Connection>,
    pub info: ModelInfo,
}

impl Provider for RemoteProvider {
    fn info(&self) -> ModelInfo {
        self.info.clone()
    }

    fn stream(&self, req: &rai_ai::Request) -> mpsc::Receiver<Result<StreamEvent, String>> {
        let (id, mut events) = self.conn.stream(req.clone());
        let (tx, rx) = mpsc::channel(256);
        let conn = self.conn.clone();
        tokio::spawn(async move {
            loop {
                tokio::select! {
                    event = events.recv() => match event {
                        Some(event) => {
                            if tx.send(event).await.is_err() {
                                conn.cancel(id);
                                return;
                            }
                        }
                        None => return,
                    },
                    _ = tx.closed() => {
                        conn.cancel(id);
                        return;
                    }
                }
            }
        });
        rx
    }
}

struct RemoteStore {
    conn: Arc<Connection>,
    generation: String,
    leaf: Mutex<NodeId>,
}

#[async_trait]
impl TurnStore for RemoteStore {
    async fn path(&self, leaf: &str) -> Result<Vec<Node>, String> {
        match self
            .conn
            .request(Request::Path {
                node: leaf.to_string(),
            })
            .await?
        {
            Response::Path(nodes) => Ok(nodes),
            other => Err(unexpected(other)),
        }
    }

    async fn insert_turn(&self, node: &Node) -> Result<(), String> {
        let response = self
            .conn
            .request(Request::InsertNode {
                node: node.clone(),
                generation: Some(self.generation.clone()),
            })
            .await?;
        match response {
            Response::Node(Some(_)) => {
                *self.leaf.lock().unwrap() = node.id.clone();
                Ok(())
            }
            other => Err(unexpected(other)),
        }
    }

    async fn update_turn(&self, node: &Node) -> Result<(), String> {
        expect_ok(
            self.conn
                .request(Request::UpdateNode { node: node.clone() })
                .await?,
        )
    }
}

pub struct Submitted {
    pub user: Node,
    pub generation: Generation,
    pub cancel: CancellationToken,
}

#[derive(Clone)]
pub struct Runner {
    conn: Arc<Connection>,
    agent: Arc<Agent>,
}

impl Runner {
    pub fn new(conn: Arc<Connection>, agent: Agent) -> Runner {
        Runner {
            conn,
            agent: Arc::new(agent),
        }
    }

    pub async fn submit(&self, parent: Option<NodeId>, text: String) -> Result<Submitted, String> {
        let id = new_id();
        let user = Node {
            id: id.clone(),
            parent_id: parent,
            body: Body::User(UserPayload { text }),
            status: NodeStatus::Complete,
            stop_reason: None,
            exchange_root_id: id.clone(),
            fork_kind: None,
            created_at: now_ms(),
        };
        let user = match self
            .conn
            .request(Request::InsertNode {
                node: user,
                generation: None,
            })
            .await?
        {
            Response::Node(Some(node)) => node,
            other => return Err(unexpected(other)),
        };

        let generation = Generation {
            id: new_id(),
            root_user_id: id.clone(),
            leaf_node_id: id.clone(),
            state: GenerationState::Running,
            model: self.agent.provider.info().model,
            started_at: now_ms(),
            finished_at: None,
            error: None,
        };
        expect_ok(
            self.conn
                .request(Request::InsertGeneration {
                    generation: generation.clone(),
                })
                .await?,
        )?;

        let cancel = CancellationToken::new();
        tokio::spawn(run(
            self.conn.clone(),
            self.agent.clone(),
            generation.clone(),
            cancel.clone(),
        ));

        Ok(Submitted {
            user,
            generation,
            cancel,
        })
    }
}

async fn run(
    conn: Arc<Connection>,
    agent: Arc<Agent>,
    mut generation: Generation,
    cancel: CancellationToken,
) {
    let store = RemoteStore {
        conn: conn.clone(),
        generation: generation.id.clone(),
        leaf: Mutex::new(generation.leaf_node_id.clone()),
    };
    let outcome = agent.run(&store, &generation.root_user_id, &cancel).await;

    generation.leaf_node_id = store.leaf.into_inner().unwrap();
    generation.finished_at = Some(now_ms());
    match outcome {
        Outcome::Done => generation.state = GenerationState::Done,
        Outcome::Aborted => generation.state = GenerationState::Aborted,
        Outcome::Error(e) => {
            generation.state = GenerationState::Error;
            generation.error = Some(e);
        }
    }
    let _ = conn.request(Request::UpdateGeneration { generation }).await;
}
