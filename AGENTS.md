# ClipV — Project Rules

- **Workspace:** `~/Projects/clipv`
- **Architecture:** Maximum Rust (`clipv-proto`, `clipv-daemon`, `clipv-ui`), with only a paper-thin GNOME Shell 50/51 bridge (`extension/clipv@thomasdavik/`) for global `Super+V`, Wayland clipboard events, caret/pointer anchor, Dual Kawase glass, and virtual-keyboard paste.
- **Hyprland / Omarchy variant (same branch):** no Shell bridge. `crates/clipv-ui/src/hypr.rs` does the bridge's jobs (pointer anchor via `hyprctl`, clipboard watcher `clipv-ui --hypr-watch` -> `--hypr-clip-event` -> `clipvd`, paste via `wl-copy` + focus + Omarchy's `o.universal_paste`, blur via GTK `backdrop-filter`); `hyprland/clipv.lua` has the window rules and `Super+V`; `./install.sh` picks the variant itself. No caret anchor there (pointer only), and Smart paste always pastes.
- **Privacy & Security:**
  - Zero network access (`clipvd` runs sandboxed).
  - Clipboard history and image blobs are encrypted at rest with `XChaCha20-Poly1305`, keyed via GNOME Keyring (`org.freedesktop.secrets`).
  - Password managers and sensitive clipboard MIME hints are never recorded.
  - Never put secrets, keys, tokens, or personal data in git-tracked files.
- **UI & Design:**
  - Pure GTK4 (`gtk4 = "0.11"`, `v4_20`), supporting both **Dark** and **Light** modes (following GNOME system color-scheme by default, with user override).
  - Calm, frosted-glass floating popup anchored cleanly at the active caret or mouse pointer.
- **Git:** Approved private remote: `https://github.com/tdvk-hue/clipv.git`. Never push unless asked or approved.
- **Handover:** Keep `HANDOVER.md` updated locally at the end of multi-step sessions (`HANDOVER.md` is gitignored and never pushed).
