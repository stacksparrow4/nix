mod markdown;
mod render;

use std::{
    io::{self, Write},
    path::Path,
};

use rai_protocol::{Node, NodeStatus};
use tempfile::NamedTempFile;
use time::OffsetDateTime;

pub fn save(nodes: &[Node]) -> io::Result<String> {
    let mut completed = nodes
        .iter()
        .filter(|n| n.status == NodeStatus::Complete)
        .peekable();
    if completed.peek().is_none() {
        return Err(io::Error::other("No completed messages to export"));
    }
    let dir = Path::new("/rai/exports");
    let mut file = NamedTempFile::new_in(dir)?;
    render::document(&mut file, completed)?;
    file.flush()?;
    let now = OffsetDateTime::now_utc();
    let stem = format!(
        "rai-{}-{:02}{:02}{:02}",
        now.date(),
        now.hour(),
        now.minute(),
        now.second()
    );
    let mut name = format!("{stem}.html");
    let mut suffix = 1;
    loop {
        match file.persist_noclobber(dir.join(&name)) {
            Ok(_) => return Ok(name),
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                file = e.file;
                name = format!("{stem}-{suffix}.html");
                suffix += 1;
            }
            Err(e) => return Err(e.error),
        }
    }
}
