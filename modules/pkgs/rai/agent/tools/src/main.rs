use std::{
    fs,
    io::{BufRead, BufReader, Read, Write},
    net::Shutdown,
    os::{
        fd::{AsRawFd, RawFd},
        unix::{
            fs::PermissionsExt,
            net::{UnixListener, UnixStream},
            process::CommandExt,
        },
    },
    path::Path,
    process::{Child, Command, Stdio},
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, Ordering},
    },
    thread,
    time::Duration,
};

use base64::prelude::*;
use rai_tools::{ABORTED, Message, Request, TIMEOUT_PREFIX};
use wait_timeout::ChildExt;

fn send_msg(writer: &Mutex<UnixStream>, msg: Message) -> bool {
    let mut line = serde_json::to_string(&msg).expect("Failed to serialize message");
    line.push('\n');
    writer.lock().unwrap().write_all(line.as_bytes()).is_ok()
}

fn send_error(writer: &Mutex<UnixStream>, message: String) -> bool {
    send_msg(writer, Message::Error { message })
}

fn readable(fd: RawFd, timeout_ms: libc::c_int) -> bool {
    let mut fds = [libc::pollfd {
        fd,
        events: libc::POLLIN,
        revents: 0,
    }];
    unsafe { libc::poll(fds.as_mut_ptr(), 1, timeout_ms) > 0 }
}

fn stream_pipe<R: Read + AsRawFd>(
    mut reader: R,
    wrap: fn(String) -> Message,
    writer: &Mutex<UnixStream>,
    stop: &AtomicBool,
) {
    let mut buf = [0u8; 65536];
    loop {
        let stopping = stop.load(Ordering::SeqCst);
        if !readable(reader.as_raw_fd(), if stopping { 0 } else { 50 }) {
            if stopping {
                break;
            }
            continue;
        }

        match reader.read(&mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                if !send_msg(writer, wrap(BASE64_STANDARD.encode(&buf[..n]))) {
                    break;
                }
            }
        }
    }
}

fn kill_group(pgid: &Mutex<Option<i32>>, signal: i32) {
    if let Some(pgid) = *pgid.lock().unwrap() {
        unsafe {
            libc::killpg(pgid, signal);
        }
    }
}

fn spawn_command(command: &str) -> std::io::Result<Child> {
    let mut cmd = Command::new("bash");
    cmd.arg("-c")
        .arg(command)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());

    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 {
                return Err(std::io::Error::last_os_error());
            }
            Ok(())
        });
    }

    cmd.spawn()
}

fn handle_connection(stream: UnixStream) {
    let mut reader = BufReader::new(stream.try_clone().expect("Failed to clone connection"));
    let writer = Arc::new(Mutex::new(stream));

    let mut line = String::new();
    if reader.read_line(&mut line).unwrap_or(0) == 0 {
        return;
    }

    let req: Request = match serde_json::from_str(&line) {
        Ok(req) => req,
        Err(e) => {
            send_error(&writer, format!("invalid request: {e}"));
            return;
        }
    };

    let timeout = match req.timeout.map(Duration::try_from_secs_f64).transpose() {
        Ok(timeout) => timeout,
        Err(e) => {
            send_error(&writer, format!("invalid timeout: {e}"));
            return;
        }
    };

    let mut child = match spawn_command(&req.command) {
        Ok(c) => c,
        Err(e) => {
            send_error(&writer, e.to_string());
            return;
        }
    };

    let stdout = child.stdout.take().expect("Failed to capture stdout");
    let stderr = child.stderr.take().expect("Failed to capture stderr");

    let pgid = Arc::new(Mutex::new(Some(child.id() as i32)));
    let aborted = Arc::new(AtomicBool::new(false));

    {
        let pgid = pgid.clone();
        let aborted = aborted.clone();
        thread::spawn(move || {
            let mut buf = [0u8; 1024];
            loop {
                match reader.read(&mut buf) {
                    Ok(0) | Err(_) => break,
                    Ok(_) => {}
                }
            }
            aborted.store(true, Ordering::SeqCst);
            kill_group(&pgid, libc::SIGKILL);
        });
    }

    let stop = Arc::new(AtomicBool::new(false));

    let out_writer = writer.clone();
    let err_writer = writer.clone();
    let out_stop = stop.clone();
    let err_stop = stop.clone();
    let out_thread = thread::spawn(move || {
        stream_pipe(stdout, |data| Message::Stdout { data }, &out_writer, &out_stop)
    });
    let err_thread = thread::spawn(move || {
        stream_pipe(stderr, |data| Message::Stderr { data }, &err_writer, &err_stop)
    });

    let mut timed_out = false;

    let status = match timeout {
        Some(t) => child.wait_timeout(t),
        None => child.wait().map(Some),
    };

    let exit_code = match status.expect("Failed to wait on process") {
        Some(status) => status.code().unwrap_or(-1),
        None => {
            timed_out = true;
            kill_group(&pgid, libc::SIGKILL);
            let _ = child.wait();
            -1
        }
    };

    *pgid.lock().unwrap() = None;

    stop.store(true, Ordering::SeqCst);
    let _ = out_thread.join();
    let _ = err_thread.join();

    if aborted.load(Ordering::SeqCst) {
        send_error(&writer, ABORTED.to_string());
    } else if timed_out {
        send_error(
            &writer,
            format!(
                "{TIMEOUT_PREFIX} after {}s",
                timeout.unwrap().as_secs_f64()
            ),
        );
    } else {
        send_msg(&writer, Message::Exit { code: exit_code });
    }

    let _ = writer.lock().unwrap().shutdown(Shutdown::Both);
}

fn serve(path: &Path) -> Result<(), String> {
    let _ = fs::remove_file(path);

    let listener = UnixListener::bind(path)
        .map_err(|e| format!("Failed to bind socket {}: {e}", path.display()))?;
    let _ = fs::set_permissions(path, fs::Permissions::from_mode(0o600));

    for conn in listener.incoming() {
        let Ok(stream) = conn else { continue };
        thread::spawn(move || handle_connection(stream));
    }
    Ok(())
}

fn main() {
    let Some(socket_path) = std::env::args().nth(1) else {
        eprintln!("usage: rai-tools <socket>");
        std::process::exit(2);
    };

    if let Err(e) = serve(Path::new(&socket_path)) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
