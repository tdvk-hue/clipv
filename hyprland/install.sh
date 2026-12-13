#!/bin/sh
# Installs ClipV on Hyprland / Omarchy for the current user.
# No root needed. Safe to run again after changes.
#
#   ~/.local/bin/                clipvd (encrypted history), clipv-ui (pop-up; also the
#                                clipboard watcher: clipv-ui --hypr-watch)
#   ~/.config/systemd/user/      clipvd.service
#   ~/.config/hypr/clipv.lua     window rules, Super+V, autostart
#
# Needs: rust (rustup), gtk4, wl-clipboard, a Secret Service keyring
# (gnome-keyring). All but Rust ship with Omarchy.
set -e
cd "$(dirname "$0")/.."
PATH="$HOME/.cargo/bin:$PATH"
BIN="$HOME/.local/bin"
UNIT="$HOME/.config/systemd/user"

for arg in "$@"; do
    case "$arg" in
        --skip-tests) ;;   # accepted for the shared ./install.sh; this variant runs none
        -h|--help) echo "Usage: ./install.sh"; exit 0 ;;
        *) echo "Unknown option: $arg" >&2; exit 1 ;;
    esac
done

for p in cargo wl-copy wl-paste hyprctl; do
    command -v "$p" >/dev/null || { echo "Missing: $p" >&2; exit 1; }
done

echo "== Building"
cargo build --release --workspace

echo "== Installing programs and the history service"
mkdir -p "$BIN" "$UNIT" "$HOME/.local/share/dbus-1/services" "$HOME/.local/share/applications"
for b in clipvd clipv-ui; do
    install -m 755 "target/release/$b" "$BIN/$b.new"
    mv -f "$BIN/$b.new" "$BIN/$b"
done
install -m 644 systemd/clipvd.service "$UNIT/clipvd.service"
cat > "$HOME/.local/share/dbus-1/services/local.clipv.ui.service" <<SVC
[D-BUS Service]
Name=local.clipv.ui
Exec=$BIN/clipv-ui --gapplication-service
SVC
cat > "$HOME/.local/share/applications/local.clipv.ui.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=ClipV
Comment=Clipboard history and Emoji picker (Super+V)
Exec=$BIN/clipv-ui
Icon=edit-paste
DBusActivatable=true
StartupNotify=true
Categories=Utility;
Keywords=clipboard;history;paste;emoji;win+v;
DESK
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true

echo "== Hyprland rules and shortcut"
HYPR="$HOME/.config/hypr"
install -m 644 hyprland/clipv.lua "$HYPR/clipv.lua"
if ! grep -q 'require("hypr.clipv")' "$HYPR/hyprland.lua"; then
    # Before the personal bindings, so those still win.
    if grep -q '^require("hypr.bindings")' "$HYPR/hyprland.lua"; then
        sed -i 's|^require("hypr.bindings")|require("hypr.clipv")\n&|' "$HYPR/hyprland.lua"
    else
        printf '\nrequire("hypr.clipv")\n' >> "$HYPR/hyprland.lua"
    fi
fi
hyprctl reload >/dev/null 2>&1 || true

echo "== Starting the history service, the pop-up and the clipboard watcher"
systemctl --user daemon-reload
systemctl --user enable clipvd.service >/dev/null 2>&1
systemctl --user restart clipvd.service
pkill -f "wl-paste --watch $BIN/clipv-ui" 2>/dev/null || true
pkill -x clipv-ui 2>/dev/null && sleep 0.4 || true
( setsid "$BIN/clipv-ui" --background >/dev/null 2>&1 < /dev/null & )
( setsid "$BIN/clipv-ui" --hypr-watch >/dev/null 2>&1 < /dev/null & )

sleep 0.6
"$BIN/clipvd" doctor || true

echo
echo "Done. Super+V opens ClipV."
