use crate::Args;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CwdMode {
    Rw,
    Ro,
}

#[derive(Clone, Debug)]
pub struct Flags {
    pub cwd: Option<CwdMode>,
    pub git: bool,
}

impl Flags {
    pub fn from_args(args: &Args) -> Flags {
        let cwd = if args.cwd {
            Some(CwdMode::Rw)
        } else if args.ro_cwd {
            Some(CwdMode::Ro)
        } else {
            None
        };

        Flags { cwd, git: args.git }
    }

    pub fn tool_sandbox_args(&self) -> Vec<String> {
        match self.cwd {
            Some(CwdMode::Rw) if self.git => vec!["--cwd".to_string()],
            Some(CwdMode::Rw) => vec!["--cwd".to_string(), "--ro-git".to_string()],
            Some(CwdMode::Ro) => vec!["--ro-cwd".to_string()],
            None => vec![],
        }
    }
}
