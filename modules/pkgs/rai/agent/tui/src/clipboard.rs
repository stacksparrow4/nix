use std::{process::Stdio, time::Duration};

use base64::prelude::*;
use rai_protocol::ToolImage;
use tokio::{io::AsyncReadExt, process::Command, time::timeout};

async fn paste(args: &[&str], limit: u64) -> Result<Vec<u8>, &'static str> {
    let mut child = Command::new("wl-paste")
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .spawn()
        .map_err(|_| "Clipboard unavailable: cannot run wl-paste")?;
    let mut bytes = Vec::new();
    child
        .stdout
        .take()
        .unwrap()
        .take(limit + 1)
        .read_to_end(&mut bytes)
        .await
        .map_err(|_| "Clipboard read failed")?;
    if bytes.len() as u64 > limit {
        return Err("Clipboard data too large (16 MiB per image)");
    }
    if !child.wait().await.is_ok_and(|s| s.success()) {
        return Err("Clipboard read failed");
    }
    Ok(bytes)
}

pub async fn image() -> Result<ToolImage, &'static str> {
    timeout(Duration::from_secs(3), async {
        let types = paste(&["--list-types"], 65536).await?;
        let types = String::from_utf8_lossy(&types);
        let mime = ["image/png", "image/jpeg", "image/webp"]
            .into_iter()
            .find(|mime| types.lines().any(|line| line == *mime))
            .ok_or("Clipboard has no PNG, JPEG or WebP image")?;
        let bytes = paste(&["--type", mime, "--no-newline"], 16 * 1024 * 1024).await?;
        let valid = match mime {
            "image/png" => bytes.starts_with(b"\x89PNG\r\n\x1a\n"),
            "image/jpeg" => bytes.starts_with(b"\xff\xd8\xff"),
            _ => bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()),
        };
        if !valid {
            return Err("Clipboard did not return a valid image");
        }
        Ok(ToolImage {
            mime_type: mime.to_string(),
            data: BASE64_STANDARD.encode(bytes),
        })
    })
    .await
    .map_err(|_| "Clipboard read timed out")?
}
