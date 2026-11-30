use std::fmt::Display;

pub enum VolAccess {
    Ro,
    Rw,
}

pub enum VolType {
    File,
    Dir,
}

pub fn volume(
    host: impl Display,
    guest: impl Display,
    access: VolAccess,
    kind: VolType,
) -> [String; 2] {
    let access = match access {
        VolAccess::Ro => "ro",
        VolAccess::Rw => "rw",
    };
    let kind = match kind {
        VolType::File => "file",
        VolType::Dir => "dir",
    };
    ["-v".to_string(), format!("{host}:{guest}:{access}:{kind}")]
}

pub const CREDENTIAL_VARS: &[&str] = &["RAI_BASE_URL", "RAI_API_KEY", "RAI_MODEL"];
