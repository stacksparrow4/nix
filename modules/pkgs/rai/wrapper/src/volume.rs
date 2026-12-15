use std::{
    fmt,
    path::{Component, Path, PathBuf},
    str::FromStr,
};

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

use crate::workspace;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Access {
    Ro,
    Rw,
}

impl Access {
    fn as_str(self) -> &'static str {
        match self {
            Access::Ro => "ro",
            Access::Rw => "rw",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Dir,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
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

    pub fn read_only(&self) -> Volume {
        Volume {
            access: Access::Ro,
            ..self.clone()
        }
    }

    pub fn args(&self) -> [String; 2] {
        let kind = match self.kind {
            Kind::File => "file",
            Kind::Dir => "dir",
        };
        [
            "-v".to_string(),
            format!(
                "{}:{}:{}:{kind}",
                self.host.display(),
                self.guest,
                self.access.as_str()
            ),
        ]
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct VolumeSpec {
    host: String,
    guest: String,
    access: Access,
}

impl VolumeSpec {
    pub fn resolve(&self, base: &Path) -> Result<Volume> {
        let host = expand_home(&self.host)?;
        let host = base.join(host);
        let host = host
            .canonicalize()
            .with_context(|| format!("Volume host path {} does not exist", host.display()))?;
        if host.to_string_lossy().contains(':') {
            bail!("Volume host path {} must not contain ':'", host.display());
        }
        let kind = if host.is_dir() { Kind::Dir } else { Kind::File };
        Ok(Volume::new(host, self.guest.clone(), self.access, kind))
    }
}

fn expand_home(path: &str) -> Result<PathBuf> {
    Ok(match path {
        "~" => workspace::home()?,
        _ => match path.strip_prefix("~/") {
            Some(rest) => workspace::home()?.join(rest),
            None => PathBuf::from(path),
        },
    })
}

fn valid_guest(guest: &str) -> bool {
    let path = match guest.strip_prefix("~/") {
        Some(rest) => Path::new(rest),
        None if guest.starts_with('/') => Path::new(guest),
        None => return false,
    };
    path.components()
        .all(|c| matches!(c, Component::RootDir | Component::Normal(_)))
        && path.components().any(|c| matches!(c, Component::Normal(_)))
}

impl TryFrom<String> for VolumeSpec {
    type Error = String;

    fn try_from(spec: String) -> Result<Self, Self::Error> {
        let invalid = |reason: &str| format!("Invalid volume '{spec}': {reason}");
        let [host, guest, access] = spec.split(':').collect::<Vec<_>>()[..] else {
            return Err(invalid("must be HOST:GUEST:ro|rw"));
        };
        if host.is_empty() {
            return Err(invalid("HOST must not be empty"));
        }
        if !valid_guest(guest) {
            return Err(invalid(
                "GUEST must be an absolute path or start with ~/, without . or .. components",
            ));
        }
        let access = match access {
            "ro" => Access::Ro,
            "rw" => Access::Rw,
            _ => return Err(invalid("access must be ro or rw")),
        };
        Ok(VolumeSpec {
            host: host.to_string(),
            guest: guest.to_string(),
            access,
        })
    }
}

impl FromStr for VolumeSpec {
    type Err = String;

    fn from_str(spec: &str) -> Result<Self, Self::Err> {
        spec.to_string().try_into()
    }
}

impl fmt::Display for VolumeSpec {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}:{}", self.host, self.guest, self.access.as_str())
    }
}

impl From<VolumeSpec> for String {
    fn from(spec: VolumeSpec) -> Self {
        spec.to_string()
    }
}
