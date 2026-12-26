use std::{fs, path::PathBuf};

use anyhow::{Context, Result};
use serde::Serialize;
use tempfile::{TempDir, tempdir};

use crate::{
    daybreak::Daybreak,
    flags::Mode,
    project_config::{GoalLimit, ModelKey, SubagentLimit, SubagentModel},
};

#[derive(Serialize)]
#[serde(tag = "role", rename_all = "snake_case")]
pub enum AgentConfig<'a> {
    Server {
        workspace: &'a str,
        system_prompt: String,
        subagent_system_prompt: String,
        pi_bridge: String,
        bash: bool,
        web_search: Option<String>,
        subagents: bool,
        manager: bool,
        models: Option<&'a [ModelKey]>,
    },
    Client {
        socket: &'static str,
        session: Option<&'a str>,
        mode: Mode,
        model: Option<&'a ModelKey>,
        daybreak: Option<Daybreak>,
        subagent_model: Option<&'a SubagentModel>,
        default_goal: Option<&'a str>,
        goal_limit: Option<GoalLimit>,
        subagent_limit: Option<SubagentLimit>,
        prompt: Option<&'a str>,
    },
}

impl AgentConfig<'_> {
    pub fn write(&self) -> Result<(TempDir, PathBuf)> {
        let dir = tempdir().context("Failed to create config dir")?;
        let path = dir.path().join("config.json");
        fs::write(&path, serde_json::to_string(self)?)
            .with_context(|| format!("Failed to write {}", path.display()))?;
        Ok((dir, path))
    }
}
