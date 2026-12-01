use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    time::Duration,
};

use rai_ai::Registry;
use rai_client::Connection;
use rai_runtime::Runtime;
use rai_tree::SandboxMode;
use serde::Deserialize;

const CONFIG_PATH: &str = "/rai/config.json";
const USER_CONFIG_PATH: &str = "/rai/user-config.json";
const DB_PATH: &str = "/rai/db/rai.db";
const SANDBOX_DIR: &str = "/rai/sandboxes";
const SERVER_SOCKET: &str = "/rai/run/server.sock";
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "snake_case", deny_unknown_fields)]
enum Config {
    Server {
        workspace: String,
        system_prompt: String,
    },
    Client {
        socket: PathBuf,
        session: Option<String>,
        mode: SandboxMode,
        model: Option<String>,
    },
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
        } => serve(workspace, system_prompt).await,
        Config::Client {
            socket,
            session,
            mode,
            model,
        } => client(&socket, session, mode, model).await,
    }
}

async fn serve(workspace: String, system_prompt: String) -> Result<(), String> {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let raw = std::fs::read_to_string(USER_CONFIG_PATH)
        .map_err(|e| format!("Failed to read {USER_CONFIG_PATH}: {e}"))?;
    let models = Registry::parse(&raw).map_err(|e| format!("Invalid rai config.json: {e}"))?;
    let rt = Runtime::start(
        PathBuf::from(DB_PATH),
        PathBuf::from(SANDBOX_DIR),
        workspace,
        system_prompt,
        models,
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
) -> Result<(), String> {
    let (conn, hello, incoming) = Connection::connect(socket).await?;
    let model = model.unwrap_or_else(|| hello.default_model.clone());
    if !hello.models.iter().any(|m| m.key() == model) {
        return Err(format!("Unknown model '{model}'"));
    }
    rai_tui::run(conn, hello, incoming, session, mode, model).await
}
