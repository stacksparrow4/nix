use std::{
    env, fs,
    path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::notes::NotesName;

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Profile {
    Standard,
    Search,
    Bare,
}

impl Profile {
    pub fn sandboxed(self) -> bool {
        self == Profile::Standard
    }

    pub fn web_search(self) -> bool {
        self != Profile::Bare
    }

    pub fn subagents(self) -> bool {
        self == Profile::Standard
    }
}

pub struct Workspace {
    pub name: String,
    pub dir: PathBuf,
    pub cwd: Option<PathBuf>,
    pub profile: Profile,
    pub notes: Option<NotesName>,
}

impl Workspace {
    pub fn resolve(
        share_cwd: bool,
        profile: Profile,
        notes: Option<NotesName>,
    ) -> Result<Workspace, String> {
        let root = state_root()?.join("workspaces");

        let (name, cwd) = match profile {
            Profile::Search => ("search".to_string(), None),
            Profile::Bare => ("bare".to_string(), None),
            Profile::Standard if share_cwd => {
                let cwd = env::current_dir()
                    .and_then(|p| p.canonicalize())
                    .map_err(|e| format!("Failed to resolve the current directory: {e}"))?;
                (cwd_workspace_name(&cwd), Some(cwd))
            }
            Profile::Standard => ("general".to_string(), None),
        };
        let name = match &notes {
            Some(notes) => format!("{name}@{notes}"),
            None => name,
        };

        let workspace = Workspace {
            dir: root.join(&name),
            name,
            cwd,
            profile,
            notes,
        };

        workspace.ensure_dirs()?;

        if let Some(cwd) = &workspace.cwd {
            fs::write(workspace.dir.join("cwd"), cwd.as_os_str().as_encoded_bytes())
                .map_err(|e| format!("Failed to write workspace info: {e}"))?;
        }

        Ok(workspace)
    }

    fn ensure_dirs(&self) -> Result<(), String> {
        let dirs = [self.db_dir(), self.run_dir(), self.sandboxes_dir()];
        for dir in dirs.into_iter().chain(self.notes_dir()?) {
            fs::create_dir_all(&dir)
                .map_err(|e| format!("Failed to create {}: {e}", dir.display()))?;
        }
        Ok(())
    }

    pub fn notes_dir(&self) -> Result<Option<PathBuf>, String> {
        Ok(match &self.notes {
            Some(notes) => Some(state_root()?.join("notes").join(notes.as_str())),
            None => None,
        })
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

    pub fn launch_lock(&self) -> PathBuf {
        self.dir.join("launch.lock")
    }

    pub fn server_lock(&self) -> PathBuf {
        self.dir.join("server.lock")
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
}

pub fn pins_file() -> Result<PathBuf, String> {
    let root = state_root()?;
    fs::create_dir_all(&root).map_err(|e| format!("Failed to create {}: {e}", root.display()))?;
    let path = root.join("openrouter-pins.json");
    if !path.exists() {
        fs::write(&path, "{}\n").map_err(|e| format!("Failed to create {}: {e}", path.display()))?;
    }
    Ok(path)
}

pub fn usage_file() -> Result<PathBuf, String> {
    let root = state_root()?;
    fs::create_dir_all(&root).map_err(|e| format!("Failed to create {}: {e}", root.display()))?;
    let path = root.join("usage.json");
    if !path.exists() {
        fs::write(&path, "{}\n").map_err(|e| format!("Failed to create {}: {e}", path.display()))?;
    }
    Ok(path)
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

fn state_root() -> Result<PathBuf, String> {
    let base = match env::var_os("XDG_STATE_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => env::home_dir()
            .ok_or("Could not find home directory")?
            .join(".local/state"),
    };
    Ok(base.join("rai"))
}

fn cwd_workspace_name(cwd: &Path) -> String {
    let hash = Sha256::digest(cwd.as_os_str().as_encoded_bytes());
    let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();

    let base: String = cwd
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' || c == '_' || c == '.' {
                c
            } else {
                '_'
            }
        })
        .take(32)
        .collect();

    if base.is_empty() {
        format!("cwd-{hex}")
    } else {
        format!("cwd-{base}-{hex}")
    }
}
