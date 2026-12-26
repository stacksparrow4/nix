use std::{
    env,
    path::{Path, PathBuf},
};

use anyhow::{Context, Result, bail};
use serde::Serialize;

use crate::{
    Args,
    daybreak::Daybreak,
    notes::NotesName,
    project_config::{self, GoalLimit, ModelKey, Project, RaiConfig, SubagentLimit, SubagentModel},
    volume::Volume,
    workspace::Profile,
};

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Mode {
    Ro,
    Rw,
    RwGit,
    Session,
    None,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Shared {
    Ro,
    Rw,
    RwGit,
}

impl Shared {
    pub const ALL: [Shared; 3] = [Shared::Ro, Shared::Rw, Shared::RwGit];

    pub fn id(self) -> &'static str {
        match self {
            Shared::Ro => "ro",
            Shared::Rw => "rw",
            Shared::RwGit => "rw_git",
        }
    }

    pub fn box_args(self) -> &'static [&'static str] {
        match self {
            Shared::Ro => &["--ro-cwd"],
            Shared::Rw => &["--cwd", "--ro-git"],
            Shared::RwGit => &["--cwd"],
        }
    }
}

impl From<Shared> for Mode {
    fn from(shared: Shared) -> Mode {
        match shared {
            Shared::Ro => Mode::Ro,
            Shared::Rw => Mode::Rw,
            Shared::RwGit => Mode::RwGit,
        }
    }
}

pub struct Flags {
    pub profile: Profile,
    pub mode: Mode,
    pub cwd: Option<PathBuf>,
    pub model: Option<ModelKey>,
    pub daybreak: Option<Daybreak>,
    pub subagent_model: Option<SubagentModel>,
    pub default_goal: Option<String>,
    pub goal_limit: Option<GoalLimit>,
    pub subagent_limit: Option<SubagentLimit>,
    pub notes: Option<NotesName>,
    pub volumes: Vec<Volume>,
    pub project: Project,
    pub prompt: Option<String>,
}

impl Flags {
    pub fn from_args(args: &Args) -> Result<Flags> {
        let profile = if args.search {
            Profile::Search
        } else if args.bare {
            Profile::Bare
        } else if args.manager {
            Profile::Manager
        } else {
            Profile::Standard
        };

        let cwd = (args.cwd || args.ro_cwd || args.git)
            .then(current_dir)
            .transpose()?;
        let (project, agents_md) = match &cwd {
            Some(cwd) => (
                project_config::find(cwd)?,
                project_config::read_agents_md(cwd)?,
            ),
            None => (None, None),
        };
        let config = project.as_ref().map(|(_, c)| c);

        let mode = if !profile.sandboxed() {
            Mode::None
        } else if args.git || (args.cwd && config.is_some_and(|c| c.git)) {
            Mode::RwGit
        } else if args.cwd {
            Mode::Rw
        } else if args.ro_cwd {
            Mode::Ro
        } else {
            Mode::Session
        };

        if let Some(model) = &args.model {
            ensure_allowed("Model", model, &project)?;
        }

        let subagent_model = match &args.subagent_model {
            Some(model) => Some(model.clone()),
            None if profile.subagents() => config.and_then(|c| c.subagent_model.clone()),
            None => None,
        };
        if let Some(SubagentModel::Model(key)) = &subagent_model {
            ensure_allowed("Subagent model", key, &project)?;
        }

        let notes = match (
            project
                .as_ref()
                .and_then(|(path, c)| Some((path, c.notes.as_ref()?))),
            &args.notes,
        ) {
            (Some((path, fixed)), Some(requested)) if fixed != requested => bail!(
                "Notes '{requested}' conflicts with \"notes\" '{fixed}' in {}",
                path.display()
            ),
            (Some((_, fixed)), _) => Some(fixed.clone()),
            (None, requested) => requested.clone(),
        };

        let volumes = resolve_volumes(args, &project)?;

        Ok(Flags {
            profile,
            mode,
            cwd,
            model: args.model.clone(),
            daybreak: args.daybreak.or_else(|| config.and_then(|c| c.daybreak)),
            subagent_model,
            default_goal: config
                .and_then(|c| c.default_goal.clone())
                .filter(|g| !g.trim().is_empty()),
            goal_limit: config.and_then(|c| c.goal_limit),
            subagent_limit: config.and_then(|c| c.subagent_limit),
            notes,
            volumes,
            project: Project {
                config: project.map(|(_, config)| config),
                agents_md,
            },
            prompt: Some(args.prompt.join(" ")).filter(|p| !p.trim().is_empty()),
        })
    }
}

fn current_dir() -> Result<PathBuf> {
    env::current_dir()
        .and_then(|p| p.canonicalize())
        .context("Failed to resolve the current directory")
}

fn resolve_volumes(args: &Args, project: &Option<(PathBuf, RaiConfig)>) -> Result<Vec<Volume>> {
    let mut volumes = Vec::new();

    if let Some((path, config)) = project
        && let Some(specs) = &config.volumes
    {
        let base = path.parent().unwrap_or(Path::new("/"));
        for spec in specs {
            volumes.push(
                spec.resolve(base)
                    .with_context(|| format!("Invalid \"volumes\" in {}", path.display()))?,
            );
        }
    }

    if !args.volumes.is_empty() {
        let base = current_dir()?;
        for spec in &args.volumes {
            volumes.push(spec.resolve(&base)?);
        }
    }

    Ok(volumes)
}

fn ensure_allowed(
    label: &str,
    model: &ModelKey,
    project: &Option<(PathBuf, RaiConfig)>,
) -> Result<()> {
    if let Some((path, config)) = project
        && let Some(allowed) = &config.models_list
        && !allowed.contains(model)
    {
        bail!(
            "{label} '{model}' is not in \"models-list\" of {}",
            path.display()
        );
    }
    Ok(())
}
