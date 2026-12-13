# ClipV

A fast, Rust-first **Windows + V** clipboard manager for **GNOME (Wayland)** — inspired by Copyous, with frosted glass, light & dark modes, encrypted local storage, built-in Emoji & Symbols picker, and cursor/caret-anchored popups.

## Features

- **Opens right where you are (`Super+V`):** Anchors cleanly at your active text caret or mouse pointer (clamped to screen edges), and pastes directly into your active window — including terminals.
- **Built in Rust:** Core classifier, text transforms, syntax/search highlighters, encrypted vault (`clipvd`), and GTK4 frosted-glass UI (`clipv-ui`) are written in Rust; only a minimal GNOME Shell 50/51 bridge handles Wayland global shortcut, clipboard events, caret coordinates, Dual Kawase glass, and paste injection.
- **Rich Previews & Copyous Organization:**
  - Text, Code (with pure-Rust syntax highlighting), Links (with quick open), Colors (swatch + clickable HEX/RGB/HSL chips), Images (encrypted PNG/JPEG/WebP/GIF blobs with overlaid dimensions pill + **Save to `~/Pictures`**), Files, and Symbols/Emoji.
  - **Inline Quick-Edit & Transforms (`Ctrl+E`):** Edit any clip inline or apply 1-click transforms (**Trim**, **Single line**, **lowercase**, **UPPERCASE**, **Title Case**, **Clean URL** tracking removal, **Format JSON**).
  - **Built-in Emoji & Symbols Picker (`Tab`):** Searchable grid of emojis & typography/currency/arrow symbols.
  - Pin favorites (`Ctrl+P`), tag with 9 colors (+ left accent bar & tag filtering), paste as plain text (`Shift+Enter`), search-match highlighting, `Ctrl+1..9` quick paste.
- **Light & Dark Themes:** Automatically follows GNOME appearance (with manual override in Settings).
- **Privacy First:** `XChaCha20-Poly1305` encrypted vault & image blobs keyed via GNOME Keyring, zero network access (`PrivateNetwork=yes`), and automatic password-manager exclusion.

## Shortcuts

| Shortcut | Action |
|---|---|
| `Super + V` | Open / close ClipV at cursor |
| `Tab` | Switch between **Clips** and **Emoji & Symbols** |
| `↑` / `↓` | Move selection |
| `Enter` / Click | Paste into active window |
| `Shift + Enter` | Paste as plain text |
| `Ctrl + E` | Inline Inspect / Edit & 1-click transforms |
| `Ctrl + 1..9` | Quick-paste item 1–9 |
| `Ctrl + P` | Pin / unpin selected item |
| `Ctrl + Del` | Delete selected item |
| `Ctrl + ,` | Open Settings |
| `Esc` | Back / clear search / close |

## Install

```sh
./install.sh
```

The same installer works on both desktops and picks the right variant itself:

- **GNOME** (Wayland): log out and log back in once so GNOME Shell loads the `clipv@thomasdavik` bridge extension.
- **Hyprland / Omarchy**: no extension. `clipv-ui` itself watches the clipboard (`wl-paste --watch`),
  opens at the pointer, and pastes with Omarchy's universal paste. `Super+V` opens ClipV
  (Omarchy's own clipboard manager stays on `Super+Ctrl+V`). See `hyprland/`.
