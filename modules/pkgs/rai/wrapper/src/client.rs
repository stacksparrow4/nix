use std::{
    env,
    fs::{self, File},
    io::{self, Read},
    net::Shutdown,
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    process::Command,
    thread,
    time::Duration,
};

use serde_json::json;
use tempfile::tempdir;

use crate::{
    flags::Flags,
    lock,
    project_config::{self, Project},
    session, supervisor,
    volumes::{VolAccess, VolType, volume},
    workspace::Workspace,
};

const GREETING_TIMEOUT: Duration = Duration::from_secs(5);
const START_ATTEMPTS: usize = 3;

pub fn launch(workspace: &Workspace, flags: &Flags) -> Result<(), String> {
    let mut session = if workspace.cwd.is_none() && workspace.profile.sandboxed() {
        let id = session::new_id()?;
        let child = session::spawn(workspace, &id)?;
        Some((id, child))
    } else {
        None
    };

    let launch_lock = lock::open(&workspace.launch_lock())?;
    lock::lock(&launch_lock)?;
    let hold = connect_or_start(workspace, &flags.project)?;
    drop(launch_lock);

    if let Some((id, child)) = &mut session {
        session::wait_ready(workspace, id, child)?;
    }

    let result = run_client(workspace, flags, session.map(|(id, _)| id));
    let _ = hold.shutdown(Shutdown::Both);
    result
}

fn connect_or_start(workspace: &Workspace, project: &Project) -> Result<UnixStream, String> {
    for _ in 0..START_ATTEMPTS {
        let server_lock = lock::open(&workspace.server_lock())?;

        if lock::try_lock(&server_lock)? {
            let hold = supervisor::spawn(workspace, server_lock, project)?;
            return Ok(drain(hold));
        }

        if let Some(hold) = hold_connection(&workspace.socket()) {
            check_snapshot(workspace, project)?;
            return Ok(drain(hold));
        }

        lock::lock(&server_lock)?;
    }

    Err(format!(
        "Failed to start the rai server for workspace '{}'",
        workspace.name
    ))
}

fn check_snapshot(workspace: &Workspace, project: &Project) -> Result<(), String> {
    let running = fs::read_to_string(workspace.project_config_snapshot()).unwrap_or_default();
    if running != project_config::snapshot(project) {
        return Err(format!(
            "{} or {} changed; exit all rai clients for this workspace to apply it",
            project_config::CONFIG_FILE,
            project_config::AGENTS_FILE
        ));
    }
    Ok(())
}

pub fn hold_connection(socket: &Path) -> Option<UnixStream> {
    let mut stream = connect(socket).ok()?;
    stream.set_read_timeout(Some(GREETING_TIMEOUT)).ok()?;
    let mut byte = [0u8; 1];
    match stream.read(&mut byte) {
        Ok(1) => {}
        _ => return None,
    }
    stream.set_read_timeout(None).ok()?;
    Some(stream)
}

fn connect(socket: &Path) -> io::Result<UnixStream> {
    let name = socket
        .file_name()
        .ok_or_else(|| io::Error::other("socket path has no file name"))?;
    let dir = File::open(socket.parent().unwrap_or(Path::new(".")))?;
    let mut path = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    path.push(name);
    UnixStream::connect(path)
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

fn run_client(workspace: &Workspace, flags: &Flags, session: Option<String>) -> Result<(), String> {
    let agent = env::var("SPRRW_RAI_AGENT").map_err(|_| "SPRRW_RAI_AGENT is not set")?;

    let config_dir = tempdir().map_err(|e| format!("Failed to create config dir: {e}"))?;
    let config_path = config_dir.path().join("config.json");
    let config = json!({
        "role": "client",
        "socket": "/rai/run/server.sock",
        "session": session,
        "mode": flags.mode.as_str(),
        "model": flags.model,
        "daybreak": flags.daybreak,
        "subagent_model": flags.subagent_model,
        "default_goal": flags.default_goal,
        "goal_limit": flags.goal_limit,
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
        .arg("--")
        .arg(agent);

    cmd.status()
        .map_err(|e| format!("Failed to launch the rai client: {e}"))?;

    Ok(())
}
