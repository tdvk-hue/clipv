use crate::state::State;
use clipv_proto::ipc::{Reply, Request, runtime_dir, socket_path};
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

static STOP: AtomicBool = AtomicBool::new(false);

extern "C" fn handle_sig(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
}

fn install_signals() {
    unsafe {
        libc::signal(libc::SIGTERM, handle_sig as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, handle_sig as *const () as libc::sighandler_t);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

pub fn serve() -> io::Result<()> {
    install_signals();

    let rdir = runtime_dir();
    fs::create_dir_all(&rdir)?;
    let _ = fs::set_permissions(&rdir, fs::Permissions::from_mode(0o700));

    let sock = socket_path();
    let _ = fs::remove_file(&sock);

    let listener = UnixListener::bind(&sock)?;
    let _ = fs::set_permissions(&sock, fs::Permissions::from_mode(0o600));
    listener.set_nonblocking(true)?;

    let state = Arc::new(Mutex::new(State::load()));

    while !STOP.load(Ordering::Relaxed) {
        match listener.accept() {
            Ok((stream, _)) => {
                let st = Arc::clone(&state);
                std::thread::spawn(move || handle_conn(stream, st));
            }
            Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(25));
            }
            Err(_) => break,
        }
    }

    let _ = fs::remove_file(&sock);
    Ok(())
}

fn handle_conn(stream: UnixStream, state: Arc<Mutex<State>>) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(writer_stream) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    let mut writer = writer_stream;

    let mut line = String::new();
    while !STOP.load(Ordering::Relaxed) {
        line.clear();
        match reader.read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let reply = match serde_json::from_str::<Request>(trimmed) {
            Ok(req) => {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.handle(req)
            }
            Err(e) => Reply::Error { message: format!("bad request: {e}") },
        };
        if let Ok(mut out) = serde_json::to_string(&reply) {
            out.push('\n');
            if writer.write_all(out.as_bytes()).is_err() {
                break;
            }
            let _ = writer.flush();
        }
    }
}
