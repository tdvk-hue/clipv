//! Hyprland (Omarchy) stand-in for the GNOME Shell bridge.
//!
//! GNOME needs a Shell extension for everything only the compositor can do. On Hyprland the
//! same jobs are done from here with the tools the desktop already has:
//!
//! - where to open: the pointer (`hyprctl cursorpos`); Hyprland does not tell where the
//!   text caret is
//! - what was copied: `wl-paste --watch` runs `clipv-ui --hypr-clip-event` on every change
//!   (`--hypr-watch` starts that watcher), which reads the clipboard and hands it to `clipvd`
//! - pasting: `wl-copy`, focus the window that was in use, then Omarchy's own universal
//!   paste (Ctrl+V, or Ctrl+Shift+V in a terminal)
//! - frosted glass: GTK asks Hyprland for blur itself (`backdrop-filter` in `HYPR_CSS`)

use clipv_proto::ipc::{Client, Request, runtime_dir};
use clipv_proto::{AnchorPos, AnchorSource, PasteMode};
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, SystemTime};

const UI_CLASS: &str = "local.clipv.ui";
const IMAGE_MIMES: [&str; 5] = ["image/png", "image/jpeg", "image/webp", "image/gif", "image/bmp"];
const MAX_TEXT_BYTES: usize = 16_000_000;
const MAX_IMAGE_BYTES: usize = 100 * 1024 * 1024;
/// How long our own clipboard writes are ignored by the watcher.
const SUPPRESS: Duration = Duration::from_millis(900);

/// GTK only asks the compositor for blur under a `backdrop-filter`.
pub const HYPR_CSS: &str = ".clipv-panel.glass { backdrop-filter: blur(20px); }\n";

/// Address of the window that was in use when the popup opened: the paste goes there.
static TARGET: Mutex<Option<String>> = Mutex::new(None);

pub fn active() -> bool {
    std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_some()
}

fn hyprctl_json(what: &str) -> Option<serde_json::Value> {
    let out = Command::new("hyprctl").args([what, "-j"]).output().ok()?;
    serde_json::from_slice(&out.stdout).ok()
}

fn dispatch(lua: &str) {
    let _ = Command::new("hyprctl")
        .args(["dispatch", lua])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// The pointer, and the screen it is on, in Hyprland's layout coordinates. The popup's
/// window covers that whole screen (see `hyprland/clipv.lua`).
pub fn get_anchor() -> Option<AnchorPos> {
    let mut focus = (0, 0);
    if let Some(win) = hyprctl_json("activewindow") {
        let class = win["class"].as_str().unwrap_or("");
        if let Some(addr) = win["address"].as_str().filter(|_| class != UI_CLASS) {
            *TARGET.lock().ok()? = Some(addr.to_string());
            focus = (
                win["at"][0].as_i64().unwrap_or(0) as i32,
                win["size"][0].as_i64().unwrap_or(0) as i32,
            );
        } else if class != UI_CLASS {
            *TARGET.lock().ok()? = None;
        }
    }
    let pos = hyprctl_json("cursorpos")?;
    let (x, y) = (pos["x"].as_i64()? as i32, pos["y"].as_i64()? as i32);
    let monitors = hyprctl_json("monitors")?;
    let rect = |m: &serde_json::Value| -> Option<(i32, i32, i32, i32)> {
        let scale = m["scale"].as_f64().filter(|s| *s > 0.0).unwrap_or(1.0);
        let (mut w, mut h) = (m["width"].as_f64()? / scale, m["height"].as_f64()? / scale);
        if m["transform"].as_i64().unwrap_or(0) % 2 == 1 {
            std::mem::swap(&mut w, &mut h);
        }
        Some((m["x"].as_i64()? as i32, m["y"].as_i64()? as i32, w.floor() as i32, h.floor() as i32))
    };
    let list = monitors.as_array()?;
    let (mon_x, mon_y, mon_w, mon_h) = list
        .iter()
        .filter_map(rect)
        .find(|(mx, my, mw, mh)| x >= *mx && x < mx + mw && y >= *my && y < my + mh)
        .or_else(|| list.iter().find(|m| m["focused"].as_bool() == Some(true)).and_then(rect))?;
    Some(AnchorPos {
        x,
        y,
        mon_x,
        mon_y,
        mon_w,
        mon_h,
        caret_h: 0,
        focus_x: focus.0,
        focus_w: focus.1.max(0),
        source: AnchorSource::Pointer,
    })
}

fn suppress_file() -> PathBuf {
    runtime_dir().join("hypr-own-copy")
}

fn mark_own_copy() {
    let _ = std::fs::create_dir_all(runtime_dir());
    let _ = std::fs::write(suppress_file(), b"");
}

fn is_own_copy() -> bool {
    std::fs::metadata(suppress_file())
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| SystemTime::now().duration_since(t).ok())
        .is_some_and(|age| age < SUPPRESS)
}

/// Puts `content` (or the file at that path) on the clipboard, then pastes it.
pub fn paste_item(mime: &str, content_or_path: &str, is_file_path: bool, mode: PasteMode) {
    mark_own_copy();
    let bytes = if is_file_path {
        std::fs::read(content_or_path).unwrap_or_default()
    } else {
        content_or_path.as_bytes().to_vec()
    };
    let mut cmd = Command::new("wl-copy");
    // Plain text is left untyped so wl-copy offers every text flavour apps ask for.
    if !(mime.is_empty() || mime.starts_with("text/plain")) {
        cmd.args(["--type", mime]);
    }
    if let Ok(mut child) = cmd.stdin(Stdio::piped()).spawn() {
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(&bytes);
        }
        let _ = child.wait();
    }
    refocus_and_paste(mode);
}

