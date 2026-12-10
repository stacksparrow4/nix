use std::path::PathBuf;

use anyhow::Result;

use crate::workspace;

#[derive(Clone, Copy)]
pub enum Access {
    Ro,
    Rw,
}

#[derive(Clone, Copy)]
pub enum Kind {
    File,
    Dir,
}

pub struct Volume {
    host: PathBuf,
    guest: String,
    access: Access,
    kind: Kind,
}

impl Volume {
    pub fn new(
        host: impl Into<PathBuf>,
        guest: impl Into<String>,
        access: Access,
        kind: Kind,
    ) -> Volume {
        Volume {
            host: host.into(),
            guest: guest.into(),
            access,
            kind,
        }
    }

    pub fn home(rel: &str, access: Access, kind: Kind) -> Result<Volume> {
        Ok(Volume::new(
            workspace::home()?.join(rel),
            format!("~/{rel}"),
            access,
            kind,
        ))
    }

    pub fn args(&self) -> [String; 2] {
        let access = match self.access {
            Access::Ro => "ro",
            Access::Rw => "rw",
        };
        let kind = match self.kind {
            Kind::File => "file",
            Kind::Dir => "dir",
        };
        [
            "-v".to_string(),
            format!("{}:{}:{access}:{kind}", self.host.display(), self.guest),
        ]
    }
}
