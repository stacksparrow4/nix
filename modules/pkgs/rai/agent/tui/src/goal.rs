use std::{fs, io, path::Path};

use rai_protocol::GoalConfig;
use tokio::process::Command;

fn parse(text: &str) -> Result<GoalConfig, String> {
    let config: GoalConfig =
        serde_saphyr::from_str_with_options(text, serde_saphyr::options! { strict_booleans: true })
            .map_err(|e| e.to_string())?;
    config.validate()?;
    Ok(config)
}

pub async fn edit(nvim: &Path, config: &GoalConfig) -> io::Result<Option<GoalConfig>> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("goal.yaml");
    let mut text = serde_saphyr::to_string(config).map_err(io::Error::other)?;
    fs::write(&path, &text)?;
    let mut error = None;
    loop {
        let mut cmd = Command::new(nvim);
        cmd.current_dir(dir.path()).args(["-n", "-i", "NONE"]);
        if let Some(message) = &error {
            cmd.env("RAI_GOAL_ERROR", message)
                .args(["-c", "echohl ErrorMsg | echo $RAI_GOAL_ERROR | echohl None"]);
        }
        let status = cmd.arg(&path).status().await?;
        if !status.success() {
            return Err(io::Error::other(format!("Neovim exited with {status}")));
        }
        let edited = fs::read_to_string(&path)?;
        if edited == text {
            return Ok(None);
        }
        match parse(&edited) {
            Ok(config) => return Ok(Some(config)),
            Err(e) => {
                error = Some(format!("Invalid goal.yaml: {e}"));
                text = edited;
            }
        }
    }
}
