use rai_ai::{ModelInfo, StreamEvent};
use rai_tree::{Generation, Node, NodeId, NodeSummary};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use tokio::io::{AsyncBufRead, AsyncBufReadExt, AsyncWrite, AsyncWriteExt};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ClientMsg {
    pub id: u64,
    pub request: Request,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum Request {
    Children { parent: Option<NodeId> },
    Exchange { user_id: NodeId },
    Path { node: NodeId },
    PathSummaries { node: NodeId },
    Node { id: NodeId },
    Search { query: String },
    InsertNode { node: Node, generation: Option<String> },
    UpdateNode { node: Node },
    InsertGeneration { generation: Generation },
    UpdateGeneration { generation: Generation },
    Stream { request: rai_ai::Request },
    Cancel { stream: u64 },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExchangeView {
    pub user_id: NodeId,
    pub chain: Vec<NodeSummary>,
    pub forks: Vec<NodeSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Response {
    Summaries(Vec<NodeSummary>),
    Exchange(ExchangeView),
    Path(Vec<Node>),
    Node(Option<Node>),
    Ok,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", content = "value", rename_all = "snake_case")]
pub enum Event {
    NodeCreated(Node),
    NodeUpdated(Node),
    GenerationStarted(Generation),
    GenerationFinished(Generation),
    Resync,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub workspace: String,
    pub model: ModelInfo,
    pub generations: Vec<Generation>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Hello(Hello),
    Response {
        id: u64,
        result: Result<Response, String>,
    },
    Stream {
        id: u64,
        event: StreamEvent,
    },
    Event {
        event: Event,
    },
}

pub async fn write_msg<W: AsyncWrite + Unpin, T: Serialize>(
    w: &mut W,
    msg: &T,
) -> std::io::Result<()> {
    let mut line = serde_json::to_vec(msg).map_err(std::io::Error::other)?;
    line.push(b'\n');
    w.write_all(&line).await?;
    w.flush().await
}

pub async fn read_msg<R: AsyncBufRead + Unpin, T: DeserializeOwned>(
    r: &mut R,
    buf: &mut String,
) -> std::io::Result<Option<T>> {
    loop {
        buf.clear();
        if r.read_line(buf).await? == 0 {
            return Ok(None);
        }
        if buf.trim().is_empty() {
            continue;
        }
        return serde_json::from_str(buf)
            .map(Some)
            .map_err(std::io::Error::other);
    }
}
