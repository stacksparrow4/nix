use std::{
    fs::{self, File, TryLockError},
    os::unix::net::UnixStream,
    path::PathBuf,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::{
    agent_config::AgentConfig,
    env_var,
    flags::Shared,
    process,
    project_config::{self, Project},
    prompt::system_prompt,
    sandbox, signals,
    socket::hold_connection,
    volume::{Access, Kind, Volume},
    workspace::Workspace,
};

pub const SUBCOMMAND: &str = "__serve";
const RESTART_MIN: Duration = Duration::from_secs(1);
const RESTART_MAX: Duration = Duration::from_secs(30);
const HEALTHY_RUN: Duration = Duration::from_secs(60);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan<W> {
    workspace: W,
    user_config: Option<PathBuf>,
}

struct SharedSandbox {
    mode: Shared,
    child: Option<sandbox::Running>,
    started: Instant,
    delay: Duration,
    next: Instant,
}

impl SharedSandbox {
    fn new(mode: Shared) -> SharedSandbox {
        SharedSandbox {
            mode,
            child: None,
            started: Instant::now(),
            delay: RESTART_MIN,
            next: Instant::now(),
        }
    }

    fn id(&self) -> &'static str {
        self.mode.id()
    }

    fn tick(&mut self, workspace: &Workspace) {
        if let Some(sandbox) = &mut self.child {
            match sandbox.child.try_wait() {
                Ok(None) => return,
                Ok(Some(status)) => eprintln!("sandbox {} exited ({status})", self.id()),
                Err(e) => eprintln!("Failed to poll sandbox {}: {e}", self.id()),
            }
            self.child = None;
            self.delay = if self.started.elapsed() > HEALTHY_RUN {
                RESTART_MIN
            } else {
                (self.delay * 2).min(RESTART_MAX)
            };
            self.next = Instant::now() + self.delay;
            return;
        }

        if Instant::now() < self.next {
            return;
        }

        self.started = Instant::now();
        match sandbox::spawn(workspace, self.id(), Some(self.mode)) {
            Ok(sandbox) => self.child = Some(sandbox),
            Err(e) => {
                eprintln!("{e:#}");
                self.delay = (self.delay * 2).min(RESTART_MAX);
                self.next = Instant::now() + self.delay;
            }
        }
    }

    fn stop(&mut self, workspace: &Workspace) {
        if let Some(sandbox) = &mut self.child {
            process::terminate(&mut sandbox.child);
        }
        sandbox::cleanup(workspace, self.id());
    }
}

pub fn spawn(workspace: &Workspace, project: &Project) -> Result<UnixStream> {
    let user_config = workspace.user_config();

    project_config::save_snapshot(
        &workspace.project_config_snapshot(),
        project,
        &workspace.volumes,
    )?;

    let socket = workspace.socket();
    let _ = fs::remove_file(&socket);

    let log_path = workspace.log_file();
    let log = File::create(&log_path)
        .with_context(|| format!("Failed to create {}", log_path.display()))?;
    let log_err = log.try_clone().context("Failed to clone log handle")?;

    let mut child = process::spawn_detached(
        SUBCOMMAND,
        &Plan {
            workspace,
            user_config,
        },
        log,
        log_err,
    )
    .context("Failed to start rai server")?;

    process::wait_until(&mut child, "rai server", &log_path, || {
        hold_connection(&socket)
    })
}

pub fn run(plan: &str) -> Result<()> {
    let Plan {
        workspace,
        user_config,
    }: Plan<Workspace> = serde_json::from_str(plan).context("Invalid supervisor plan")?;

    let lock = workspace.server_lock()?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(TryLockError::WouldBlock) => bail!("rai server is already running"),
        Err(TryLockError::Error(e)) => return Err(e).context("Failed to take the server lock"),
    }

    signals::install();

    let project = project_config::load_snapshot(&workspace.project_config_snapshot())?.project;
    let bx = match workspace.profile.web_search() {
        true => Some(env_var("SPRRW_RAI_BX")?),
        false => None,
    };

    let (_config_dir, config_path) = AgentConfig::Server {
        workspace: &workspace.name,
        system_prompt: system_prompt(&workspace, project.agents_md.as_deref()),
        pi_bridge: env_var("SPRRW_RAI_PI_BRIDGE")?,
        bash: workspace.profile.sandboxed(),
        web_search: bx.clone(),
        subagents: workspace.profile.subagents(),
        manager: workspace.profile.manager(),
        default_goal: project.config.as_ref().and_then(|c| c.default_goal.as_ref()),
        models: project
            .config
            .as_ref()
            .and_then(|c| c.models_list.as_deref()),
    }
    .write()?;

    let mut volumes = vec![
        Volume::new(config_path, "/rai/config.json", Access::Ro, Kind::File),
        Volume::new(
            workspace.state_file("openrouter-pins.json")?,
            "/rai/pins.json",
            Access::Rw,
            Kind::File,
        ),
        Volume::new(
            workspace.state_file("usage.json")?,
            "/rai/usage.json",
            Access::Rw,
            Kind::File,
        ),
        Volume::new(
            workspace.state_file("device.json")?,
            "/rai/device.json",
            Access::Rw,
            Kind::File,
        ),
        Volume::new(
            workspace.secret_state_file("auth.json")?,
            "/rai/auth.json",
            Access::Rw,
            Kind::File,
        ),
        Volume::new(
            workspace.state_file("models-store.json")?,
            "/rai/models-store.json",
            Access::Rw,
            Kind::File,
        ),
        Volume::new(workspace.db_dir(), "/rai/db", Access::Rw, Kind::Dir),
        Volume::new(workspace.run_dir(), "/rai/run", Access::Rw, Kind::Dir),
        Volume::new(
            workspace.sandboxes_dir(),
            "/rai/sandboxes",
            Access::Ro,
            Kind::Dir,
        ),
    ];
    if let Some(user_config) = user_config {
        volumes.push(Volume::new(
            user_config,
            "/rai/user-config.json",
            Access::Ro,
            Kind::File,
        ));
    }
    if let Some(models) = workspace.models_file() {
        volumes.push(Volume::new(
            models,
            "/rai/models.json",
            Access::Ro,
            Kind::File,
        ));
    }
    if bx.is_some() {
        volumes.push(Volume::home(".config/brave-search", Access::Ro, Kind::Dir)?);
    }

    let mut shared = Vec::new();
    if workspace.cwd.is_some() {
        let max = project
            .config
            .as_ref()
            .and_then(|c| c.max_mode)
            .unwrap_or(Shared::RwGit);
        for mode in Shared::ALL {
            if mode <= max {
                shared.push(SharedSandbox::new(mode));
            } else {
                sandbox::cleanup(&workspace, mode.id());
            }
        }
    }
    for sandbox in &mut shared {
        sandbox.tick(&workspace);
    }

    let result = Command::new("box")
        .args(volumes.iter().flat_map(Volume::args))
        .arg("--")
        .arg(env_var("SPRRW_RAI_AGENT")?)
        .stdin(Stdio::null())
        .spawn()
        .context("Failed to start server sandbox")
        .map(|mut server| {
            process::supervise(&mut server, "rai server", || {
                for sandbox in &mut shared {
                    sandbox.tick(&workspace);
                }
            });
        });

    for sandbox in &mut shared {
        sandbox.stop(&workspace);
    }
    if result.is_ok() {
        let _ = fs::remove_file(workspace.socket());
    }
    result
}
