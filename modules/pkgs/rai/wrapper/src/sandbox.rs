use std::{
    fs,
    path::PathBuf,
    process::{Child, Command, Stdio},
};

use anyhow::{Context, Result};
use serde::Serialize;

use crate::{
    env_var,
    flags::{Mode, Shared},
    notes::NotesFs,
    volume::{Access, Kind, Volume},
    workspace::Workspace,
};

const GUEST_DIR: &str = "/tmp/rai-tools";
const SOCKET_NAME: &str = "rai-tools.sock";
const NOTES_DIR: &str = "/notes";

pub struct Running {
    pub child: Child,
    _notes: Option<NotesFs>,
}

#[derive(Serialize)]
struct Meta {
    mode: Mode,
}

pub fn socket(workspace: &Workspace, id: &str) -> PathBuf {
    workspace.sandbox_dir(id).join(SOCKET_NAME)
}

pub fn spawn(workspace: &Workspace, id: &str, shared: Option<Shared>) -> Result<Running> {
    let tools = env_var("SPRRW_RAI_TOOLS")?;

    let dir = workspace.sandbox_dir(id);
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).with_context(|| format!("Failed to create {}", dir.display()))?;

    let meta = workspace.sandbox_meta(id);
    let mode = shared.map_or(Mode::Session, Mode::from);
    fs::write(&meta, serde_json::to_string(&Meta { mode })?)
        .with_context(|| format!("Failed to write {}", meta.display()))?;

    let notes = workspace
        .notes_dir()
        .as_deref()
        .map(NotesFs::mount)
        .transpose()?;

    let mut volumes = vec![Volume::new(&dir, GUEST_DIR, Access::Rw, Kind::Dir)];
    if let Some(notes) = &notes {
        volumes.push(Volume::new(notes.path(), NOTES_DIR, Access::Rw, Kind::Dir));
    }
    volumes.extend(workspace.volumes.iter().map(|v| match shared {
        Some(Shared::Ro) => v.read_only(),
        _ => v.clone(),
    }));

    let mut cmd = Command::new("box");
    cmd.args(["--docker", "--nested-bwrap"])
        .args(volumes.iter().flat_map(Volume::args))
        .args(shared.map_or(&[][..], Shared::box_args))
        .arg("--")
        .arg(tools)
        .arg(format!("{GUEST_DIR}/{SOCKET_NAME}"))
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(workspace.open_tools_log()?);
    if let Some(cwd) = &workspace.cwd {
        cmd.current_dir(cwd);
    }

    let child = cmd
        .spawn()
        .with_context(|| format!("Failed to start sandbox {id}"))?;

    Ok(Running {
        child,
        _notes: notes,
    })
}

pub fn cleanup(workspace: &Workspace, id: &str) {
    let _ = fs::remove_file(workspace.sandbox_meta(id));
    let _ = fs::remove_dir_all(workspace.sandbox_dir(id));
}
