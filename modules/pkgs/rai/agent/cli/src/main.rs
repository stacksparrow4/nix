use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use rai_agent::Tools;
use rai_ai::{Bridge, Daybreak, SubagentModel};
use rai_client::Connection;
use rai_runtime::Runtime;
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
#[serde(tag = "role", rename_all = "snake_case", deny_unknown_fields)]
enum Config {
    Server {
        workspace: String,
        system_prompt: String,
        subagent_system_prompt: String,
        pi_bridge: PathBuf,
        bash: bool,
        web_search: Option<PathBuf>,
        subagents: bool,
        models: Option<Vec<String>>,
    },
    Client {
        socket: PathBuf,
        session: Option<String>,
        mode: SandboxMode,
        model: Option<String>,
        daybreak: Option<Daybreak>,
        subagent_model: Option<SubagentModel>,
        default_goal: Option<String>,
        goal_limit: Option<f64>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct UserConfig {
    default_model: String,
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
    let raw = std::fs::read_to_string(CONFIG_PATH)
        .map_err(|e| format!("Failed to read {CONFIG_PATH}: {e}"))?;
    let config: Config =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid {CONFIG_PATH}: {e}"))?;

    match config {
        Config::Server {
            workspace,
            system_prompt,
            subagent_system_prompt,
            pi_bridge,
            bash,
            web_search,
            subagents,
            models,
        } => {
            serve(
                workspace,
                system_prompt,
                subagent_system_prompt,
                Tools {
                    bash,
                    web_search,
                    task: subagents,
                },
                pi_bridge,
                models,
            )
            .await
        }
        Config::Client {
            socket,
            session,
            mode,
            model,
            daybreak,
            subagent_model,
            default_goal,
            goal_limit,
        } => {
            let subagent_model = subagent_model.unwrap_or_default();
            client(
                &socket,
                session,
                mode,
                model,
                daybreak,
                subagent_model,
                default_goal,
                goal_limit,
            )
            .await
        }
    }
}

async fn serve(
    workspace: String,
    system_prompt: String,
    subagent_system_prompt: String,
    tools: Tools,
    pi_bridge: PathBuf,
    allowed: Option<Vec<String>>,
) -> Result<(), String> {
    let raw = std::fs::read_to_string(USER_CONFIG_PATH)
        .map_err(|e| format!("Failed to read {USER_CONFIG_PATH}: {e}"))?;
    let user: UserConfig =
        serde_json::from_str(&raw).map_err(|e| format!("Invalid rai config.json: {e}"))?;

    let bridge = Bridge::start(pi_bridge).await?;
    bridge.model(&user.default_model).map_err(|_| {
        format!(
            "defaultModel '{}' is not an available pi model",
            user.default_model
        )
    })?;

    if let Some(allowed) = &allowed
        && let Some(missing) = allowed.iter().find(|m| bridge.model(m).is_err())
    {
        return Err(format!(
            "models-list entry '{missing}' is not an available pi model"
        ));
    }

    let default_model = match &allowed {
        Some(allowed) if !allowed.contains(&user.default_model) => allowed[0].clone(),
        _ => user.default_model,
    };

    let rt = Runtime::start(
        PathBuf::from(DB_PATH),
        PathBuf::from(SANDBOX_DIR),
        workspace,
        system_prompt,
        subagent_system_prompt,
        tools,
        bridge,
        default_model,
        allowed,
        PathBuf::from(PINS_PATH),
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

async fn client(
    socket: &Path,
    session: Option<String>,
    mode: SandboxMode,
    model: Option<String>,
    daybreak: Option<Daybreak>,
    subagent_model: SubagentModel,
    default_goal: Option<String>,
    goal_limit: Option<f64>,
) -> Result<(), String> {
    let (conn, hello, incoming) = Connection::connect(socket).await?;
    let model = model.unwrap_or_else(|| hello.default_model.clone());
    if !hello.models.iter().any(|m| m.key() == model) {
        return Err(format!("Unknown model '{model}'"));
    }
    if let Some(key) = subagent_model.key()
        && !hello.models.iter().any(|m| m.key() == key)
    {
        return Err(format!("Unknown subagent model '{key}'"));
    }
    rai_tui::run(
        conn,
        hello,
        incoming,
        session,
        mode,
        model,
        daybreak,
        subagent_model,
        default_goal,
        goal_limit,
    )
    .await
}
