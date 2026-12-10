use std::{
    fs::File,
    io::Read,
    process::{Child, Stdio},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::{process, sandbox, signals, workspace::Workspace};

pub const SUBCOMMAND: &str = "__sandbox";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Plan<W> {
    workspace: W,
    id: String,
}

pub struct Session {
    pub id: String,
    child: Child,
}

impl Session {
    pub fn start(workspace: &Workspace) -> Result<Session> {
        let id = new_id()?;
        let child = process::spawn_detached(
            SUBCOMMAND,
            &Plan {
                workspace,
                id: id.clone(),
            },
            Stdio::null(),
            workspace.open_tools_log()?,
        )
        .context("Failed to start session sandbox")?;
        Ok(Session { id, child })
    }

    pub fn wait_ready(&mut self, workspace: &Workspace) -> Result<()> {
        let socket = sandbox::socket(workspace, &self.id);
        process::wait_until(
            &mut self.child,
            "session sandbox",
            &workspace.tools_log_file(),
            || socket.exists().then_some(()),
        )
    }
}

fn new_id() -> Result<String> {
    let mut bytes = [0u8; 16];
    File::open("/dev/urandom")
        .and_then(|mut f| f.read_exact(&mut bytes))
        .context("Failed to generate session id")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

pub fn run(plan: &str) -> Result<()> {
    let Plan { workspace, id }: Plan<Workspace> =
        serde_json::from_str(plan).context("Invalid sandbox plan")?;

    signals::install();

    let result = sandbox::spawn(&workspace, &id, None).map(|mut sandbox| {
        process::supervise(&mut sandbox.child, &format!("session sandbox {id}"), || {});
    });
    sandbox::cleanup(&workspace, &id);
    result
}
