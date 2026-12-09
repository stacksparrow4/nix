use std::{
    env,
    fs::{File, OpenOptions},
    io::Read,
    os::unix::process::CommandExt,
    path::PathBuf,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::{Duration, Instant},
};

use serde::{Deserialize, Serialize};

use crate::{
    flags::Mode,
    notes::NotesName,
    sandbox, signals,
    workspace::{self, Profile, Workspace},
};

pub const SUBCOMMAND: &str = "__sandbox";
const PLAN_ENV: &str = "RAI_SANDBOX_PLAN";
const STARTUP_TIMEOUT: Duration = Duration::from_secs(120);

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct SandboxPlan {
    workspace: String,
    dir: PathBuf,
    id: String,
    notes: Option<NotesName>,
}

pub fn new_id() -> Result<String, String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .map_err(|e| format!("Failed to generate session id: {e}"))?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn spawn(workspace: &Workspace, id: &str) -> Result<Child, String> {
    let plan = serde_json::to_string(&SandboxPlan {
        workspace: workspace.name.clone(),
        dir: workspace.dir.clone(),
        id: id.to_string(),
        notes: workspace.notes.clone(),
    })
    .expect("Failed to serialize sandbox plan");

    let log_path = workspace.tools_log_file();
    let log = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&log_path)
        .map_err(|e| format!("Failed to open {}: {e}", log_path.display()))?;

    let exe = env::current_exe().map_err(|e| format!("Failed to find own executable: {e}"))?;
    let mut cmd = Command::new(exe);
    cmd.arg(SUBCOMMAND)
        .env(PLAN_ENV, plan)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(log);

    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    cmd.spawn()
        .map_err(|e| format!("Failed to start session sandbox: {e}"))
}

pub fn wait_ready(workspace: &Workspace, id: &str, child: &mut Child) -> Result<(), String> {
    let socket = sandbox::socket(workspace, id);
    let log = workspace.tools_log_file();
    let deadline = Instant::now() + STARTUP_TIMEOUT;

    while !socket.exists() {
        if let Some(status) = child
            .try_wait()
            .map_err(|e| format!("Failed to poll the session sandbox: {e}"))?
        {
            return Err(format!(
                "Session sandbox exited before it was ready ({status}), {}",
                workspace::log_tail(&log)
            ));
        }

        if Instant::now() > deadline {
            return Err(format!(
                "Timed out waiting for the session sandbox, {}",
                workspace::log_tail(&log)
            ));
        }

        sleep(Duration::from_millis(25));
    }

    Ok(())
}

pub fn run() -> Result<(), String> {
    let plan: SandboxPlan = serde_json::from_str(
        &env::var(PLAN_ENV).map_err(|_| format!("{PLAN_ENV} is not set"))?,
    )
    .map_err(|e| format!("Invalid sandbox plan: {e}"))?;

    signals::install();

    let workspace = Workspace {
        name: plan.workspace,
        dir: plan.dir,
        cwd: None,
        profile: Profile::Standard,
        notes: plan.notes,
    };

    let mut sandbox = match sandbox::spawn(&workspace, &plan.id, Mode::Session) {
        Ok(sandbox) => sandbox,
        Err(e) => {
            sandbox::cleanup(&workspace, &plan.id);
            return Err(e);
        }
    };

    loop {
        match sandbox.child.try_wait() {
            Ok(Some(status)) => {
                eprintln!("session sandbox {} exited ({status})", plan.id);
                break;
            }
            Ok(None) => {}
            Err(e) => {
                eprintln!("Failed to poll session sandbox {}: {e}", plan.id);
                break;
            }
        }

        if signals::stopped() {
            sandbox::terminate(&mut sandbox.child);
            break;
        }

        sleep(Duration::from_millis(100));
    }

    sandbox::cleanup(&workspace, &plan.id);
    Ok(())
}
