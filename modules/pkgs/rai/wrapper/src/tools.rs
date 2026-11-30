use std::{
    env,
    fs::OpenOptions,
    os::unix::process::CommandExt,
    path::Path,
    process::{Child, Command, Stdio},
    thread::sleep,
    time::Duration,
};

use tempfile::{TempDir, tempdir};

use crate::{
    flags::Flags,
    volumes::{CREDENTIAL_VARS, VolAccess, VolType, volume},
};

const BRIDGE_DIR: &str = "/tmp/rai-tools";
const SOCKET_NAME: &str = "rai-tools.sock";

pub struct ToolSandbox {
    dir: TempDir,
    proc: Child,
}

impl ToolSandbox {
    pub fn spawn(flags: &Flags, log: &Path) -> Result<ToolSandbox, String> {
        let dir = tempdir().map_err(|e| format!("Failed to create tool bridge dir: {e}"))?;
        let tools = env::var("SPRRW_RAI_TOOLS")
            .map_err(|_| "SPRRW_RAI_TOOLS is not set".to_string())?;
        let log = OpenOptions::new()
            .create(true)
            .append(true)
            .open(log)
            .map_err(|e| format!("Failed to open {}: {e}", log.display()))?;

        let mut cmd = Command::new("box");
        cmd.arg("--docker")
            .args(volume(
                dir.path().display(),
                BRIDGE_DIR,
                VolAccess::Rw,
                VolType::Dir,
            ))
            .args(flags.tool_sandbox_args());
        for var in CREDENTIAL_VARS {
            cmd.env_remove(var);
        }

        unsafe {
            cmd.pre_exec(|| {
                if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) == -1 {
                    return Err(std::io::Error::last_os_error());
                }
                Ok(())
            });
        }

        let proc = cmd
            .arg("--")
            .arg(tools)
            .arg(format!("{BRIDGE_DIR}/{SOCKET_NAME}"))
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(log)
            .spawn()
            .map_err(|e| format!("Failed to start tool sandbox: {e}"))?;

        Ok(ToolSandbox { dir, proc })
    }

    pub fn wait_ready(&mut self) -> Result<(), String> {
        let socket = self.dir.path().join(SOCKET_NAME);

        while !socket.exists() {
            if let Some(status) = self
                .proc
                .try_wait()
                .map_err(|e| format!("Failed to poll the tool sandbox process: {e}"))?
            {
                return Err(format!(
                    "Tool sandbox exited before it was ready ({status})"
                ));
            }

            sleep(Duration::from_millis(25));
        }

        Ok(())
    }

    pub fn dir(&self) -> &Path {
        self.dir.path()
    }
}

impl Drop for ToolSandbox {
    fn drop(&mut self) {
        unsafe { libc::kill(self.proc.id() as i32, libc::SIGTERM) };
        let _ = self.proc.wait();
    }
}
