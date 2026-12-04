#!/bin/sh
set -e
UUID="clipv@thomasdavik"
PURGE=0
for arg in "$@"; do
    case "$arg" in
        --purge) PURGE=1 ;;
        -h|--help)
            echo "Usage: ./uninstall.sh [--purge]"
            exit 0
            ;;
    esac
done

gnome-extensions disable "$UUID" 2>/dev/null || true
pkill -x clipv-ui 2>/dev/null || true
systemctl --user disable --now clipvd.service 2>/dev/null || true

rm -f "$HOME/.config/systemd/user/clipvd.service"
rm -f "$HOME/.local/bin/clipvd" "$HOME/.local/bin/clipv-ui"
rm -f "$HOME/.local/share/dbus-1/services/local.clipv.ui.service"
rm -f "$HOME/.config/autostart/clipv-ui.desktop"
rm -rf "$HOME/.local/share/gnome-shell/extensions/$UUID"
systemctl --user daemon-reload 2>/dev/null || true

if [ "$PURGE" = "1" ]; then
    rm -rf "$HOME/.local/share/clipv" "$HOME/.config/clipv"
    echo "Removed ClipV and purged encrypted vault & config."
else
    echo "Removed ClipV binaries and extension (kept ~/.local/share/clipv vault)."
fi
