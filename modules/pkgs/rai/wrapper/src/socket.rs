use std::{
    fs::File,
    io::{self, Read},
    os::{fd::AsRawFd, unix::net::UnixStream},
    path::{Path, PathBuf},
    thread,
    time::Duration,
};

const GREETING_TIMEOUT: Duration = Duration::from_secs(5);

pub fn hold_connection(socket: &Path) -> Option<UnixStream> {
    let mut stream = connect(socket).ok()?;
    stream.set_read_timeout(Some(GREETING_TIMEOUT)).ok()?;
    let mut byte = [0u8; 1];
    if !matches!(stream.read(&mut byte), Ok(1)) {
        return None;
    }
    stream.set_read_timeout(None).ok()?;
    Some(stream)
}

fn connect(socket: &Path) -> io::Result<UnixStream> {
    let name = socket
        .file_name()
        .ok_or_else(|| io::Error::other("socket path has no file name"))?;
    let dir = File::open(socket.parent().unwrap_or(Path::new(".")))?;
    let mut path = PathBuf::from(format!("/proc/self/fd/{}", dir.as_raw_fd()));
    path.push(name);
    UnixStream::connect(path)
}

pub fn drain(stream: UnixStream) -> UnixStream {
    if let Ok(mut reader) = stream.try_clone() {
        thread::spawn(move || {
            let mut buf = [0u8; 65536];
            while matches!(reader.read(&mut buf), Ok(n) if n > 0) {}
        });
    }
    stream
}