/// Gives the keyboard back to the window that was in use and pastes there (unless the
/// user chose "copy only"). Off the main thread: the popup has to finish hiding first.
pub fn refocus_and_paste(mode: PasteMode) -> bool {
    mark_own_copy();
    let target = TARGET.lock().ok().and_then(|t| t.clone());
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(70));
        let Some(addr) = target else { return };
        dispatch(&format!("hl.dsp.focus({{ window = 'address:{addr}' }})"));
        if mode == PasteMode::CopyOnly {
            return;
        }
        std::thread::sleep(Duration::from_millis(60));
        let still_there = hyprctl_json("activewindow")
            .is_some_and(|w| w["address"].as_str() == Some(addr.as_str()));
        if still_there {
            dispatch("o.universal_paste");
        }
    });
    true
}

fn wl_paste(args: &[&str]) -> Option<Vec<u8>> {
    let out = Command::new("wl-paste").args(args).stderr(Stdio::null()).output().ok()?;
    out.status.success().then_some(out.stdout)
}

fn push(req: Request) {
    if let Ok(mut c) = Client::connect() {
        let _ = c.call(&req);
    }
}

/// `clipv-ui --hypr-clip-event`: the clipboard changed; record it. Same rules as the GNOME
/// bridge (`_onClipboardChanged` in extension.js).
pub fn clip_event() {
    if is_own_copy() {
        return;
    }
    let Some(types) = wl_paste(&["--list-types"]) else { return };
    let types = String::from_utf8_lossy(&types);
    let mimes: Vec<&str> = types.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    if mimes.is_empty() {
        return;
    }
    // Password managers mark what they copy; that never goes into the history.
    if mimes.iter().any(|m| {
        let m = m.to_lowercase();
        m.contains("password") || m.contains("secret")
    }) {
        return;
    }
    let source_app = hyprctl_json("activewindow")
        .and_then(|w| w["class"].as_str().map(str::to_string))
        .unwrap_or_default();
    let img = IMAGE_MIMES.iter().copied().find(|m| mimes.contains(m));
    let has_text = mimes
        .iter()
        .any(|m| m.starts_with("text/plain") || *m == "UTF8_STRING" || *m == "STRING");

    let push_image = |mime: &str| {
        let Some(data) = wl_paste(&["--type", mime]) else { return };
        if data.is_empty() || data.len() > MAX_IMAGE_BYTES {
            return;
        }
        let dir = runtime_dir().join("incoming");
        let _ = std::fs::create_dir_all(&dir);
        let stamp = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = dir.join(format!("{stamp}-{}.bin", std::process::id()));
        if std::fs::write(&path, &data).is_err() {
            return;
        }
        match Client::connect() {
            Ok(mut c) => {
                let _ = c.call(&Request::PushClip {
                    mime: mime.to_string(),
                    text: None,
                    html: None,
                    image_path: Some(path.to_string_lossy().into_owned()),
                    source_app: source_app.clone(),
                    sensitive: false,
                });
            }
            // Daemon not running: do not let captures pile up in the RAM-backed folder.
            Err(_) => {
                let _ = std::fs::remove_file(&path);
            }
        }
    };

    // Spreadsheets offer a picture and the text of what was copied; the text is what
    // people expect back, so a picture is only taken when no plain text is offered.
    if let Some(mime) = img.filter(|_| !has_text) {
        push_image(mime);
        return;
    }
    if let Some(mime) = ["text/uri-list", "x-special/gnome-copied-files"]
        .into_iter()
        .find(|m| mimes.contains(m))
    {
        if let Some(data) = wl_paste(&["--no-newline", "--type", mime]) {
            push(Request::PushClip {
                mime: mime.to_string(),
                text: Some(String::from_utf8_lossy(&data).into_owned()),
                html: None,
                image_path: None,
                source_app,
                sensitive: false,
            });
        }
        return;
    }
    if has_text {
        let text = wl_paste(&["--no-newline", "--type", "text"])
            .or_else(|| wl_paste(&["--no-newline"]))
            .unwrap_or_default();
        if text.len() > MAX_TEXT_BYTES {
            return;
        }
        let text = String::from_utf8_lossy(&text).into_owned();
        if text.trim().is_empty() {
            if let Some(mime) = img {
                push_image(mime);
            }
            return;
        }
        let html = mimes
            .contains(&"text/html")
            .then(|| wl_paste(&["--no-newline", "--type", "text/html"]))
            .flatten()
            .filter(|d| !d.is_empty() && d.len() <= 512 * 1024)
            .map(|d| String::from_utf8_lossy(&d).replace('\0', ""))
            .filter(|h| !h.trim().is_empty());
        push(Request::PushClip {
            mime: "text/plain".to_string(),
            text: Some(text),
            html,
            image_path: None,
            source_app,
            sensitive: false,
        });
    }
}

/// `clipv-ui --hypr-watch`: stays up and reports every clipboard change.
pub fn watch() -> std::process::ExitCode {
    let me = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("clipv-ui"));
    match Command::new("wl-paste").arg("--watch").arg(me).arg("--hypr-clip-event").status() {
        Ok(s) if s.success() => std::process::ExitCode::SUCCESS,
        _ => std::process::ExitCode::FAILURE,
    }
}
