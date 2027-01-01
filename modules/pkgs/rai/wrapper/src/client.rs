use std::{
    fs::TryLockError,
    net::Shutdown,
    os::unix::net::UnixStream,
    process::{Command, ExitCode},
};

use anyhow::{Context, Result, bail};

use crate::{
    agent_config::AgentConfig,
    env_var,
    flags::{Flags, Mode},
    project_config::{self, Project},
    session::Session,
    socket::{drain, hold_connection},
    supervisor,
    volume::{Access, Kind, Volume},
    workspace::Workspace,
};

const START_ATTEMPTS: usize = 3;

pub fn launch(workspace: &Workspace, flags: &Flags) -> Result<ExitCode> {
    let mut session = match flags.mode {
        Mode::Session => Some(Session::start(workspace)?),
        _ => None,
    };

    let launch_lock = workspace.launch_lock()?;
    launch_lock
        .lock()
        .context("Failed to take the launch lock")?;
    let hold = connect_or_start(workspace, &flags.project)?;
    drop(launch_lock);

    if let Some(session) = &mut session {
        session.wait_ready(workspace)?;
    }

    let result = run_client(workspace, flags, session.as_ref().map(|s| s.id.as_str()));
    let _ = hold.shutdown(Shutdown::Both);
    result
}

fn connect_or_start(workspace: &Workspace, project: &Project) -> Result<UnixStream> {
    for _ in 0..START_ATTEMPTS {
        let server_lock = workspace.server_lock()?;

        match server_lock.try_lock() {
            Ok(()) => {
                drop(server_lock);
                return supervisor::spawn(workspace, project).map(drain);
            }
            Err(TryLockError::WouldBlock) => {}
            Err(TryLockError::Error(e)) => return Err(e).context("Failed to take the server lock"),
        }

        if let Some(hold) = hold_connection(&workspace.socket()) {
            check_snapshot(workspace, project)?;
            return Ok(drain(hold));
        }

        server_lock
            .lock()
            .context("Failed to take the server lock")?;
    }

    bail!(
        "Failed to start the rai server for workspace '{}'",
        workspace.name
    )
}

fn check_snapshot(workspace: &Workspace, project: &Project) -> Result<()> {
    let snapshot = project_config::load_snapshot(&workspace.project_config_snapshot())?;
    if snapshot.volumes != workspace.volumes {
        bail!("Volumes changed; exit all rai clients for this workspace to apply them");
    }
    if snapshot.project != *project {
        bail!(
            "{} or {} changed; exit all rai clients for this workspace to apply it",
            project_config::CONFIG_FILE,
            project_config::AGENTS_FILE
        );
    }
    Ok(())
}

fn run_client(workspace: &Workspace, flags: &Flags, session: Option<&str>) -> Result<ExitCode> {
    let agent = env_var("SPRRW_RAI_AGENT")?;

    let exports = workspace.root.join("exports");
    std::fs::create_dir_all(&exports)
        .with_context(|| format!("Failed to create {}", exports.display()))?;

    let (_config_dir, config_path) = AgentConfig::Client {
        socket: "/rai/run/server.sock",
        session,
        mode: flags.mode,
        model: flags.model.as_ref(),
        daybreak: flags.daybreak,
        subagent_model: flags.subagent_model.as_ref(),
        exports: exports.clone(),
        nvim: env_var("SPRRW_RAI_NVIM")?,
        subagent_limit: flags.subagent_limit,
        prompt: flags.prompt.as_deref(),
    }
    .write()?;

    let volumes = [
        Volume::new(exports, "/rai/exports", Access::Rw, Kind::Dir),
        Volume::new(config_path, "/rai/config.json", Access::Ro, Kind::File),
        Volume::new(workspace.run_dir(), "/rai/run", Access::Ro, Kind::Dir),
    ];

    let status = Command::new("box")
        .args(["--no-network", "--downgrade-term", "--clipboard"])
        .args(volumes.iter().flat_map(Volume::args))
        .arg("--")
        .arg(agent)
        .status()
        .context("Failed to launch the rai client")?;

    Ok(ExitCode::from(status.code().unwrap_or(1) as u8))
}
