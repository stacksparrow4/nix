use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use rai_agent::Tools;
use rai_ai::{Bridge, Daybreak, SubagentModel};
use rai_protocol::client::Connection;
use rai_runtime::{Runtime, RuntimeConfig};
use rai_tree::SandboxMode;
use serde::Deserialize;

const CONFIG_PATH: &str = "/rai/config.json";
const USER_CONFIG_PATH: &str = "/rai/user-config.json";
const DB_PATH: &str = "/rai/db/rai.db";
const SANDBOX_DIR: &str = "/rai/sandboxes";
const PINS_PATH: &str = "/rai/pins.json";
const SERVER_SOCKET: &str = "/rai/run/server.sock";
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "snake_case")]
enum Config {
    Server(ServerConfig),
    Client(ClientConfig),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ServerConfig {
    workspace: String,
    system_prompt: String,
    subagent_system_prompt: String,
    pi_bridge: PathBuf,
    bash: bool,
    web_search: Option<PathBuf>,
    subagents: bool,
    models: Option<Vec<String>>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct ClientConfig {
    socket: PathBuf,
    session: Option<String>,
    mode: SandboxMode,
    model: Option<String>,
    daybreak: Option<Daybreak>,
    subagent_model: Option<SubagentModel>,
    default_goal: Option<String>,
    goal_limit: Option<f64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UserConfig {
    default_model: String,
}

fn read_json<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let raw = std::fs::read_to_string(path).map_err(|e| format!("Failed to read {path}: {e}"))?;
    serde_json::from_str(&raw).map_err(|e| format!("Invalid {path}: {e}"))
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()
        .expect("failed to start tokio");

    if let Err(e) = runtime.block_on(run()) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

async fn run() -> Result<(), String> {
    match read_json(CONFIG_PATH)? {
        Config::Server(config) => serve(config).await,
        Config::Client(config) => client(config).await,
    }
}

async fn serve(config: ServerConfig) -> Result<(), String> {
    let user: UserConfig = read_json(USER_CONFIG_PATH)?;

    let bridge = Bridge::start(config.pi_bridge).await?;
    bridge.model(&user.default_model).map_err(|_| {
        format!(
            "defaultModel '{}' is not an available pi model",
            user.default_model
        )
    })?;

    let allowed = config.models;
    if let Some(allowed) = &allowed
        && let Some(missing) = allowed.iter().find(|m| bridge.model(m).is_err())
    {
        return Err(format!(
            "models-list entry '{missing}' is not an available pi model"
        ));
    }

    let default_model = match &allowed {
        Some(allowed) if !allowed.contains(&user.default_model) => allowed
            .first()
            .cloned()
            .ok_or("models-list must not be empty")?,
        _ => user.default_model,
    };

    let rt = Runtime::start(
        RuntimeConfig {
            db_path: PathBuf::from(DB_PATH),
            sandbox_dir: PathBuf::from(SANDBOX_DIR),
            pins_path: PathBuf::from(PINS_PATH),
            workspace: config.workspace,
            system_prompt: config.system_prompt,
            subagent_system_prompt: config.subagent_system_prompt,
            tools: Tools {
                bash: config.bash,
                web_search: config.web_search,
                task: config.subagents,
            },
            default_model,
            allowed,
        },
        bridge,
    )?;

    let socket = Path::new(SERVER_SOCKET);
    let _ = std::fs::remove_file(socket);
    let listener = tokio::net::UnixListener::bind(socket)
        .map_err(|e| format!("Failed to bind {SERVER_SOCKET}: {e}"))?;
    let _ = std::fs::set_permissions(socket, std::fs::Permissions::from_mode(0o600));

    eprintln!("rai server listening on {SERVER_SOCKET}");
    rai_runtime::serve(rt, listener, IDLE_TIMEOUT).await;
    let _ = std::fs::remove_file(socket);
    Ok(())
}

async fn client(config: ClientConfig) -> Result<(), String> {
    let (conn, hello, incoming) = Connection::connect(&config.socket).await?;
    let model = config.model.unwrap_or_else(|| hello.default_model.clone());
    if !hello.models.iter().any(|m| m.key() == model) {
        return Err(format!("Unknown model '{model}'"));
    }
    let subagent_model = config.subagent_model.unwrap_or_default();
    if let Some(key) = subagent_model.key()
        && !hello.models.iter().any(|m| m.key() == key)
    {
        return Err(format!("Unknown subagent model '{key}'"));
    }
    let startup = rai_tui::Startup {
        session: config.session,
        mode: config.mode,
        model,
        daybreak: config.daybreak,
        subagent_model,
        default_goal: config.default_goal,
        goal_limit: config.goal_limit,
    };
    rai_tui::run(conn, hello, incoming, startup).await
}
