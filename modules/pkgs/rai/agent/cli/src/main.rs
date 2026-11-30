use std::{
    os::unix::fs::PermissionsExt,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};

use rai_agent::Agent;
use rai_ai::{OpenAiCompat, ProviderConfig};
use rai_client::{Connection, RemoteProvider, Runner};
use rai_runtime::Runtime;
use rai_sandbox::UnixSocketSandbox;
use serde::Deserialize;

const CONFIG_PATH: &str = "/rai/config.json";
const DB_PATH: &str = "/rai/db/rai.db";
const SERVER_SOCKET: &str = "/rai/run/server.sock";
const TOOLS_SOCKET: &str = "/rai/tools/rai-tools.sock";
const IDLE_TIMEOUT: Duration = Duration::from_secs(60);
const MAX_TURNS: usize = 200;

#[derive(Deserialize)]
#[serde(tag = "role", rename_all = "snake_case", deny_unknown_fields)]
enum Config {
    Server {
        workspace: String,
    },
    Client {
        socket: PathBuf,
        system_prompt: String,
        label: String,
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
        Config::Server { workspace } => serve(workspace).await,
        Config::Client {
            socket,
            system_prompt,
            label,
        } => client(&socket, system_prompt, label).await,
    }
}

async fn serve(workspace: String) -> Result<(), String> {
    let _ = rustls::crypto::ring::default_provider().install_default();

    let provider = OpenAiCompat::new(ProviderConfig::from_env()?)?;
    let rt = Runtime::start(PathBuf::from(DB_PATH), workspace, Arc::new(provider))?;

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

async fn client(socket: &Path, system_prompt: String, label: String) -> Result<(), String> {
    let (conn, hello, incoming) = Connection::connect(socket).await?;

    let agent = Agent {
        provider: Arc::new(RemoteProvider {
            conn: conn.clone(),
            info: hello.model.clone(),
        }),
        sandbox: Arc::new(UnixSocketSandbox::new(TOOLS_SOCKET)),
        system_prompt,
        max_turns: MAX_TURNS,
    };
    let runner = Runner::new(conn.clone(), agent);

    rai_tui::run(conn, hello, incoming, runner, label).await
}
