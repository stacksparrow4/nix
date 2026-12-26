use std::{
    env,
    fs::{self, File, OpenOptions, Permissions},
    io::{ErrorKind, Write},
    os::unix::fs::{OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::{flags::Flags, notes::NotesName, volume::Volume};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Standard,
    Manager,
    Search,
    Bare,
}

impl Profile {
    pub fn sandboxed(self) -> bool {
        matches!(self, Profile::Standard | Profile::Manager)
    }

    pub fn web_search(self) -> bool {
        self != Profile::Bare
    }

    pub fn subagents(self) -> bool {
        matches!(self, Profile::Standard | Profile::Manager)
    }

    pub fn manager(self) -> bool {
        self == Profile::Manager
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Workspace {
    pub name: String,
    pub root: PathBuf,
    pub dir: PathBuf,
    pub cwd: Option<PathBuf>,
    pub profile: Profile,
    pub notes: Option<NotesName>,
    pub volumes: Vec<Volume>,
}

pub fn home() -> Result<PathBuf> {
    env::home_dir().context("Could not find home directory")
}

impl Workspace {
    pub fn resolve(flags: &Flags) -> Result<Workspace> {
        let root = home()?.join(".rai");

        let name = match (flags.profile, &flags.cwd) {
            (Profile::Search, _) => "search".to_string(),
            (Profile::Bare, _) => "bare".to_string(),
            (Profile::Standard, Some(cwd)) => cwd_workspace_name(cwd, "cwd"),
            (Profile::Standard, None) => "general".to_string(),
            (Profile::Manager, Some(cwd)) => cwd_workspace_name(cwd, "manager"),
            (Profile::Manager, None) => "manager".to_string(),
        };
        let name = match &flags.notes {
            Some(notes) => format!("{name}@{notes}"),
            None => name,
        };

        let workspace = Workspace {
            dir: root.join("workspaces").join(&name),
            root,
            name,
            cwd: flags.cwd.clone(),
            profile: flags.profile,
            notes: flags.notes.clone(),
            volumes: flags.volumes.clone(),
        };

        let dirs = [
            workspace.db_dir(),
            workspace.run_dir(),
            workspace.sandboxes_dir(),
        ];
        for dir in dirs.into_iter().chain(workspace.notes_dir()) {
            fs::create_dir_all(&dir)
                .with_context(|| format!("Failed to create {}", dir.display()))?;
        }

        if let Some(cwd) = &workspace.cwd {
            fs::write(
                workspace.dir.join("cwd"),
                cwd.as_os_str().as_encoded_bytes(),
            )
            .context("Failed to write workspace info")?;
        }

        Ok(workspace)
    }

    pub fn notes_dir(&self) -> Option<PathBuf> {
        let notes = self.notes.as_ref()?;
        Some(self.root.join("notes").join(notes.as_str()))
    }

    pub fn user_config(&self) -> Option<PathBuf> {
        let path = self.root.join("config.json");
        path.is_file().then_some(path)
    }

    pub fn state_file(&self, name: &str) -> Result<PathBuf> {
        let path = self.root.join(name);
        if !path.exists() {
            fs::write(&path, "{}\n")
                .with_context(|| format!("Failed to create {}", path.display()))?;
        }
        Ok(path)
    }

    pub fn secret_state_file(&self, name: &str) -> Result<PathBuf> {
        let path = self.root.join(name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(&path)
        {
            Ok(mut f) => f
                .write_all(b"{}\n")
                .with_context(|| format!("Failed to write {}", path.display()))?,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {}
            Err(e) => {
                return Err(e).with_context(|| format!("Failed to create {}", path.display()));
            }
        }
        fs::set_permissions(&path, Permissions::from_mode(0o600))
            .with_context(|| format!("Failed to restrict {}", path.display()))?;
        Ok(path)
    }

    pub fn models_file(&self) -> Option<PathBuf> {
        let path = self.root.join("models.json");
        fs::metadata(&path)
            .is_ok_and(|m| m.is_file() && m.len() > 0)
            .then_some(path)
    }

    pub fn db_dir(&self) -> PathBuf {
        self.dir.join("db")
    }

    pub fn run_dir(&self) -> PathBuf {
        self.dir.join("run")
    }

    pub fn sandboxes_dir(&self) -> PathBuf {
        self.dir.join("sandboxes")
    }

    pub fn sandbox_dir(&self, id: &str) -> PathBuf {
        self.sandboxes_dir().join(id)
    }

    pub fn sandbox_meta(&self, id: &str) -> PathBuf {
        self.sandboxes_dir().join(format!("{id}.json"))
    }

    pub fn socket(&self) -> PathBuf {
        self.run_dir().join("server.sock")
    }

    pub fn launch_lock(&self) -> Result<File> {
        lock_file(&self.dir.join("launch.lock"))
    }

    pub fn server_lock(&self) -> Result<File> {
        lock_file(&self.dir.join("server.lock"))
    }

    pub fn project_config_snapshot(&self) -> PathBuf {
        self.dir.join("project-config.json")
    }

    pub fn log_file(&self) -> PathBuf {
        self.dir.join("server.log")
    }

    pub fn tools_log_file(&self) -> PathBuf {
        self.dir.join("tools.log")
    }

    pub fn open_tools_log(&self) -> Result<File> {
        let path = self.tools_log_file();
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&path)
            .with_context(|| format!("Failed to open {}", path.display()))
    }
}

fn lock_file(path: &Path) -> Result<File> {
    OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path)
        .with_context(|| format!("Failed to open lock {}", path.display()))
}

const LOG_TAIL_LINES: usize = 10;

pub fn log_tail(path: &Path) -> String {
    let contents = fs::read_to_string(path).unwrap_or_default();
    let lines: Vec<&str> = contents.lines().filter(|l| !l.trim().is_empty()).collect();
    if lines.is_empty() {
        return format!("see {}", path.display());
    }
    let tail = &lines[lines.len().saturating_sub(LOG_TAIL_LINES)..];
    format!("last lines of {}:\n{}", path.display(), tail.join("\n"))
}

fn cwd_workspace_name(cwd: &Path, prefix: &str) -> String {
    let hash = format!("{:x}", Sha256::digest(cwd.as_os_str().as_encoded_bytes()));
    let hash = &hash[..16];

    let base: String = cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect();

    if base.is_empty() {
        format!("{prefix}-{hash}")
    } else {
        format!("{prefix}-{base}-{hash}")
    }
}
