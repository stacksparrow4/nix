use std::{
    env, fs,
    io::Read,
    net::Shutdown,
    os::unix::net::UnixStream,
    path::Path,
    process::Command,
    thread,
    time::Duration,
};

use serde_json::json;
use tempfile::tempdir;

use crate::{
    flags::Flags,
    lock,
    prompt::system_prompt,
    supervisor,
    tools::ToolSandbox,
    volumes::{CREDENTIAL_VARS, VolAccess, VolType, volume},
    workspace::Workspace,
};

const GREETING_TIMEOUT: Duration = Duration::from_secs(5);
const START_ATTEMPTS: usize = 3;

pub fn launch(workspace: &Workspace, flags: &Flags) -> Result<(), String> {
    let log = workspace.tools_log_file();
    let mut tools = ToolSandbox::spawn(flags, &log)?;

    let launch_lock = lock::open(&workspace.launch_lock())?;
    lock::lock(&launch_lock)?;
    let hold = connect_or_start(workspace)?;
    drop(launch_lock);

    tools
        .wait_ready()
        .map_err(|e| format!("{e}, see {}", log.display()))?;

    let result = run_client(workspace, flags, &tools);
    let _ = hold.shutdown(Shutdown::Both);
    result
}

fn connect_or_start(workspace: &Workspace) -> Result<UnixStream, String> {
    for _ in 0..START_ATTEMPTS {
        let server_lock = lock::open(&workspace.server_lock())?;

        if lock::try_lock(&server_lock)? {
            let hold = supervisor::spawn(workspace, server_lock)?;
            return Ok(drain(hold));
        }

        if let Some(hold) = hold_connection(&workspace.socket()) {
            return Ok(drain(hold));
        }

        lock::lock(&server_lock)?;
    }

    Err(format!(
        "Failed to start the rai server for workspace '{}'",
        workspace.name
    ))
}

pub fn hold_connection(socket: &Path) -> Option<UnixStream> {
    let mut stream = UnixStream::connect(socket).ok()?;
    stream.set_read_timeout(Some(GREETING_TIMEOUT)).ok()?;
    let mut byte = [0u8; 1];
    match stream.read(&mut byte) {
        Ok(1) => {}
        _ => return None,
    }
    stream.set_read_timeout(None).ok()?;
    Some(stream)
}

fn drain(stream: UnixStream) -> UnixStream {
    if let Ok(mut reader) = stream.try_clone() {
        thread::spawn(move || {
            let mut buf = [0u8; 65536];
            while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
        });
    }
    stream
}

fn run_client(workspace: &Workspace, flags: &Flags, tools: &ToolSandbox) -> Result<(), String> {
    let agent = env::var("SPRRW_RAI_AGENT").map_err(|_| "SPRRW_RAI_AGENT is not set")?;

    let config_dir = tempdir().map_err(|e| format!("Failed to create config dir: {e}"))?;
    let config_path = config_dir.path().join("config.json");
    let config = json!({
        "role": "client",
        "socket": "/rai/run/server.sock",
        "system_prompt": system_prompt(flags),
        "label": flags.label(),
    });
    fs::write(&config_path, config.to_string())
        .map_err(|e| format!("Failed to write client config: {e}"))?;

    let mut cmd = Command::new("box");
    cmd.args(["--no-network", "--downgrade-term"])
        .args(volume(
            config_path.display(),
            "/rai/config.json",
            VolAccess::Ro,
            VolType::File,
        ))
        .args(volume(
            workspace.run_dir().display(),
            "/rai/run",
            VolAccess::Ro,
            VolType::Dir,
        ))
        .args(volume(
            tools.dir().display(),
            "/rai/tools",
            VolAccess::Ro,
            VolType::Dir,
        ))
        .arg("--")
        .arg(agent);
    for var in CREDENTIAL_VARS {
        cmd.env_remove(var);
    }

    cmd.status()
        .map_err(|e| format!("Failed to launch the rai client: {e}"))?;

    Ok(())
}
