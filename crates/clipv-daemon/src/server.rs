use crate::state::State;
use crate::sync::SyncManager;
use clipv_proto::ipc::{Reply, Request, runtime_dir, socket_path};
use std::fs;
use std::io::{self, BufRead, BufReader, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::io::AsRawFd;
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::atomic::{AtomicBool, AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

const MAX_IPC_LINE_BYTES: usize = 8 * 1024 * 1024;

static STOP: AtomicBool = AtomicBool::new(false);
static WAKE_WRITE_FD: AtomicI32 = AtomicI32::new(-1);

pub(crate) type Subscribers = Arc<Mutex<Vec<UnixStream>>>;

extern "C" fn handle_sig(_: libc::c_int) {
    STOP.store(true, Ordering::SeqCst);
    let fd = WAKE_WRITE_FD.load(Ordering::Relaxed);
    if fd >= 0 {
        let b = 1u8;
        unsafe {
            libc::write(fd, (&b as *const u8).cast(), 1);
        }
    }
}

fn install_signals(wake_write_fd: i32) {
    WAKE_WRITE_FD.store(wake_write_fd, Ordering::SeqCst);
    unsafe {
        libc::signal(libc::SIGTERM, handle_sig as *const () as libc::sighandler_t);
        libc::signal(libc::SIGINT, handle_sig as *const () as libc::sighandler_t);
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
}

fn make_wake_pipe() -> io::Result<(i32, i32)> {
    let mut fds = [-1i32; 2];
    if unsafe { libc::pipe(fds.as_mut_ptr()) } != 0 {
        return Err(io::Error::last_os_error());
    }
    for &fd in &fds {
        unsafe {
            let flags = libc::fcntl(fd, libc::F_GETFL);
            if flags >= 0 {
                libc::fcntl(fd, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
            let fd_flags = libc::fcntl(fd, libc::F_GETFD);
            if fd_flags >= 0 {
                libc::fcntl(fd, libc::F_SETFD, fd_flags | libc::FD_CLOEXEC);
            }
        }
    }
    Ok((fds[0], fds[1]))
}

pub fn serve() -> io::Result<()> {
    let (wake_read_fd, wake_write_fd) = make_wake_pipe()?;
    install_signals(wake_write_fd);

    let rdir = runtime_dir();
    fs::create_dir_all(&rdir)?;
    let _ = fs::set_permissions(&rdir, fs::Permissions::from_mode(0o700));

    let sock = socket_path();
    // Another clipvd already answering here? Then leave it alone: taking its
    // socket would cut it off from the desktop without stopping it.
    if UnixStream::connect(&sock).is_ok() {
        return Err(io::Error::new(
            io::ErrorKind::AddrInUse,
            "already running (use `clipvd doctor` to check it)",
        ));
    }
    let _ = fs::remove_file(&sock);

    let listener = UnixListener::bind(&sock)?;
    let _ = fs::set_permissions(&sock, fs::Permissions::from_mode(0o600));
    listener.set_nonblocking(true)?;

    let state = Arc::new(Mutex::new(State::load()));
    let subs: Subscribers = Arc::new(Mutex::new(Vec::new()));
    let sync_mgr = SyncManager::start(Arc::clone(&state), Arc::clone(&subs));

    let mut poll_fds = [
        libc::pollfd {
            fd: listener.as_raw_fd(),
            events: libc::POLLIN,
            revents: 0,
        },
        libc::pollfd {
            fd: wake_read_fd,
            events: libc::POLLIN,
            revents: 0,
        },
    ];

    while !STOP.load(Ordering::Relaxed) {
        poll_fds[0].revents = 0;
        poll_fds[1].revents = 0;
        let rc = unsafe { libc::poll(poll_fds.as_mut_ptr(), 2, 3_600_000) };
        if rc < 0 {
            let err = io::Error::last_os_error();
            if err.kind() == io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        if rc == 0 {
            let pruned_rev = {
                let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                guard.prune_expired().then(|| guard.revision())
            };
            if let Some(ver) = pruned_rev {
                broadcast_change(&subs, ver);
            }
            continue;
        }
        if STOP.load(Ordering::Relaxed) || (poll_fds[1].revents & libc::POLLIN) != 0 {
            break;
        }
        if (poll_fds[0].revents & libc::POLLIN) != 0 {
            loop {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let st = Arc::clone(&state);
                        let sb = Arc::clone(&subs);
                        let sm = Arc::clone(&sync_mgr);
                        if let Err(e) = std::thread::Builder::new().spawn(move || handle_conn(stream, st, sb, sm)) {
                            eprintln!("clipvd: connection dropped: {e}");
                        }
                    }
                    Err(e) if e.kind() == io::ErrorKind::WouldBlock => break,
                    Err(_) => break,
                }
            }
        }
    }

    sync_mgr.stop();
    WAKE_WRITE_FD.store(-1, Ordering::SeqCst);
    unsafe {
        libc::close(wake_read_fd);
        libc::close(wake_write_fd);
    }
    let _ = fs::remove_file(&sock);
    Ok(())
}

pub(crate) fn broadcast_change(subs: &Subscribers, version: u64) {
    let Ok(mut payload) = serde_json::to_string(&Reply::Changed { version }) else {
        return;
    };
    payload.push('\n');
    let bytes = payload.as_bytes();
    let mut guard = subs.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain_mut(|stream| stream.write_all(bytes).is_ok() && stream.flush().is_ok());
}

fn handle_conn(
    stream: UnixStream,
    state: Arc<Mutex<State>>,
    subs: Subscribers,
    sync_mgr: Arc<SyncManager>,
) {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));
    let Ok(writer_stream) = stream.try_clone() else { return };
    let mut reader = BufReader::new(stream);
    let mut writer = writer_stream;

    let mut line = String::new();
    while !STOP.load(Ordering::Relaxed) {
        line.clear();
        match reader.by_ref().take((MAX_IPC_LINE_BYTES + 1) as u64).read_line(&mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
        if line.len() > MAX_IPC_LINE_BYTES {
            let reply = Reply::Error { message: "request too large".into() };
            if let Ok(mut out) = serde_json::to_string(&reply) {
                out.push('\n');
                let _ = writer.write_all(out.as_bytes());
                let _ = writer.flush();
            }
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        match serde_json::from_str::<Request>(trimmed) {
            Ok(Request::Subscribe) => {
                let version = {
                    let guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    guard.revision()
                };
                if let Ok(mut out) = serde_json::to_string(&Reply::Changed { version }) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() || writer.flush().is_err() {
                        break;
                    }
                }
                let _ = writer.set_write_timeout(Some(Duration::from_millis(500)));
                subs.lock().unwrap_or_else(|e| e.into_inner()).push(writer);
                // Block silently with long read timeout until client disconnects.
                let inner = reader.get_ref();
                let _ = inner.set_read_timeout(None);
                let mut eof_buf = String::new();
                while !STOP.load(Ordering::Relaxed) {
                    eof_buf.clear();
                    match reader.by_ref().take(4096).read_line(&mut eof_buf) {
                        Ok(0) | Err(_) => break,
                        Ok(_) => {}
                    }
                }
                break;
            }
            Ok(Request::GetSyncStatus) => {
                let reply = Reply::SyncStatus(sync_mgr.status(&state));
                if let Ok(mut out) = serde_json::to_string(&reply) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
            Ok(Request::GetPairingCode) => {
                let reply = sync_mgr.get_pairing_code(&state);
                if let Ok(mut out) = serde_json::to_string(&reply) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
            Ok(Request::ApplyPairingCode { code }) => {
                let reply = sync_mgr.apply_pairing_code(&state, &subs, &code);
                if let Ok(mut out) = serde_json::to_string(&reply) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
            Ok(Request::SyncNow) => {
                let reply = sync_mgr.sync_now(&state, &subs);
                if let Ok(mut out) = serde_json::to_string(&reply) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
            Ok(Request::ResetSyncKey) => {
                let reply = sync_mgr.reset_sync_key(&state);
                if let Ok(mut out) = serde_json::to_string(&reply) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
            Ok(req) => {
                let should_wake_sync = matches!(
                    req,
                    Request::UpdateSettings { .. }
                        | Request::TogglePin { .. }
                        | Request::SetTag { .. }
                        | Request::UpdateText { .. }
                        | Request::Delete { .. }
                        | Request::WipeAll
                );
                let (reply, changed_rev) = {
                    let mut guard = state.lock().unwrap_or_else(|e| e.into_inner());
                    let prev = guard.revision();
                    let reply = guard.handle(req);
                    let next = guard.revision();
                    (reply, (next != prev).then_some(next))
                };
                if should_wake_sync {
                    sync_mgr.notify();
                }
                if let Some(ver) = changed_rev {
                    broadcast_change(&subs, ver);
                }
                if let Ok(mut out) = serde_json::to_string(&reply) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
            Err(e) => {
                let reply = Reply::Error { message: format!("bad request: {e}") };
                if let Ok(mut out) = serde_json::to_string(&reply) {
                    out.push('\n');
                    if writer.write_all(out.as_bytes()).is_err() {
                        break;
                    }
                    let _ = writer.flush();
                }
            }
        }
    }
}
