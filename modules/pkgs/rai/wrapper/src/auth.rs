use std::{env, fs, path::PathBuf, process::Command};

use serde::Deserialize;

use crate::volumes::CREDENTIAL_VARS;

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Auth {
    base_url: String,
    api_key: Option<String>,
    model: String,
}

impl Auth {
    pub fn load() -> Result<Auth, String> {
        let path = auth_path()?;
        let raw = fs::read_to_string(&path)
            .map_err(|e| format!("Failed to read {}: {e}", path.display()))?;
        serde_json::from_str(&raw).map_err(|e| format!("Invalid {}: {e}", path.display()))
    }

    pub fn apply(&self, cmd: &mut Command) {
        for var in CREDENTIAL_VARS {
            cmd.env_remove(var);
        }
        cmd.env("RAI_BASE_URL", &self.base_url)
            .env("RAI_MODEL", &self.model);
        if let Some(key) = self.api_key.as_deref().filter(|k| !k.is_empty()) {
            cmd.env("RAI_API_KEY", key);
        }
    }
}

fn auth_path() -> Result<PathBuf, String> {
    let base = match env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
        Some(dir) => PathBuf::from(dir),
        None => env::home_dir()
            .ok_or("Could not find home directory")?
            .join(".config"),
    };
    Ok(base.join("rai").join("auth.json"))
}
