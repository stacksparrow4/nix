use clap::{CommandFactory, Parser};
use clap_complete::Shell;

use crate::{flags::Flags, workspace::Workspace};

mod auth;
mod client;
mod flags;
mod lock;
mod prompt;
mod supervisor;
mod tools;
mod volumes;
mod workspace;

/// rai sandbox wrapper
#[derive(Parser, Debug)]
#[command(version, about, long_about = None)]
pub struct Args {
    /// Generate shell completions for the given shell
    #[arg(long, value_name = "SHELL")]
    completions: Option<Shell>,

    /// Share CWD
    #[arg(short, long, conflicts_with = "ro_cwd")]
    cwd: bool,

    /// Share CWD read-only
    #[arg(long)]
    ro_cwd: bool,

    /// Make .git writable when sharing CWD
    #[arg(short, long, requires = "cwd")]
    git: bool,

    /// Share a volume with the tool sandbox. Format: <host>:<box>:<ro|rw>:<dir|file>. Can be repeated.
    #[arg(short, long)]
    volume: Vec<String>,
}

fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run() -> Result<(), String> {
    if std::env::args().nth(1).as_deref() == Some(supervisor::SUBCOMMAND) {
        return supervisor::run();
    }

    let args = Args::parse();

    if let Some(shell) = args.completions {
        let mut cmd = Args::command();
        let name = cmd.get_name().to_string();
        clap_complete::generate(shell, &mut cmd, name, &mut std::io::stdout());
        return Ok(());
    }

    let flags = Flags::from_args(&args)?;
    let workspace = Workspace::resolve(flags.cwd.is_some())?;
    client::launch(&workspace, &flags)
}
