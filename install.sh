#!/bin/sh
set -e
cd "$(dirname "$0")"

# One installer for every desktop: it picks the variant that fits the session
# it is run in. GNOME (below) or Hyprland / Omarchy (hyprland/install.sh).
if [ -n "$HYPRLAND_INSTANCE_SIGNATURE" ]; then
    exec sh hyprland/install.sh "$@"
fi

UUID="clipv@thomasdavik"
EXT="$HOME/.local/share/gnome-shell/extensions/$UUID"
BIN_DIR="$HOME/.local/bin"
UNIT_DIR="$HOME/.config/systemd/user"

SKIP_TESTS=0
for arg in "$@"; do
    case "$arg" in
        --skip-tests) SKIP_TESTS=1 ;;
        -h|--help)
            echo "Usage: ./install.sh [--skip-tests]"
            exit 0
            ;;
        *)
            echo "Unknown option: $arg" >&2
            exit 1
            ;;
    esac
done

for cmd in cargo rustc pkg-config glib-compile-schemas; do
    if ! command -v "$cmd" >/dev/null 2>&1; then
        echo "Missing required tool: $cmd" >&2
        exit 1
    fi
done
if ! pkg-config --exists gtk4 2>/dev/null; then
    echo "Missing gtk4 development headers (sudo dnf install gtk4-devel)" >&2
    exit 1
fi

if [ "$SKIP_TESTS" != "1" ]; then
    echo "== Running Rust test suite"
    cargo test --workspace --offline -q
fi

echo "== Building release binaries"
cargo build --release --offline --workspace

echo "== Installing binaries and systemd user service"
mkdir -p "$BIN_DIR" "$UNIT_DIR" "$HOME/.local/share/dbus-1/services" "$HOME/.config/autostart"
install -m 755 target/release/clipvd "$BIN_DIR/clipvd.new"
mv -f "$BIN_DIR/clipvd.new" "$BIN_DIR/clipvd"
install -m 755 target/release/clipv-ui "$BIN_DIR/clipv-ui.new"
mv -f "$BIN_DIR/clipv-ui.new" "$BIN_DIR/clipv-ui"

install -m 644 systemd/clipvd.service "$UNIT_DIR/clipvd.service"

cat > "$HOME/.local/share/dbus-1/services/local.clipv.ui.service" <<SVC
[D-BUS Service]
Name=local.clipv.ui
Exec=$BIN_DIR/clipv-ui --gapplication-service
SVC

cat > "$HOME/.config/autostart/clipv-ui.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=ClipV (background)
Exec=$BIN_DIR/clipv-ui --background
NoDisplay=true
X-GNOME-Autostart-enabled=true
DESK

mkdir -p "$HOME/.local/share/applications"
cat > "$HOME/.local/share/applications/local.clipv.ui.desktop" <<DESK
[Desktop Entry]
Type=Application
Name=ClipV
Comment=Clipboard history and Emoji picker (Super+V)
Exec=$BIN_DIR/clipv-ui
Icon=edit-paste
DBusActivatable=true
StartupNotify=true
Categories=Utility;
Keywords=clipboard;history;paste;emoji;win+v;
DESK
update-desktop-database "$HOME/.local/share/applications" 2>/dev/null || true

echo "== Installing GNOME Shell 50/51 bridge extension"
mkdir -p "$EXT/schemas"
install -m 644 extension/clipv@thomasdavik/extension.js \
    extension/clipv@thomasdavik/glass.js \
    extension/clipv@thomasdavik/metadata.json "$EXT/"
install -m 644 extension/clipv@thomasdavik/schemas/*.gschema.xml "$EXT/schemas/"
glib-compile-schemas --strict "$EXT/schemas"

# Free <Super>v from GNOME's message tray while keeping <Super>m intact.
CURRENT_TRAY=$(gsettings get org.gnome.shell.keybindings toggle-message-tray 2>/dev/null || echo "")
case "$CURRENT_TRAY" in
    *"<Super>v"*)
        gsettings set org.gnome.shell.keybindings toggle-message-tray "['<Super>m']"
        echo "Updated GNOME notification tray shortcut to Super+M (freeing Super+V for ClipV)"
        ;;
esac

# Instant <Super>v binding for the current session; the extension cleans this up
# on next login once native clipv-toggle-shortcut loads in GNOME Shell.
KB="/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/clipv/"
KBS="/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings"
LIST=$(dconf read "$KBS" 2>/dev/null || echo "")
# Only treat the running extension as owning Super+V when GNOME Shell has
# loaded the newer bridge (exposing GetAnchorRect alongside native
# clipv-toggle-shortcut), not an older pre-relogin instance in memory.
if gnome-extensions info "$UUID" 2>/dev/null | grep -q "ACTIVE" \
    && busctl --user introspect local.ClipV.Shell /local/ClipV/Shell 2>/dev/null | grep -q "GetAnchorRect"; then
    EXT_HANDLES_SHORTCUT=1
else
    EXT_HANDLES_SHORTCUT=0
fi
case "$LIST" in
    *"$KB"*) HAVE_FALLBACK=1 ;;
    *) HAVE_FALLBACK=0 ;;
esac
# Once the new extension is running and has already taken over Super+V (it
# removes the fallback itself at login), re-adding the fallback would bind the key twice.
if [ "$EXT_HANDLES_SHORTCUT" = "1" ] && [ "$HAVE_FALLBACK" = "0" ]; then
    echo "Super+V is already handled by the running ClipV extension"
else
    dconf write "${KB}name" "'ClipV'"
    dconf write "${KB}command" "'$BIN_DIR/clipv-ui'"
    dconf write "${KB}binding" "'<Super>v'"
    case "$LIST" in
        *"$KB"*) ;;
        ""|"@as []") dconf write "$KBS" "['$KB']" ;;
        *) dconf write "$KBS" "${LIST%]}, '$KB']" ;;
    esac
fi

if ! gnome-extensions enable "$UUID" 2>/dev/null; then
    current=$(gsettings get org.gnome.shell enabled-extensions)
    case "$current" in
        *"'$UUID'"*) ;;
        *) gsettings set org.gnome.shell enabled-extensions "$(printf '%s' "$current" |
               python3 -c "import ast,sys; l=ast.literal_eval(sys.stdin.read().replace('@as ','')); print(l+['$UUID'])")" ;;
    esac
fi

echo "== Starting clipvd and prewarming clipv-ui"
systemctl --user daemon-reload
systemctl --user enable clipvd.service >/dev/null 2>&1
systemctl --user restart clipvd.service

pkill -x clipv-ui 2>/dev/null && sleep 0.4 || true
# When run from a shell without the desktop session's variables (ssh, an AI
# agent), borrow them from the user session so the popup still gets prewarmed.
if [ -z "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
    for var in WAYLAND_DISPLAY DISPLAY; do
        val=$(systemctl --user show-environment 2>/dev/null | sed -n "s/^$var=//p")
        [ -n "$val" ] && export "$var=$val"
    done
fi
if [ -n "${WAYLAND_DISPLAY:-}${DISPLAY:-}" ]; then
    setsid "$BIN_DIR/clipv-ui" --background >/dev/null 2>&1 < /dev/null &
fi

sleep 0.4
"$BIN_DIR/clipvd" doctor

echo
echo "Done! Log out and log back in once so GNOME Shell loads ClipV on Super+V."
