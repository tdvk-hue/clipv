mod keyring;
mod server;
mod state;
mod store;
mod sync;

use clipv_proto::ipc::{Client, Reply, Request, socket_path};
use std::os::unix::fs::PermissionsExt;
use std::process::Command;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        None => {
            if let Err(e) = server::serve() {
                eprintln!("clipvd: {e}");
                std::process::exit(1);
            }
        }
        Some("doctor") => run_doctor(),
        Some("push-text") => {
            let text = args[1..].join(" ");
            if text.is_empty() {
                eprintln!("usage: clipvd push-text <text>");
                std::process::exit(2);
            }
            let mut client = Client::connect().expect("clipvd is not running");
            let r = client.call(&Request::PushClip {
                mime: "text/plain".into(),
                text: Some(text),
                html: None,
                image_path: None,
                source_app: "cli".into(),
                sensitive: false,
            });
            println!("{r:?}");
        }
        Some("seed-demo") => seed_demo(),
        Some(other) => {
            eprintln!("Unknown command: {other}");
            eprintln!("Usage: clipvd [doctor | push-text <text> | seed-demo]");
            std::process::exit(2);
        }
    }
}

fn run_doctor() {
    let mut ok = true;
    let sock = socket_path();
    match std::fs::metadata(&sock) {
        Ok(m) => {
            let mode = m.permissions().mode() & 0o777;
            println!("Socket: {} (mode {:03o})", sock.display(), mode);
            if mode != 0o600 {
                println!("  WARN: expected mode 600");
                ok = false;
            }
        }
        Err(e) => {
            println!("Socket: MISSING ({e})");
            ok = false;
        }
    }

    match Client::connect().and_then(|mut c| c.call(&Request::Status)) {
        Ok(Reply::Status(st)) => {
            println!("Daemon: v{} · {} items ({} pinned, {} images)", st.version, st.item_count, st.pinned_count, st.blob_count);
            println!("Keyring: {} · encrypted={}", st.keyring_status, st.encrypted);
            if !st.encrypted {
                ok = false;
            }
        }
        Ok(other) => {
            println!("Daemon: unexpected reply {other:?}");
            ok = false;
        }
        Err(e) => {
            println!("Daemon: unreachable ({e})");
            ok = false;
        }
    }

    if let Ok(Reply::SyncStatus(sync_st)) = Client::connect().and_then(|mut c| c.call(&Request::GetSyncStatus)) {
        let role = match sync_st.role {
            clipv_proto::SyncRole::Off => "off",
            clipv_proto::SyncRole::Hub => "hub",
            clipv_proto::SyncRole::Client => "client",
        };
        let state_str = if let Some(err) = sync_st.last_error {
            err
        } else if sync_st.role == clipv_proto::SyncRole::Off {
            "disabled".into()
        } else if sync_st.paired {
            "paired & ready".into()
        } else {
            "waiting for pairing".into()
        };
        println!("Sync: {} ({state_str})", role);
    }

    let home = std::env::var("HOME").unwrap_or_default();
    let ext_dir = format!("{home}/.local/share/gnome-shell/extensions/clipv@thomasdavik");
    let ext_ok = std::path::Path::new(&ext_dir).join("extension.js").exists()
        && std::path::Path::new(&ext_dir).join("schemas/gschemas.compiled").exists();
    println!("Extension files: {} ({})", if ext_ok { "installed" } else { "missing" }, ext_dir);

    if let Ok(out) = Command::new("gsettings")
        .args(["get", "org.gnome.shell.keybindings", "toggle-message-tray"])
        .output()
    {
        let s = String::from_utf8_lossy(&out.stdout).trim().to_string();
        println!("GNOME notification tray binding: {s}");
    }

    if !ok {
        std::process::exit(1);
    }
}

fn seed_demo() {
    let mut client = Client::connect().expect("clipvd is not running");
    let samples = [
        ("text/plain", "Meeting notes: review release checklist at 14:00 and archive docs folder.", "obsidian.desktop"),
        ("text/plain", "https://github.com/boerdereinar/copyous", "google-chrome.desktop"),
        ("text/plain", "#3B82F6", "figma.desktop"),
        ("text/plain", "fn compute_popup_pos(x: i32, y: i32) -> (i32, i32) {\n    (x.clamp(14, 1478), y.clamp(14, 518))\n}", "code.desktop"),
        ("text/plain", "🚀", "gnome-characters.desktop"),
        ("text/uri-list", "file:///usr/local/share/clipv/README.md", "org.gnome.Nautilus.desktop"),
    ];
    for (mime, text, app) in samples {
        let _ = client.call(&Request::PushClip {
            mime: mime.into(),
            text: Some(text.into()),
            html: None,
            image_path: None,
            source_app: app.into(),
            sensitive: false,
        });
    }
    println!("Seeded 6 sample clips.");
}
