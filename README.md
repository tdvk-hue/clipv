# ClipV

A fast, Rust-first **Windows + V** clipboard manager for **GNOME (Wayland)** — inspired by Copyous, with frosted glass, light & dark modes, encrypted local storage, and cursor/caret-anchored popups.

## Features

- **Opens where you are (`Super+V`):** Anchors cleanly at your active text caret or mouse pointer (clamped to screen edges), and pastes directly into your active window.
- **Maximum Rust:** Core classifier, encrypted vault (`clipvd`), and GTK4 frosted-glass UI (`clipv-ui`) are written in Rust; only a tiny GNOME Shell 50/51 bridge handles Wayland global shortcut, clipboard events, caret coordinates, Dual Kawase glass, and paste injection.
- **Rich Previews & Copyous Organization:**
  - Text, Code (with syntax-language detection), Links (with quick open), Colors (swatch + clickable HEX/RGB/HSL chips), Images (encrypted PNG/JPEG/WebP/GIF blobs), Files, and Symbols/Emoji.
  - Pin favorites, tag with 9 colors, paste as plain text (`Shift+Enter`), instant search, `Ctrl+1..9` quick paste.
- **Light & Dark Themes:** Automatically follows GNOME appearance (with manual override in Settings).
- **Privacy First:** `XChaCha20-Poly1305` encrypted vault & image blobs keyed via GNOME Keyring, zero network access (`PrivateNetwork=yes`), and automatic password-manager exclusion.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Super + V` | Open / close ClipV at cursor |
| `↑` / `↓` | Move selection |
| `Enter` / Click | Paste into active window |
| `Shift + Enter` | Paste as plain text |
| `Ctrl + 1..9` | Quick-paste item 1–9 |
| `Ctrl + P` | Pin / unpin selected item |
| `Ctrl + Del` | Delete selected item |
| `Ctrl + ,` | Open Settings |
| `Esc` | Clear search or close |

## Install

```sh
./install.sh
```

Then log out and log back in once so GNOME Shell loads the `clipv@thomasdavik` bridge extension.
