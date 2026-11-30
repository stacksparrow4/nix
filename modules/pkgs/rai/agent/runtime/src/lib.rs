mod server;
mod writer;

use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, Mutex},
};

use rai_ai::{ModelInfo, Provider, Request, StreamEvent};
use rai_protocol::Event;
use rai_tree::{Body, Generation, GenerationState, Node, Store, now_ms};
use tokio::sync::{broadcast, mpsc};

pub use server::serve;
use writer::{ReadPool, Writer};

const EVENT_CAPACITY: usize = 1024;

pub type ConnId = u64;

struct Running {
    info: Generation,
    conn: ConnId,
}

struct Inner {
    workspace: String,
    provider: Arc<dyn Provider>,
    writer: Writer,
    readers: Arc<ReadPool>,
    events: broadcast::Sender<Event>,
    gens: Mutex<HashMap<String, Running>>,
}

#[derive(Clone)]
pub struct Runtime {
    inner: Arc<Inner>,
}

impl Runtime {
    pub fn start(
        db_path: PathBuf,
        workspace: String,
        provider: Arc<dyn Provider>,
    ) -> Result<Runtime, String> {
        let store = Store::open(&db_path)?;
        let recovered = store.recover()?;
        if !recovered.is_empty() {
            eprintln!("recovered {} interrupted node(s)", recovered.len());
        }

        let (events, _) = broadcast::channel(EVENT_CAPACITY);
        let (writer, _thread) = Writer::spawn(store, events.clone());

        Ok(Runtime {
            inner: Arc::new(Inner {
                workspace,
                provider,
                writer,
                readers: Arc::new(ReadPool::new(db_path)),
                events,
                gens: Mutex::new(HashMap::new()),
            }),
        })
    }

    pub fn workspace(&self) -> &str {
        &self.inner.workspace
    }

    pub fn model(&self) -> ModelInfo {
        self.inner.provider.info()
    }

    pub fn subscribe(&self) -> broadcast::Receiver<Event> {
        self.inner.events.subscribe()
    }

    pub fn active_generations(&self) -> Vec<Generation> {
        self.inner
            .gens
            .lock()
            .unwrap()
            .values()
            .map(|g| g.info.clone())
            .collect()
    }

    pub fn stream(&self, request: &Request) -> mpsc::Receiver<Result<StreamEvent, String>> {
        self.inner.provider.stream(request)
    }

    pub async fn read<T: Send + 'static>(
        &self,
        f: impl FnOnce(&Store) -> Result<T, String> + Send + 'static,
    ) -> Result<T, String> {
        let readers = self.inner.readers.clone();
        tokio::task::spawn_blocking(move || readers.with(f))
            .await
            .map_err(|e| format!("read task failed: {e}"))?
    }

    pub async fn insert_node(&self, node: Node, generation: Option<String>) -> Result<Node, String> {
        let gen_id = generation.clone();
        let node = self
            .inner
            .writer
            .run(move |s| {
                let mut node = node;
                if let Body::User(_) = node.body {
                    node.fork_kind = Some(s.fork_kind_for(node.parent_id.as_ref())?);
                }
                s.insert_node(&node, gen_id.as_deref())?;
                Ok((node.clone(), vec![Event::NodeCreated(node)]))
            })
            .await?;

        if let Some(generation) = generation
            && let Some(g) = self.inner.gens.lock().unwrap().get_mut(&generation)
        {
            g.info.leaf_node_id = node.id.clone();
        }

        Ok(node)
    }

    pub async fn update_node(&self, node: Node) -> Result<(), String> {
        self.inner
            .writer
            .run(move |s| {
                s.update_node(&node)?;
                Ok(((), vec![Event::NodeUpdated(node)]))
            })
            .await
    }

    pub async fn insert_generation(&self, conn: ConnId, generation: Generation) -> Result<(), String> {
        self.inner.gens.lock().unwrap().insert(
            generation.id.clone(),
            Running {
                info: generation.clone(),
                conn,
            },
        );
        let id = generation.id.clone();
        let result = self
            .inner
            .writer
            .run(move |s| {
                s.insert_generation(&generation)?;
                Ok(((), vec![Event::GenerationStarted(generation)]))
            })
            .await;
        if result.is_err() {
            self.inner.gens.lock().unwrap().remove(&id);
        }
        result
    }

    pub async fn update_generation(&self, generation: Generation) -> Result<(), String> {
        {
            let mut gens = self.inner.gens.lock().unwrap();
            if generation.state == GenerationState::Running {
                if let Some(g) = gens.get_mut(&generation.id) {
                    g.info = generation.clone();
                }
            } else {
                gens.remove(&generation.id);
            }
        }
        self.inner
            .writer
            .run(move |s| {
                s.update_generation(&generation)?;
                let events = if generation.state == GenerationState::Running {
                    vec![]
                } else {
                    vec![Event::GenerationFinished(generation)]
                };
                Ok(((), events))
            })
            .await
    }

    pub async fn disconnect(&self, conn: ConnId) {
        let orphaned: Vec<Generation> = {
            let mut gens = self.inner.gens.lock().unwrap();
            let ids: Vec<String> = gens
                .iter()
                .filter(|(_, g)| g.conn == conn)
                .map(|(id, _)| id.clone())
                .collect();
            ids.iter()
                .filter_map(|id| gens.remove(id))
                .map(|g| g.info)
                .collect()
        };

        for generation in orphaned {
            let id = generation.id.clone();
            let result = self
                .inner
                .writer
                .run(move |s| {
                    let mut generation = generation;
                    let mut events = vec![];
                    if let Some(mut leaf) = s.node(&generation.leaf_node_id)?
                        && leaf.status.is_running()
                    {
                        leaf.mark_aborted();
                        s.update_node(&leaf)?;
                        events.push(Event::NodeUpdated(leaf));
                    }
                    generation.state = GenerationState::Aborted;
                    generation.finished_at = Some(now_ms());
                    s.update_generation(&generation)?;
                    events.push(Event::GenerationFinished(generation));
                    Ok(((), events))
                })
                .await;
            if let Err(e) = result {
                eprintln!("failed to abort generation {id}: {e}");
            }
        }
    }
}
