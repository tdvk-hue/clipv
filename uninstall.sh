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
pkill -f "wl-paste --watch .*clipv-ui" 2>/dev/null || true
pkill -x clipv-ui 2>/dev/null || true

# Hyprland / Omarchy variant: its rules and the line that loads them.
rm -f "$HOME/.config/hypr/clipv.lua"
if [ -f "$HOME/.config/hypr/hyprland.lua" ]; then
    sed -i '/^require("hypr.clipv")$/d' "$HOME/.config/hypr/hyprland.lua"
    hyprctl reload >/dev/null 2>&1 || true
fi
systemctl --user disable --now clipvd.service 2>/dev/null || true

rm -f "$HOME/.config/systemd/user/clipvd.service"
rm -f "$HOME/.local/bin/clipvd" "$HOME/.local/bin/clipv-ui"
rm -f "$HOME/.local/share/dbus-1/services/local.clipv.ui.service"
rm -f "$HOME/.config/autostart/clipv-ui.desktop"
rm -f "$HOME/.local/share/applications/local.clipv.ui.desktop"
rm -rf "$HOME/.local/share/gnome-shell/extensions/$UUID"
KB="/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/clipv/"
KBS="/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings"
dconf reset -f "$KB" 2>/dev/null || true
LIST=$(dconf read "$KBS" 2>/dev/null || echo "")
case "$LIST" in
    *"'$KB'"*)
        NEW=$(printf '%s' "$LIST" | sed -e "s#, '$KB'##; s#'$KB', ##; s#'$KB'##")
        [ "$NEW" = "[]" ] && NEW="@as []"
        dconf write "$KBS" "$NEW" 2>/dev/null || true
        ;;
esac
systemctl --user daemon-reload 2>/dev/null || true

if [ "$PURGE" = "1" ]; then
    rm -rf "$HOME/.local/share/clipv" "$HOME/.config/clipv"
    echo "Removed ClipV and purged encrypted vault & config."
else
    echo "Removed ClipV binaries and extension (kept ~/.local/share/clipv vault)."
fi
