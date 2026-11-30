use std::{
    env,
    fs::{self, File},
    os::{
        fd::{AsRawFd, FromRawFd},
        unix::{net::UnixStream, process::CommandExt},
    },
    path::PathBuf,
    process::{Command, Stdio},
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};
use serde_json::json;
use tempfile::tempdir;

use crate::{
    auth::Auth,
    client::hold_connection,
    volumes::{VolAccess, VolType, volume},
    workspace::Workspace,
};

pub const SUBCOMMAND: &str = "__serve";
const PLAN_ENV: &str = "RAI_SUPERVISOR_PLAN";
const LOCK_FD: i32 = 3;
const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);

static STOP: AtomicBool = AtomicBool::new(false);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SupervisorPlan {
    workspace: String,
    dir: PathBuf,
}

pub fn spawn(workspace: &Workspace, server_lock: File) -> Result<UnixStream, String> {
    let auth = Auth::load()?;

    let socket = workspace.socket();
    let _ = fs::remove_file(&socket);

    let plan = serde_json::to_string(&SupervisorPlan {
        workspace: workspace.name.clone(),
        dir: workspace.dir.clone(),
    })
    .expect("Failed to serialize supervisor plan");

    let log_path = workspace.log_file();
    let log = File::create(&log_path)
        .map_err(|e| format!("Failed to create {}: {e}", log_path.display()))?;
    let log_err = log
        .try_clone()
        .map_err(|e| format!("Failed to clone log handle: {e}"))?;

    let exe = env::current_exe().map_err(|e| format!("Failed to find own executable: {e}"))?;
    let fd = server_lock.as_raw_fd();

    let mut cmd = Command::new(exe);
    cmd.arg(SUBCOMMAND)
        .env(PLAN_ENV, plan)
        .stdin(Stdio::null())
        .stdout(log)
        .stderr(log_err);
    auth.apply(&mut cmd);

    unsafe {
        cmd.pre_exec(move || {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            let res = if fd == LOCK_FD {
                libc::fcntl(fd, libc::F_SETFD, 0)
            } else {
                libc::dup2(fd, LOCK_FD)
            };
            if res == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Failed to start rai server: {e}"))?;
    drop(server_lock);

    let deadline = Instant::now() + STARTUP_TIMEOUT;
    loop {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("Failed to poll rai server: {e}"))?
        {
            return Err(format!(
                "rai server exited during startup ({status}), see {}",
                log_path.display()
            ));
        }

        if let Some(hold) = hold_connection(&socket) {
            return Ok(hold);
        }

        if Instant::now() > deadline {
            return Err(format!(
                "Timed out waiting for the rai server, see {}",
                log_path.display()
            ));
        }

        sleep(Duration::from_millis(50));
    }
}

extern "C" fn on_signal(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

pub fn run() -> Result<(), String> {
    let lock = unsafe { File::from_raw_fd(LOCK_FD) };
    unsafe { libc::fcntl(lock.as_raw_fd(), libc::F_SETFD, libc::FD_CLOEXEC) };

    let plan: SupervisorPlan = serde_json::from_str(
        &env::var(PLAN_ENV).map_err(|_| format!("{PLAN_ENV} is not set"))?,
    )
    .map_err(|e| format!("Invalid supervisor plan: {e}"))?;

    for sig in [libc::SIGTERM, libc::SIGINT, libc::SIGHUP] {
        unsafe { libc::signal(sig, on_signal as *const () as libc::sighandler_t) };
    }

    let workspace = Workspace {
        name: plan.workspace,
        dir: plan.dir,
    };

    let agent = env::var("SPRRW_RAI_AGENT").map_err(|_| "SPRRW_RAI_AGENT is not set")?;

    let config_dir = tempdir().map_err(|e| format!("Failed to create config dir: {e}"))?;
    let config_path = config_dir.path().join("config.json");
    let config = json!({
        "role": "server",
        "workspace": workspace.name,
    });
    fs::write(&config_path, config.to_string())
        .map_err(|e| format!("Failed to write server config: {e}"))?;

    let mut cmd = Command::new("box");
    cmd.args(volume(
        config_path.display(),
        "/rai/config.json",
        VolAccess::Ro,
        VolType::File,
    ))
    .args(volume(
        workspace.db_dir().display(),
        "/rai/db",
        VolAccess::Rw,
        VolType::Dir,
    ))
    .args(volume(
        workspace.run_dir().display(),
        "/rai/run",
        VolAccess::Rw,
        VolType::Dir,
    ))
    .arg("--")
    .arg(agent)
    .env_remove(PLAN_ENV)
    .stdin(Stdio::null());

    let mut server = cmd
        .spawn()
        .map_err(|e| format!("Failed to start server sandbox: {e}"))?;

    loop {
        match server.try_wait() {
            Ok(Some(status)) => {
                eprintln!("rai server exited ({status})");
                break;
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("Failed to poll server sandbox: {e}");
                break;
            }
        }

        if STOP.load(Ordering::SeqCst) {
            unsafe { libc::kill(server.id() as i32, libc::SIGTERM) };
            let _ = server.wait();
            break;
        }

        sleep(Duration::from_millis(100));
    }

    let _ = fs::remove_file(workspace.socket());
    drop(lock);
    Ok(())
}
