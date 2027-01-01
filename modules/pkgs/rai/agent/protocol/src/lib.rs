pub mod client;

pub use rai_ai::{
    AssistantMessage, AuthEvent, AuthLink, AuthMethod, AuthOption, AuthPrompt, AuthProvider,
    AuthState, Content, LoginUpdate, Daybreak, EndpointRow, INHERIT, ModelInfo, OFF, OPENROUTER, Pin, PiStop,
    ROUTING_API, StopReason, SubagentLimit, SubagentModel, Thinking, TokenUsage, ToolCall, UsageCredits,
    UsageInfo, UsageSnapshot, UsageSource, UsageWindow, parse_percent, percentiles, routable,
};
pub use rai_tree::{
    Attachment, BashResult, Body, CACHE_TTL_MS, CacheMiss, ForkKind, Generation, GenerationState,
    Node, NodeId, NodeKind, NodeStatus, NodeSummary, SandboxMode, SpawnRef, ToolImage, ToolResult,
    ToolState, ToolSummary, TurnPayload, UserBash, UserPayload, cache_misses, context_percent,
    context_used, now_ms, one_line, tool_label,
};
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
    Costs { node: NodeId },
    PathSummaries { node: NodeId },
    Node { id: NodeId },
    Subagents { turn: NodeId },
    Search { query: String },
    Attach { session: Option<String> },
    Submit {
        parent: Option<NodeId>,
        text: String,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        images: Vec<Attachment>,
        #[serde(flatten)]
        launch: LaunchParams,
        #[serde(default)]
        reset: bool,
    },
    GoalStart {
        parent: Option<NodeId>,
        generation: Option<String>,
        #[serde(flatten)]
        launch: LaunchParams,
    },
    GoalLastLap { value: Option<bool> },
    GoalConfigure { config: GoalConfig },
    SubagentLimit { limit: SubagentLimit },
    GoalHandover,
    GoalCancel,
    Abort { generation: String },
    Queue {
        generation: String,
        #[serde(flatten)]
        message: Queued,
    },
    Dequeue { generation: String },
    Endpoints { model: String },
    Usage { model: String },
    Pin { model: String, pin: Pin },
    RefreshPin { model: String },
    Complete { sandbox: String, prefix: String },
    AuthProviders,
    Login { provider: String, method: AuthMethod },
    LoginAnswer { login: u64, prompt: u64, value: String },
    LoginCancel { login: u64 },
    Logout { provider: String },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct LaunchParams {
    pub sandbox: String,
    pub model: String,
    pub thinking: Thinking,
    pub daybreak: Option<Daybreak>,
    #[serde(default)]
    pub subagent_model: SubagentModel,
    #[serde(default)]
    pub subagent_limit: SubagentLimit,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum QueueKind {
    Steer,
    FollowUp,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct Queued {
    pub kind: QueueKind,
    pub text: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<Attachment>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SandboxState {
    Starting,
    Ready,
    Gone,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct SandboxInfo {
    pub id: String,
    pub mode: SandboxMode,
    pub state: SandboxState,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Submitted {
    pub user: Node,
    pub generation: Generation,
    pub notice: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum GoalPhase {
    Running,
    LastLap,
    Handover,
    Retrying,
}

impl GoalPhase {
    pub fn label(self) -> Option<&'static str> {
        match self {
            GoalPhase::Running => None,
            GoalPhase::LastLap => Some("last lap"),
            GoalPhase::Handover => Some("handover"),
            GoalPhase::Retrying => Some("retrying"),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct GoalInfo {
    pub lap: u32,
    pub phase: GoalPhase,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct GoalConfig {
    #[serde(default)]
    pub goal: String,
    pub limit: Option<f64>,
    pub check: Option<String>,
}

impl GoalConfig {
    pub fn validate(&self) -> Result<(), String> {
        if let Some(limit) = self.limit
            && !(limit > 0.0 && limit <= 100.0)
        {
            return Err("Goal limit must be greater than 0 and at most 100".into());
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct EndpointList {
    pub model: String,
    pub rows: Vec<EndpointRow>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ModelList {
    pub models: Vec<ModelInfo>,
    pub configured: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CostChange {
    pub model: String,
    pub pin: Pin,
    pub previous: Option<f64>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Completion {
    pub value: String,
    pub dir: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ExchangeView {
    pub user_id: NodeId,
    pub chain: Vec<NodeSummary>,
    pub forks: Vec<NodeSummary>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CostEntry {
    pub id: NodeId,
    pub exchange_root_id: NodeId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub spawned_by_turn: Option<NodeId>,
    pub cost: f64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub enum Response {
    Summaries(Vec<NodeSummary>),
    Exchange(ExchangeView),
    Path(Vec<Node>),
    Costs(Vec<CostEntry>),
    Node(Option<Node>),
    Sandboxes(Vec<SandboxInfo>),
    Submitted(Submitted),
    Endpoints(EndpointList),
    Usage(Option<UsageInfo>),
    PinCost(Option<CostChange>),
    Completions(Vec<Completion>),
    Dequeued(Vec<Queued>),
    Goal(Option<GoalInfo>),
    AuthProviders(Vec<AuthProvider>),
    Models(ModelList),
    Ok,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "event", content = "value", rename_all = "snake_case")]
pub enum Event {
    NodeCreated(Node),
    NodeUpdated(Node),
    GenerationStarted(Generation),
    GenerationFinished(Generation),
    SandboxReady(SandboxInfo),
    SandboxGone(SandboxInfo),
    QueueChanged {
        generation: String,
        queue: Vec<Queued>,
    },
    GoalChanged {
        config: GoalConfig,
        goal: Option<GoalInfo>,
        notice: Option<String>,
    },
    ModelsChanged {
        models: Vec<ModelInfo>,
    },
    Login {
        login: u64,
        update: LoginUpdate,
    },
    Resync,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Hello {
    pub workspace: String,
    pub models: Vec<ModelInfo>,
    pub default_model: Option<String>,
    #[serde(default)]
    pub scoped_models: Vec<String>,
    #[serde(default)]
    pub default_hide_thinking: bool,
    #[serde(default)]
    pub notices: Vec<String>,
    pub generations: Vec<Generation>,
    pub pins: std::collections::HashMap<String, Pin>,
    pub queues: std::collections::HashMap<String, Vec<Queued>>,
    #[serde(default)]
    pub goal: Option<GoalInfo>,
    pub goal_config: GoalConfig,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ServerMsg {
    Hello(Hello),
    Response {
        id: u64,
        result: Result<Response, String>,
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
