use std::{
    env,
    fs::{self, OpenOptions},
    path::PathBuf,
    process::{Child, Command, Stdio},
};

use serde_json::json;

use crate::{
    flags::Mode,
    notes::NotesFs,
    volumes::{VolAccess, VolType, volume},
    workspace::Workspace,
};

const GUEST_DIR: &str = "/tmp/rai-tools";
const SOCKET_NAME: &str = "rai-tools.sock";
const NOTES_DIR: &str = "/notes";

pub struct Running {
    pub child: Child,
    _notes: Option<NotesFs>,
}

pub fn socket(workspace: &Workspace, id: &str) -> PathBuf {
    workspace.sandbox_dir(id).join(SOCKET_NAME)
}

pub fn spawn(workspace: &Workspace, id: &str, mode: Mode) -> Result<Running, String> {
    let tools = env::var("SPRRW_RAI_TOOLS").map_err(|_| "SPRRW_RAI_TOOLS is not set")?;

    let dir = workspace.sandbox_dir(id);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;

    let meta = workspace.sandbox_meta(id);
    fs::write(&meta, json!({ "mode": mode.as_str() }).to_string())
        .map_err(|e| format!("Failed to write {}: {e}", meta.display()))?;

    let log_path = workspace.tools_log_file();
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("Failed to open {}: {e}", log_path.display()))?;

    let notes = workspace
        .notes_dir()?
        .as_deref()
        .map(NotesFs::mount)
        .transpose()?;

    let mut cmd = Command::new("box");
    cmd.arg("--docker")
        .args(volume(dir.display(), GUEST_DIR, VolAccess::Rw, VolType::Dir))
        .args(mode.box_args());
    if let Some(notes) = &notes {
        cmd.args(volume(
            notes.path().display(),
            NOTES_DIR,
            VolAccess::Rw,
            VolType::Dir,
        ));
    }
    cmd.arg("--")
        .arg(tools)
        .arg(format!("{GUEST_DIR}/{SOCKET_NAME}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);
    if let Some(cwd) = &workspace.cwd {
        cmd.current_dir(cwd);
    }

    let child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start sandbox {id}: {e}"))?;

    Ok(Running {
        child,
        _notes: notes,
    })
}

pub fn cleanup(workspace: &Workspace, id: &str) {
    let _ = fs::remove_file(workspace.sandbox_meta(id));
    let _ = fs::remove_dir_all(workspace.sandbox_dir(id));
}

pub fn terminate(child: &mut Child) {
    unsafe { libc::kill(child.id() as i32, libc::SIGTERM) };
    let _ = child.wait();
}
