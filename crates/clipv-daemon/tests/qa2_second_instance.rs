//! Adversarial QA, round 2: starting `clipvd` a second time.
use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

struct Daemon(Child);
impl Drop for Daemon {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn spawn(root: &Path) -> Daemon {
    Daemon(
        Command::new(env!("CARGO_BIN_EXE_clipvd"))
            .env("CLIPV_DATA_DIR", root.join("data"))
            .env("CLIPV_CONFIG_DIR", root.join("config"))
            .env("CLIPV_RUNTIME_DIR", root.join("run"))
            .env("CLIPV_TEST_KEY", "11".repeat(32))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    )
}

fn ping(root: &Path) -> bool {
    let Ok(mut s) = UnixStream::connect(root.join("run/daemon.sock")) else { return false };
    let _ = s.set_read_timeout(Some(Duration::from_secs(2)));
    if s.write_all(b"{\"op\":\"ping\"}\n").is_err() {
        return false;
    }
    let mut line = String::new();
    BufReader::new(s).read_line(&mut line).is_ok() && line.contains("pong")
}

fn wait_until(mut f: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while start.elapsed() < Duration::from_secs(5) {
        if f() {
            return true;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    false
}

/// Running bare `clipvd` while the service is already up (an easy slip, since
/// `clipvd doctor` is the documented check) must not take the service offline.
#[test]
#[cfg_attr(not(debug_assertions), ignore = "needs the debug-only test key")]
fn qa2_second_clipvd_must_not_knock_the_running_service_offline() {
    let root = tempfile::tempdir().unwrap();
    let _first = spawn(root.path());
    assert!(wait_until(|| ping(root.path())), "first daemon never came up");

    let mut second = spawn(root.path());
    std::thread::sleep(Duration::from_millis(700));
    let second_refused = matches!(second.0.try_wait(), Ok(Some(st)) if !st.success());

    // The person notices and stops the stray copy (Ctrl+C / SIGTERM).
    let _ = Command::new("kill").arg("-TERM").arg(second.0.id().to_string()).status();
    let _ = second.0.wait();
    std::thread::sleep(Duration::from_millis(300));

    let service_reachable = ping(root.path());
    assert!(
        second_refused && service_reachable,
        "second instance refused to start: {second_refused}; original service still reachable afterwards: {service_reachable}"
    );
}
