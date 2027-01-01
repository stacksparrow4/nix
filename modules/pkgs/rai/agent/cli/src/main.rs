use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use rai_agent::Tools;
use rai_ai::{Bridge, Daybreak, SubagentLimit, SubagentModel};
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
    pi_bridge: PathBuf,
    bash: bool,
    web_search: Option<PathBuf>,
    subagents: bool,
    manager: bool,
    models: Option<Vec<String>>,
    default_goal: Option<rai_protocol::GoalConfig>,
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
    subagent_limit: Option<SubagentLimit>,
    nvim: PathBuf,
    exports: PathBuf,
    prompt: Option<String>,
}

#[derive(Deserialize, Default)]
#[serde(rename_all = "camelCase", deny_unknown_fields, default)]
struct UserConfig {
    default_model: Option<String>,
    scoped_models: Vec<String>,
    default_hide_thinking: bool,
}

fn read_user_config() -> Result<UserConfig, String> {
    let raw = match std::fs::read_to_string(USER_CONFIG_PATH) {
        Ok(raw) => raw,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(UserConfig::default()),
        Err(e) => return Err(format!("Failed to read {USER_CONFIG_PATH}: {e}")),
    };
    if raw.trim().is_empty() {
        return Ok(UserConfig::default());
    }
    serde_json::from_str(&raw).map_err(|e| format!("Invalid {USER_CONFIG_PATH}: {e}"))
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
    let user = read_user_config()?;
    let allowed = config.models;
    if allowed.as_ref().is_some_and(Vec::is_empty) {
        return Err("models-list must not be empty".to_string());
    }

    let bridge = Bridge::start(config.pi_bridge).await?;

    let rt = Runtime::start(
        RuntimeConfig {
            db_path: PathBuf::from(DB_PATH),
            sandbox_dir: PathBuf::from(SANDBOX_DIR),
            pins_path: PathBuf::from(PINS_PATH),
            workspace: config.workspace,
            system_prompt: config.system_prompt,
            tools: Tools {
                bash: config.bash,
                web_search: config.web_search,
                task: config.subagents,
                read_image: config.bash,
            },
            manager: config.manager,
            preferred_model: user.default_model,
            scoped_models: user.scoped_models,
            default_hide_thinking: user.default_hide_thinking,
            allowed,
            default_goal: config.default_goal.unwrap_or_default(),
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
    let model = config.model.or_else(|| hello.default_model.clone());
    let subagent_model = config.subagent_model.unwrap_or_default();
    let startup = rai_tui::Startup {
        session: config.session,
        mode: config.mode,
        model,
        daybreak: config.daybreak,
        subagent_model,
        subagent_limit: config.subagent_limit.unwrap_or_default(),
        nvim: config.nvim,
        exports: config.exports,
        prompt: config.prompt,
        default_hide_thinking: hello.default_hide_thinking,
    };
    rai_tui::run(conn, hello, incoming, startup).await
}
