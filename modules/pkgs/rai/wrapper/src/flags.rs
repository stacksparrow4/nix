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
    pub volumes: Vec<String>,
}

impl Flags {
    pub fn from_args(args: &Args) -> Result<Flags, String> {
        for v in &args.volume {
            validate_volume(v)?;
        }

        let cwd = if args.cwd {
            Some(CwdMode::Rw)
        } else if args.ro_cwd {
            Some(CwdMode::Ro)
        } else {
            None
        };

        Ok(Flags {
            cwd,
            git: args.git,
            volumes: args.volume.clone(),
        })
    }

    pub fn label(&self) -> String {
        let mut parts: Vec<String> = vec![];
        match self.cwd {
            Some(CwdMode::Rw) => parts.push("--cwd".to_string()),
            Some(CwdMode::Ro) => parts.push("--ro-cwd".to_string()),
            None => {}
        }
        if self.git {
            parts.push("--git".to_string());
        }
        for v in &self.volumes {
            parts.push(format!("-v {v}"));
        }
        if parts.is_empty() {
            "(no flags)".to_string()
        } else {
            parts.join(" ")
        }
    }

    pub fn tool_sandbox_args(&self) -> Vec<String> {
        let mut args: Vec<String> = match self.cwd {
            Some(CwdMode::Rw) if self.git => vec!["--cwd".to_string()],
            Some(CwdMode::Rw) => vec!["--cwd".to_string(), "--ro-git".to_string()],
            Some(CwdMode::Ro) => vec!["--ro-cwd".to_string()],
            None => vec![],
        };

        for v in &self.volumes {
            args.extend(["-v".to_string(), v.clone()]);
        }

        args
    }
}

fn validate_volume(v: &str) -> Result<(), String> {
    let parts: Vec<&str> = v.split(':').collect();
    let valid = parts.len() == 4
        && !parts[0].is_empty()
        && !parts[1].is_empty()
        && matches!(parts[2], "ro" | "rw")
        && matches!(parts[3], "dir" | "file");
    if valid {
        Ok(())
    } else {
        Err(format!(
            "Invalid volume '{v}', expected <host>:<box>:<ro|rw>:<dir|file>"
        ))
    }
}
