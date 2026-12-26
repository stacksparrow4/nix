use std::{env, process::ExitCode};

use anyhow::{Context, Result};
use clap::{CommandFactory, Parser, Subcommand};
use clap_complete::Shell;

use crate::{flags::Flags, workspace::Workspace};

mod agent_config;
mod client;
mod daybreak;
mod flags;
mod notes;
mod process;
mod project_config;
mod prompt;
mod sandbox;
mod session;
mod signals;
mod socket;
mod supervisor;
mod volume;
mod workspace;

/// rai sandbox wrapper
#[derive(Parser, Debug)]
#[command(version, about, long_about = None, disable_help_subcommand = true)]
pub struct Args {
    #[command(subcommand)]
    internal: Option<Internal>,

    /// Generate shell completions for the given shell
    #[arg(long, value_name = "SHELL")]
    completions: Option<Shell>,

    /// Share CWD, starting in the read-write sandbox
    #[arg(short, long, conflicts_with = "ro_cwd")]
    cwd: bool,

    /// Share CWD, starting in the read-only sandbox
    #[arg(short, long)]
    ro_cwd: bool,

    /// Share CWD, starting in the read-write sandbox with a writable .git
    #[arg(short, long, conflicts_with = "ro_cwd")]
    git: bool,

    /// Search mode - a separate workspace that only provides web search
    #[arg(short, long, conflicts_with_all = ["cwd", "ro_cwd", "git", "bare", "manager"])]
    search: bool,

    /// Bare mode - a separate workspace that provides no tools
    #[arg(short, long, conflicts_with_all = ["cwd", "ro_cwd", "git"])]
    bare: bool,

    /// Manager mode - the main thread delegates tool use to subagents
    #[arg(short, long, conflicts_with_all = ["search", "bare"])]
    manager: bool,

    /// Start with this model, as <provider>/<id>
    #[arg(long)]
    model: Option<project_config::ModelKey>,

    /// Model for subagents, as <provider>/<id>, or "inherit" to use the main model
    #[arg(long, value_name = "MODEL", conflicts_with_all = ["search", "bare"])]
    subagent_model: Option<project_config::SubagentModel>,

    /// Start with Daybreak on for OpenAI models (blue unless --daybreak=red)
    #[arg(
        long,
        value_enum,
        value_name = "PROGRAM",
        num_args = 0..=1,
        require_equals = true,
        default_missing_value = "blue"
    )]
    daybreak: Option<daybreak::Daybreak>,

    /// Mount the named notes store at /notes (~/.rai/notes/<NAME>)
    #[arg(short, long, value_name = "NAME", conflicts_with_all = ["search", "bare"])]
    notes: Option<notes::NotesName>,

    /// Mount a host path into the tool sandboxes, as HOST:GUEST:ro|rw (repeatable)
    #[arg(
        short = 'v',
        long = "volume",
        value_name = "HOST:GUEST:ro|rw",
        conflicts_with_all = ["search", "bare"]
    )]
    volumes: Vec<volume::VolumeSpec>,

    /// Initial prompt to submit on startup
    #[arg(trailing_var_arg = true, value_name = "PROMPT")]
    prompt: Vec<String>,
}

#[derive(Subcommand, Debug)]
enum Internal {
    #[command(name = supervisor::SUBCOMMAND, hide = true)]
    Serve { plan: String },
    #[command(name = session::SUBCOMMAND, hide = true)]
    Sandbox { plan: String },
}

fn main() -> ExitCode {
    match run() {
        Ok(code) => code,
        Err(e) => {
            eprintln!("{e:#}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<ExitCode> {
    let args = Args::parse();

    match &args.internal {
        Some(Internal::Serve { plan }) => return supervisor::run(plan).map(|()| ExitCode::SUCCESS),
        Some(Internal::Sandbox { plan }) => return session::run(plan).map(|()| ExitCode::SUCCESS),
        None => {}
    }

    if let Some(shell) = args.completions {
        let mut cmd = Args::command();
        let name = cmd.get_name().to_string();
        clap_complete::generate(shell, &mut cmd, name, &mut std::io::stdout());
        return Ok(ExitCode::SUCCESS);
    }

    let flags = Flags::from_args(&args)?;
    let workspace = Workspace::resolve(&flags)?;
    client::launch(&workspace, &flags)
}

pub fn env_var(name: &str) -> Result<String> {
    env::var(name).with_context(|| format!("{name} is not set"))
}
