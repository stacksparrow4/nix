use crate::{Args, workspace::Profile};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Ro,
    Rw,
    RwGit,
    Session,
    None,
}

impl Mode {
    pub const SHARED: [Mode; 3] = [Mode::Ro, Mode::Rw, Mode::RwGit];

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Ro => "ro",
            Mode::Rw => "rw",
            Mode::RwGit => "rw_git",
            Mode::Session => "session",
            Mode::None => "none",
        }
    }

    pub fn shared_id(self) -> &'static str {
        match self {
            Mode::Ro => "ro",
            Mode::Rw => "rw",
            Mode::RwGit => "rw-git",
            Mode::Session => unreachable!("session sandboxes have random ids"),
            Mode::None => unreachable!("no sandbox has no id"),
        }
    }

    pub fn box_args(self) -> &'static [&'static str] {
        match self {
            Mode::Ro => &["--ro-cwd"],
            Mode::Rw => &["--cwd", "--ro-git"],
            Mode::RwGit => &["--cwd"],
            Mode::Session | Mode::None => &[],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Flags {
    pub profile: Profile,
    pub mode: Mode,
    pub model: Option<String>,
}

impl Flags {
    pub fn from_args(args: &Args) -> Flags {
        let profile = if args.search {
            Profile::Search
        } else if args.bare {
            Profile::Bare
        } else {
            Profile::Standard
        };

        let mode = if !profile.sandboxed() {
            Mode::None
        } else if args.git {
            Mode::RwGit
        } else if args.cwd {
            Mode::Rw
        } else if args.ro_cwd {
            Mode::Ro
        } else {
            Mode::Session
        };

        Flags {
            profile,
            mode,
            model: args.model.clone(),
        }
    }

    pub fn share_cwd(&self) -> bool {
        !matches!(self.mode, Mode::Session | Mode::None)
    }
}
