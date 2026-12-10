use std::{env, path::PathBuf};

pub fn root() -> Result<PathBuf, String> {
    Ok(env::home_dir()
        .ok_or("Could not find home directory")?
        .join(".rai"))
}

pub fn path() -> Result<PathBuf, String> {
    let path = root()?.join("config.json");
    if !path.is_file() {
        return Err(format!("{} does not exist", path.display()));
    }
    Ok(path)
}
