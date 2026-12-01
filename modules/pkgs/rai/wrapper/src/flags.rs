use crate::Args;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    Ro,
    Rw,
    RwGit,
    Session,
}

impl Mode {
    pub const SHARED: [Mode; 3] = [Mode::Ro, Mode::Rw, Mode::RwGit];

    pub fn as_str(self) -> &'static str {
        match self {
            Mode::Ro => "ro",
            Mode::Rw => "rw",
            Mode::RwGit => "rw_git",
            Mode::Session => "session",
        }
    }

    pub fn shared_id(self) -> &'static str {
        match self {
            Mode::Ro => "ro",
            Mode::Rw => "rw",
            Mode::RwGit => "rw-git",
            Mode::Session => unreachable!("session sandboxes have random ids"),
        }
    }

    pub fn box_args(self) -> &'static [&'static str] {
        match self {
            Mode::Ro => &["--ro-cwd"],
            Mode::Rw => &["--cwd", "--ro-git"],
            Mode::RwGit => &["--cwd"],
            Mode::Session => &[],
        }
    }
}

#[derive(Clone, Debug)]
pub struct Flags {
    pub mode: Mode,
    pub model: Option<String>,
}

impl Flags {
    pub fn from_args(args: &Args) -> Flags {
        let mode = if args.git {
            Mode::RwGit
        } else if args.cwd {
            Mode::Rw
        } else if args.ro_cwd {
            Mode::Ro
        } else {
            Mode::Session
        };

        Flags {
            mode,
            model: args.model.clone(),
        }
    }

    pub fn share_cwd(&self) -> bool {
        self.mode != Mode::Session
    }
}
