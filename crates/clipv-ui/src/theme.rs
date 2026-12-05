use clipv_proto::{AppSettings, TagColor, ThemeMode};
use gtk::prelude::*;
use gtk::{gdk, gio};

pub const PANEL_W: i32 = 448;
pub const PANEL_H: i32 = 626;
pub const PANEL_RADIUS: f64 = 20.0;

pub const BASE_CSS: &str = r#"
window.clipv-popup, window.clipv-popup > *, window.clipv-popup overlay > box:not(.clipv-panel) {
  background: transparent;
}

.dark-theme .clipv-preview-backdrop {
  background-image: linear-gradient(135deg, #090d16 0%, #17153b 52%, #070a12 100%);
}
.light-theme .clipv-preview-backdrop {
  background-image: linear-gradient(135deg, #dbeafe 0%, #e0e7ff 52%, #eef2f6 100%);
}

.clipv-panel {
  border-radius: 20px;
  padding: 8px 13px 10px;
  transition: background-color 140ms ease-out;
}

.drag-bar {
  padding: 2px 0 4px;
}
.dark-theme .drag-grip {
  min-width: 40px;
  min-height: 4px;
  border-radius: 999px;
  background-color: rgba(255, 255, 255, 0.22);
  transition: background-color 120ms ease-out;
}
.dark-theme .drag-bar:hover .drag-grip {
  background-color: rgba(255, 255, 255, 0.42);
}
.light-theme .drag-grip {
  min-width: 40px;
  min-height: 4px;
  border-radius: 999px;
  background-color: rgba(15, 23, 42, 0.18);
  transition: background-color 120ms ease-out;
}
.light-theme .drag-bar:hover .drag-grip {
  background-color: rgba(15, 23, 42, 0.36);
}

/* ==================== DARK THEME ==================== */
.dark-theme .clipv-panel {
  background-color: rgba(16, 17, 22, 0.96);
  background-image: linear-gradient(to bottom, rgba(255, 255, 255, 0.055), rgba(255, 255, 255, 0.0) 30%);
  border: 1px solid rgba(255, 255, 255, 0.11);
  box-shadow: 0 26px 68px rgba(0, 0, 0, 0.65), 0 4px 16px rgba(0, 0, 0, 0.42);
}
.dark-theme .clipv-panel.glass {
  background-color: rgba(16, 17, 22, 0.80);
}

.dark-theme .clipv-title { color: rgba(243, 244, 246, 0.96); font-size: 13px; font-weight: 700; letter-spacing: 0.15px; }
.dark-theme .clipv-subtitle { color: rgba(156, 163, 175, 0.80); font-size: 11px; font-weight: 500; }

.dark-theme .mode-switcher {
  background-color: rgba(255, 255, 255, 0.055);
  border: 1px solid rgba(255, 255, 255, 0.09);
  border-radius: 10px;
  padding: 2px;
}
.dark-theme .mode-btn {
  min-height: 24px; padding: 2px 9px;
  border-radius: 8px;
  font-size: 11px; font-weight: 600;
  color: rgba(209, 213, 219, 0.72);
  background: transparent; border: none; box-shadow: none;
}
.dark-theme .mode-btn:hover { color: #ffffff; background-color: rgba(255, 255, 255, 0.06); }
.dark-theme .mode-btn.active {
  background-color: rgba(255, 255, 255, 0.14);
  color: #ffffff;
}

.dark-theme entry.clipv-search {
  min-height: 36px;
  padding: 0 12px;
  border-radius: 12px;
  border: 1px solid rgba(255, 255, 255, 0.10);
  background-color: rgba(255, 255, 255, 0.055);
  color: rgba(243, 244, 246, 0.96);
  font-size: 13px;
  caret-color: #60A5FA;
  box-shadow: none;
  outline: none;
}
.dark-theme entry.clipv-search:focus-within {
  border-color: rgba(96, 165, 250, 0.55);
  background-color: rgba(255, 255, 255, 0.08);
}

.dark-theme button.icon-btn {
  min-width: 28px; min-height: 28px; padding: 0 6px;
  border-radius: 9px;
  background-color: transparent;
  background-image: none;
  border: 1px solid transparent;
  color: rgba(209, 213, 219, 0.78);
  box-shadow: none;
}
.dark-theme button.icon-btn:hover {
  background-color: rgba(255, 255, 255, 0.10);
  color: #ffffff;
}
.dark-theme button.icon-btn.active {
  background-color: rgba(255, 255, 255, 0.16);
  border-color: rgba(255, 255, 255, 0.14);
  color: #ffffff;
}
.dark-theme button.icon-btn.paused {
  background-color: rgba(245, 158, 11, 0.22);
  border-color: rgba(251, 191, 36, 0.45);
  color: #FCD34D;
  padding: 0 9px;
}

.dark-theme .filter-pill {
  min-height: 22px; padding: 1px 8px;
  border-radius: 999px;
  font-size: 11px; font-weight: 600;
  color: rgba(209, 213, 219, 0.78);
  background-color: rgba(255, 255, 255, 0.055);
  border: 1px solid rgba(255, 255, 255, 0.08);
  box-shadow: none;
}
.dark-theme .filter-pill:hover {
  background-color: rgba(255, 255, 255, 0.11);
  color: #ffffff;
}
.dark-theme .filter-pill.active {
  background-color: rgba(96, 165, 250, 0.24);
  border-color: rgba(147, 197, 253, 0.52);
  color: #F8FAFC;
}
.dark-theme .filter-strip.tab-focused .filter-pill.active,
.dark-theme .filter-strip.tab-focused .tag-chip.active {
  border-color: rgba(147, 197, 253, 0.92);
  box-shadow: 0 0 0 1px rgba(147, 197, 253, 0.45);
}

.dark-theme .clip-card {
  background-color: rgba(255, 255, 255, 0.04);
  border: 1px solid rgba(255, 255, 255, 0.075);
  border-radius: 13px;
  padding: 8px 10px;
  transition: background-color 110ms ease-out, border-color 110ms ease-out;
}
.dark-theme .clip-card:hover {
  background-color: rgba(255, 255, 255, 0.078);
  border-color: rgba(255, 255, 255, 0.14);
}
.dark-theme .clip-card.selected {
  background-color: rgba(96, 165, 250, 0.14);
  border-color: rgba(96, 165, 250, 0.52);
  box-shadow: inset 0 0 0 1px rgba(96, 165, 250, 0.18), 0 4px 16px rgba(37, 99, 235, 0.12);
}

.dark-theme .clip-text { color: rgba(243, 244, 246, 0.95); font-size: 13px; }
.dark-theme .clip-meta { color: rgba(156, 163, 175, 0.78); font-size: 11px; font-weight: 500; }
.dark-theme .clip-index {
  color: rgba(156, 163, 175, 0.65);
  font-size: 10.5px; font-weight: 700;
  padding: 1px 5px; border-radius: 5px;
  background-color: rgba(255, 255, 255, 0.06);
}
.dark-theme .kind-badge {
  padding: 1px 7px; border-radius: 6px;
  font-size: 10.5px; font-weight: 700;
  background-color: rgba(255, 255, 255, 0.08);
  color: rgba(229, 231, 235, 0.88);
}
.dark-theme .kind-badge.link { background-color: rgba(59, 130, 246, 0.22); color: #93C5FD; }
.dark-theme .kind-badge.code { background-color: rgba(168, 85, 247, 0.22); color: #D8B4FE; }
.dark-theme .kind-badge.file { background-color: rgba(20, 184, 166, 0.22); color: #5EEAD4; }
.dark-theme .kind-badge.image { background-color: rgba(236, 72, 153, 0.20); color: #F9A8D4; }
.dark-theme .kind-badge.color { background-color: rgba(245, 158, 11, 0.20); color: #FCD34D; }

.dark-theme .code-box {
  background-color: rgba(0, 0, 0, 0.34);
  border: 1px solid rgba(255, 255, 255, 0.075);
  border-radius: 8px;
  padding: 6px 9px;
  font-family: monospace;
  font-size: 11.5px;
  color: rgba(226, 232, 240, 0.92);
}
.dark-theme .color-chip {
  min-height: 20px; padding: 1px 7px; border-radius: 6px;
  font-family: monospace; font-size: 11px; font-weight: 600;
  background-color: rgba(255, 255, 255, 0.08);
  border: 1px solid rgba(255, 255, 255, 0.10);
  color: rgba(243, 244, 246, 0.90);
  box-shadow: none;
}
.dark-theme .color-chip:hover { background-color: rgba(255, 255, 255, 0.16); }

/* Calm ghost action buttons */
.dark-theme button.card-act {
  min-width: 24px; min-height: 24px; padding: 0 5px;
  border-radius: 7px;
  background-color: transparent;
  background-image: none;
  border: 1px solid transparent;
  color: rgba(209, 213, 219, 0.75);
  font-size: 11px;
  box-shadow: none;
}
.dark-theme button.card-act:hover { background-color: rgba(255, 255, 255, 0.12); color: #ffffff; }
.dark-theme button.card-act.pinned {
  background-color: rgba(245, 158, 11, 0.22);
  border-color: rgba(251, 191, 36, 0.48);
  color: #FCD34D;
}
.dark-theme button.card-act.danger:hover {
  background-color: rgba(239, 68, 68, 0.30);
  color: #FECACA;
}

.dark-theme .footer-bar {
  border-top: 1px solid rgba(255, 255, 255, 0.08);
  padding-top: 8px; margin-top: 4px;
}
.dark-theme .footer-hint { color: rgba(156, 163, 175, 0.72); font-size: 11px; }
.dark-theme .clear-btn {
  min-height: 22px; padding: 1px 9px; border-radius: 8px;
  font-size: 11px; font-weight: 600;
  color: rgba(209, 213, 219, 0.78);
  background-color: rgba(255, 255, 255, 0.05);
  border: 1px solid rgba(255, 255, 255, 0.08);
  box-shadow: none;
}
.dark-theme .clear-btn:hover { background-color: rgba(239, 68, 68, 0.25); color: #FCA5A5; border-color: rgba(248, 113, 113, 0.35); }

.emoji-grid > flowboxchild {
  padding: 0;
  margin: 0;
  background: transparent;
}

.dark-theme .emoji-tile {
  min-width: 36px; min-height: 36px; padding: 2px;
  border-radius: 10px;
  background-color: rgba(255, 255, 255, 0.04);
  border: 1px solid transparent;
  font-size: 19px;
  box-shadow: none;
}
.dark-theme .emoji-tile:hover {
  background-color: rgba(255, 255, 255, 0.11);
  border-color: rgba(255, 255, 255, 0.14);
}
.dark-theme .emoji-tile.selected {
  background-color: rgba(96, 165, 250, 0.20);
  border-color: rgba(96, 165, 250, 0.55);
}

.dark-theme .editor-scroll {
  border-radius: 12px;
  background-color: rgba(0, 0, 0, 0.30);
  border: 1px solid rgba(255, 255, 255, 0.10);
}
.dark-theme textview.editor-view, .dark-theme textview.editor-view text {
  background: transparent;
  color: rgba(243, 244, 246, 0.95);
  font-size: 13px;
}

/* ==================== LIGHT THEME ==================== */
.light-theme .clipv-panel {
  background-color: rgba(250, 251, 253, 0.96);
  background-image: linear-gradient(to bottom, rgba(255, 255, 255, 0.80), rgba(255, 255, 255, 0.0) 32%);
  border: 1px solid rgba(15, 23, 42, 0.11);
  box-shadow: 0 22px 54px rgba(15, 23, 42, 0.18), 0 4px 14px rgba(15, 23, 42, 0.08);
}
.light-theme .clipv-panel.glass {
  background-color: rgba(249, 250, 252, 0.86);
}

.light-theme .clipv-title { color: #0F172A; font-size: 13px; font-weight: 700; letter-spacing: 0.15px; }
.light-theme .clipv-subtitle { color: #64748B; font-size: 11px; font-weight: 500; }

.light-theme .mode-switcher {
  background-color: rgba(15, 23, 42, 0.05);
  border: 1px solid rgba(15, 23, 42, 0.08);
  border-radius: 10px;
  padding: 2px;
}
.light-theme .mode-btn {
  min-height: 24px; padding: 2px 9px;
  border-radius: 8px;
  font-size: 11px; font-weight: 600;
  color: #475569;
  background: transparent; border: none; box-shadow: none;
}
.light-theme .mode-btn:hover { color: #0F172A; background-color: rgba(15, 23, 42, 0.05); }
.light-theme .mode-btn.active {
  background-color: #ffffff;
  color: #0F172A;
  box-shadow: 0 1px 2px rgba(15, 23, 42, 0.08);
}

.light-theme entry.clipv-search {
  min-height: 36px;
  padding: 0 12px;
  border-radius: 12px;
  border: 1px solid rgba(15, 23, 42, 0.12);
  background-color: rgba(255, 255, 255, 0.85);
  color: #0F172A;
  font-size: 13px;
  caret-color: #2563EB;
  box-shadow: none;
  outline: none;
}
.light-theme entry.clipv-search:focus-within {
  border-color: rgba(37, 99, 235, 0.55);
  background-color: #ffffff;
}

.light-theme button.icon-btn {
  min-width: 28px; min-height: 28px; padding: 0 6px;
  border-radius: 9px;
  background-color: transparent;
  background-image: none;
  border: 1px solid transparent;
  color: #475569;
  box-shadow: none;
}
.light-theme button.icon-btn:hover { background-color: rgba(15, 23, 42, 0.08); color: #0F172A; }
.light-theme button.icon-btn.active {
  background-color: #ffffff;
  border-color: rgba(15, 23, 42, 0.12);
  color: #0F172A;
  box-shadow: 0 1px 2px rgba(15, 23, 42, 0.08);
}
.light-theme button.icon-btn.paused {
  background-color: rgba(245, 158, 11, 0.18);
  border-color: rgba(217, 119, 6, 0.42);
  color: #B45309;
  padding: 0 9px;
}

.light-theme .filter-pill {
  min-height: 22px; padding: 1px 8px;
  border-radius: 999px;
  font-size: 11px; font-weight: 600;
  color: #475569;
  background-color: rgba(15, 23, 42, 0.05);
  border: 1px solid rgba(15, 23, 42, 0.08);
  box-shadow: none;
}
.light-theme .filter-pill:hover { background-color: rgba(15, 23, 42, 0.09); color: #0F172A; }
.light-theme .filter-pill.active {
  background-color: rgba(37, 99, 235, 0.14);
  border-color: rgba(37, 99, 235, 0.40);
  color: #1D4ED8;
}
.light-theme .filter-strip.tab-focused .filter-pill.active,
.light-theme .filter-strip.tab-focused .tag-chip.active {
  border-color: rgba(37, 99, 235, 0.85);
  box-shadow: 0 0 0 1px rgba(37, 99, 235, 0.35);
}

.light-theme .clip-card {
  background-color: rgba(255, 255, 255, 0.86);
  border: 1px solid rgba(15, 23, 42, 0.085);
  border-radius: 13px;
  padding: 8px 10px;
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.05);
  transition: background-color 110ms ease-out, border-color 110ms ease-out;
}
.light-theme .clip-card:hover {
  background-color: #ffffff;
  border-color: rgba(15, 23, 42, 0.16);
}
.light-theme .clip-card.selected {
  background-color: rgba(239, 246, 255, 0.96);
  border-color: rgba(37, 99, 235, 0.50);
  box-shadow: inset 0 0 0 1px rgba(37, 99, 235, 0.14), 0 3px 10px rgba(37, 99, 235, 0.08);
}

.light-theme .clip-text { color: #0F172A; font-size: 13px; }
.light-theme .clip-meta { color: #64748B; font-size: 11px; font-weight: 500; }
.light-theme .clip-index {
  color: #64748B;
  font-size: 10.5px; font-weight: 700;
  padding: 1px 5px; border-radius: 5px;
  background-color: rgba(15, 23, 42, 0.06);
}
.light-theme .kind-badge {
  padding: 1px 7px; border-radius: 6px;
  font-size: 10.5px; font-weight: 700;
  background-color: rgba(15, 23, 42, 0.07);
  color: #334155;
}
.light-theme .kind-badge.link { background-color: rgba(37, 99, 235, 0.12); color: #1D4ED8; }
.light-theme .kind-badge.code { background-color: rgba(147, 51, 234, 0.12); color: #7E22CE; }
.light-theme .kind-badge.file { background-color: rgba(13, 148, 136, 0.12); color: #0F766E; }
.light-theme .kind-badge.image { background-color: rgba(219, 39, 119, 0.12); color: #BE185D; }
.light-theme .kind-badge.color { background-color: rgba(217, 119, 6, 0.14); color: #B45309; }

.light-theme .code-box {
  background-color: rgba(15, 23, 42, 0.045);
  border: 1px solid rgba(15, 23, 42, 0.09);
  border-radius: 8px;
  padding: 6px 9px;
  font-family: monospace;
  font-size: 11.5px;
  color: #1E293B;
}
.light-theme .color-chip {
  min-height: 20px; padding: 1px 7px; border-radius: 6px;
  font-family: monospace; font-size: 11px; font-weight: 600;
  background-color: rgba(15, 23, 42, 0.055);
  border: 1px solid rgba(15, 23, 42, 0.10);
  color: #1E293B;
  box-shadow: none;
}
.light-theme .color-chip:hover { background-color: rgba(15, 23, 42, 0.11); }

.light-theme button.card-act {
  min-width: 24px; min-height: 24px; padding: 0 5px;
  border-radius: 7px;
  background-color: transparent;
  background-image: none;
  border: 1px solid transparent;
  color: #475569;
  font-size: 11px;
  box-shadow: none;
}
.light-theme button.card-act:hover { background-color: rgba(15, 23, 42, 0.09); color: #0F172A; }
.light-theme button.card-act.pinned {
  background-color: rgba(245, 158, 11, 0.18);
  border-color: rgba(217, 119, 6, 0.42);
  color: #B45309;
}
.light-theme button.card-act.danger:hover {
  background-color: rgba(239, 68, 68, 0.14);
  color: #B91C1C;
}

.light-theme .footer-bar {
  border-top: 1px solid rgba(15, 23, 42, 0.08);
  padding-top: 8px; margin-top: 4px;
}
.light-theme .footer-hint { color: #64748B; font-size: 11px; }
.light-theme .clear-btn {
  min-height: 22px; padding: 1px 9px; border-radius: 8px;
  font-size: 11px; font-weight: 600;
  color: #475569;
  background-color: rgba(15, 23, 42, 0.05);
  border: 1px solid rgba(15, 23, 42, 0.08);
  box-shadow: none;
}
.light-theme .clear-btn:hover { background-color: rgba(239, 68, 68, 0.14); color: #B91C1C; border-color: rgba(220, 38, 38, 0.35); }

.light-theme .emoji-tile {
  min-width: 36px; min-height: 36px; padding: 2px;
  border-radius: 10px;
  background-color: rgba(255, 255, 255, 0.72);
  border: 1px solid rgba(15, 23, 42, 0.07);
  font-size: 19px;
  box-shadow: none;
}
.light-theme .emoji-tile:hover {
  background-color: #ffffff;
  border-color: rgba(15, 23, 42, 0.16);
}
.light-theme .emoji-tile.selected {
  background-color: rgba(37, 99, 235, 0.14);
  border-color: rgba(37, 99, 235, 0.45);
}

.light-theme .editor-scroll {
  border-radius: 12px;
  background-color: rgba(255, 255, 255, 0.85);
  border: 1px solid rgba(15, 23, 42, 0.11);
}
.light-theme textview.editor-view, .light-theme textview.editor-view text {
  background: transparent;
  color: #0F172A;
  font-size: 13px;
}

/* ==================== SHARED CONTROLS ==================== */
/* Card actions are always visible (never hidden until hover). */
.card-actions { opacity: 1.0; }

.tag-accent {
  min-width: 3px;
  border-radius: 3px;
  margin-right: 2px;
}

.color-swatch {
  min-width: 38px; min-height: 38px;
  border-radius: 10px;
  border: 1px solid rgba(128, 128, 128, 0.35);
}

.tag-dot {
  min-width: 8px; min-height: 8px;
  border-radius: 4px;
}
.tag-chip {
  min-width: 16px; min-height: 16px; padding: 0;
  border-radius: 8px;
  border: 1px solid rgba(128, 128, 128, 0.35);
  box-shadow: none;
}
.tag-chip.active {
  border: 2px solid #ffffff;
  box-shadow: 0 0 0 1.5px rgba(59, 130, 246, 0.85);
}

.img-thumb-wrap {
  border-radius: 10px;
  border: 1px solid rgba(128, 128, 128, 0.22);
}
.img-overlay-pill {
  /* Caption on a bottom shade instead of a boxed badge: the shade fades in
     from nothing, so there is no hard shape sitting on the picture. */
  margin: 0;
  padding: 16px 9px 5px;
  border: none;
  border-radius: 0;
  background-color: transparent;
  background-image: linear-gradient(to bottom, rgba(8, 10, 16, 0.0), rgba(8, 10, 16, 0.30) 45%, rgba(8, 10, 16, 0.62));
  color: rgba(255, 255, 255, 0.88);
  text-shadow: 0 1px 2px rgba(0, 0, 0, 0.45);
  font-size: 10.5px;
  font-weight: 500;
  font-feature-settings: "tnum";
}

.card-tag-menu {
  background: transparent;
  border: none;
  padding: 0;
  margin: 0;
  box-shadow: none;
}
.dark-theme .card-tag-menu > button {
  min-width: 24px; min-height: 24px; padding: 0 5px;
  border-radius: 7px;
  background-color: transparent;
  background-image: none;
  border: 1px solid transparent;
  color: rgba(209, 213, 219, 0.75);
  font-size: 11px;
  box-shadow: none;
}
.dark-theme .card-tag-menu > button:hover { background-color: rgba(255, 255, 255, 0.12); color: #ffffff; }
.light-theme .card-tag-menu > button {
  min-width: 24px; min-height: 24px; padding: 0 5px;
  border-radius: 7px;
  background-color: transparent;
  background-image: none;
  border: 1px solid transparent;
  color: #475569;
  font-size: 11px;
  box-shadow: none;
}
.light-theme .card-tag-menu > button:hover { background-color: rgba(15, 23, 42, 0.09); color: #0F172A; }

.primary-pill {
  min-height: 28px; padding: 2px 13px;
  border-radius: 999px;
  font-size: 11.5px; font-weight: 700;
  background-color: #2563EB;
  background-image: none;
  color: #ffffff;
  border: none;
  box-shadow: none;
}
.primary-pill:hover { background-color: #1D4ED8; }

.confirm-bar {
  padding: 6px 10px;
  margin-bottom: 4px;
  border-radius: 10px;
  background-color: rgba(239, 68, 68, 0.12);
  border: 1px solid rgba(239, 68, 68, 0.28);
}

.toast-pill {
  padding: 4px 12px;
  border-radius: 999px;
  background-color: rgba(37, 99, 235, 0.92);
  color: #ffffff;
  font-size: 11.5px;
  font-weight: 600;
}

/* ==================== MODERN INLINE SETTINGS ==================== */
.pref-eyebrow {
  font-size: 10px;
  font-weight: 700;
  letter-spacing: 0.7px;
  margin: 4px 2px 3px;
}
.dark-theme .pref-eyebrow { color: rgba(156, 163, 175, 0.75); }
.light-theme .pref-eyebrow { color: #64748B; }

.dark-theme .pref-group {
  background-color: rgba(255, 255, 255, 0.04);
  border: 1px solid rgba(255, 255, 255, 0.085);
  border-radius: 13px;
}
.light-theme .pref-group {
  background-color: rgba(255, 255, 255, 0.92);
  border: 1px solid rgba(15, 23, 42, 0.085);
  border-radius: 13px;
  box-shadow: 0 1px 3px rgba(15, 23, 42, 0.05);
}

.pref-row { padding: 8px 11px; }
.dark-theme .pref-row-sep { border-top: 1px solid rgba(255, 255, 255, 0.07); }
.light-theme .pref-row-sep { border-top: 1px solid rgba(15, 23, 42, 0.07); }

.dark-theme .pref-row-title { color: rgba(243, 244, 246, 0.95); font-size: 12.5px; font-weight: 600; }
.light-theme .pref-row-title { color: #0F172A; font-size: 12.5px; font-weight: 600; }
.dark-theme .pref-row-sub { color: rgba(156, 163, 175, 0.78); font-size: 11px; }
.light-theme .pref-row-sub { color: #64748B; font-size: 11px; }

.dark-theme .seg-group {
  background-color: rgba(0, 0, 0, 0.28);
  border: 1px solid rgba(255, 255, 255, 0.09);
  border-radius: 9px;
  padding: 2px;
}
.light-theme .seg-group {
  background-color: rgba(15, 23, 42, 0.055);
  border: 1px solid rgba(15, 23, 42, 0.08);
  border-radius: 9px;
  padding: 2px;
}
.dark-theme button.seg-btn {
  min-height: 22px; padding: 1px 8px;
  border-radius: 7px;
  font-size: 11px; font-weight: 600;
  color: rgba(209, 213, 219, 0.72);
  background: transparent; background-image: none; border: none; box-shadow: none;
}
.dark-theme button.seg-btn:hover { color: #ffffff; background-color: rgba(255, 255, 255, 0.06); }
.dark-theme button.seg-btn.active { background-color: rgba(255, 255, 255, 0.16); color: #ffffff; }

.light-theme button.seg-btn {
  min-height: 22px; padding: 1px 8px;
  border-radius: 7px;
  font-size: 11px; font-weight: 600;
  color: #475569;
  background: transparent; background-image: none; border: none; box-shadow: none;
}
.light-theme button.seg-btn:hover { color: #0F172A; background-color: rgba(15, 23, 42, 0.05); }
.light-theme button.seg-btn.active {
  background-color: #ffffff;
  color: #0F172A;
  box-shadow: 0 1px 2px rgba(15, 23, 42, 0.10);
}

switch.clipv-switch {
  min-width: 38px; min-height: 22px;
  border-radius: 999px;
  border: 1px solid transparent;
  box-shadow: none;
  transition: background-color 140ms ease-out;
}
.dark-theme switch.clipv-switch { background-color: rgba(255, 255, 255, 0.16); }
.light-theme switch.clipv-switch { background-color: rgba(15, 23, 42, 0.18); }
switch.clipv-switch:checked,
.dark-theme switch.clipv-switch:checked,
.light-theme switch.clipv-switch:checked { background-color: #3B82F6; }
switch.clipv-switch > image { opacity: 0; min-width: 0; min-height: 0; }
switch.clipv-switch > slider {
  min-width: 16px; min-height: 16px;
  margin: 2px;
  border-radius: 999px;
  background-color: #ffffff;
  background-image: none;
  border: none;
  box-shadow: 0 1px 3px rgba(0, 0, 0, 0.28);
}

scale.clipv-scale trough {
  min-height: 4px;
  border-radius: 999px;
  border: none;
}
.dark-theme scale.clipv-scale trough { background-color: rgba(255, 255, 255, 0.14); }
.light-theme scale.clipv-scale trough { background-color: rgba(15, 23, 42, 0.14); }
scale.clipv-scale highlight {
  min-height: 4px;
  border-radius: 999px;
  background-color: #3B82F6;
}
scale.clipv-scale slider {
  min-width: 14px; min-height: 14px;
  margin: -5px 0;
  border-radius: 999px;
  background-color: #ffffff;
  background-image: none;
  border: 1px solid rgba(15, 23, 42, 0.16);
  box-shadow: 0 1px 4px rgba(0, 0, 0, 0.30);
}

.value-pill {
  padding: 1px 7px;
  border-radius: 6px;
  font-family: monospace;
  font-size: 11px;
  font-weight: 700;
}
.dark-theme .value-pill { background-color: rgba(255, 255, 255, 0.08); color: rgba(243, 244, 246, 0.90); }
.light-theme .value-pill { background-color: rgba(15, 23, 42, 0.06); color: #334155; }

.app-chip {
  padding: 2px 6px 2px 9px;
  border-radius: 999px;
  font-size: 11px;
  font-weight: 600;
}
.dark-theme .app-chip {
  background-color: rgba(255, 255, 255, 0.075);
  border: 1px solid rgba(255, 255, 255, 0.10);
  color: rgba(229, 231, 235, 0.90);
}
.light-theme .app-chip {
  background-color: rgba(15, 23, 42, 0.055);
  border: 1px solid rgba(15, 23, 42, 0.09);
  color: #1E293B;
}
button.app-chip-del {
  min-width: 16px; min-height: 16px; padding: 0 3px;
  border-radius: 999px;
  background: transparent; background-image: none; border: none; box-shadow: none;
  font-size: 11px;
}
.dark-theme button.app-chip-del { color: rgba(156, 163, 175, 0.85); }
.dark-theme button.app-chip-del:hover { background-color: rgba(239, 68, 68, 0.30); color: #FECACA; }
.light-theme button.app-chip-del { color: #64748B; }
.light-theme button.app-chip-del:hover { background-color: rgba(239, 68, 68, 0.16); color: #B91C1C; }

entry.app-add-entry {
  min-height: 28px;
  padding: 0 10px;
  border-radius: 9px;
  font-size: 12px;
  box-shadow: none;
  outline: none;
}
.dark-theme entry.app-add-entry {
  background-color: rgba(0, 0, 0, 0.28);
  border: 1px solid rgba(255, 255, 255, 0.10);
  color: rgba(243, 244, 246, 0.94);
}
.light-theme entry.app-add-entry {
  background-color: rgba(15, 23, 42, 0.04);
  border: 1px solid rgba(15, 23, 42, 0.11);
  color: #0F172A;
}

button.secondary-pill, button.danger-pill {
  min-height: 28px; padding: 2px 12px;
  border-radius: 9px;
  font-size: 11.5px; font-weight: 600;
  background-image: none;
  box-shadow: none;
}
.dark-theme button.secondary-pill {
  background-color: rgba(255, 255, 255, 0.07);
  border: 1px solid rgba(255, 255, 255, 0.11);
  color: rgba(229, 231, 235, 0.90);
}
.dark-theme button.secondary-pill:hover { background-color: rgba(255, 255, 255, 0.13); color: #ffffff; }
.light-theme button.secondary-pill {
  background-color: rgba(15, 23, 42, 0.055);
  border: 1px solid rgba(15, 23, 42, 0.10);
  color: #1E293B;
}
.light-theme button.secondary-pill:hover { background-color: rgba(15, 23, 42, 0.11); }

.dark-theme button.danger-pill {
  background-color: rgba(239, 68, 68, 0.16);
  border: 1px solid rgba(248, 113, 113, 0.30);
  color: #FCA5A5;
}
.dark-theme button.danger-pill:hover, .dark-theme button.danger-pill.armed, .dark-theme button.secondary-pill.armed {
  background-color: rgba(220, 38, 38, 0.78);
  border-color: rgba(248, 113, 113, 0.65);
  color: #ffffff;
}
.light-theme button.danger-pill {
  background-color: rgba(239, 68, 68, 0.10);
  border: 1px solid rgba(220, 38, 38, 0.25);
  color: #B91C1C;
}
.light-theme button.danger-pill:hover, .light-theme button.danger-pill.armed, .light-theme button.secondary-pill.armed {
  background-color: #DC2626;
  border-color: #DC2626;
  color: #ffffff;
}

/* The scroll indicator lives in the gutter between the cards and the panel
   edge, so it never sits on top of card borders or buttons. */
scrolledwindow.gutter-scroll { margin-right: -10px; }
scrollbar, scrollbar trough { background: transparent; border: none; box-shadow: none; }
scrollbar slider {
  min-width: 4px; min-height: 32px;
  margin: 3px 2px;
  border: none;
  border-radius: 999px;
}
.dark-theme scrollbar slider { background-color: rgba(255, 255, 255, 0.26); }
.dark-theme scrollbar slider:hover, .dark-theme scrollbar slider:active { background-color: rgba(255, 255, 255, 0.45); }
.light-theme scrollbar slider { background-color: rgba(15, 23, 42, 0.24); }
.light-theme scrollbar slider:hover, .light-theme scrollbar slider:active { background-color: rgba(15, 23, 42, 0.42); }
"#;

pub fn dynamic_css(settings: &AppSettings, is_dark: bool) -> String {
    let op = settings.panel_opacity.clamp(0.45, 0.98);
    let mut css = String::new();
    if is_dark {
        css.push_str(&format!(
            ".dark-theme .clipv-panel.glass {{ background-color: rgba(16, 17, 22, {op:.3}); }}\n\
             /* Tooltips live in a separate GTK top-level window without .dark-theme. */\n\
             tooltip, tooltip.background {{\n\
               background-color: rgba(28, 30, 38, 0.97);\n\
               border: 1px solid rgba(255, 255, 255, 0.16);\n\
               border-radius: 8px;\n\
               padding: 4px 9px;\n\
               box-shadow: 0 6px 18px rgba(0, 0, 0, 0.50);\n\
             }}\n\
             tooltip label {{ color: #F3F4F6; font-size: 11.5px; font-weight: 500; }}\n"
        ));
    } else {
        let light_op = (op + 0.08).clamp(0.55, 0.98);
        css.push_str(&format!(
            ".light-theme .clipv-panel.glass {{ background-color: rgba(249, 250, 252, {light_op:.3}); }}\n\
             tooltip, tooltip.background {{\n\
               background-color: rgba(255, 255, 255, 0.98);\n\
               border: 1px solid rgba(15, 23, 42, 0.14);\n\
               border-radius: 8px;\n\
               padding: 4px 9px;\n\
               box-shadow: 0 6px 18px rgba(15, 23, 42, 0.18);\n\
             }}\n\
             tooltip label {{ color: #0F172A; font-size: 11.5px; font-weight: 500; }}\n"
        ));
    }
    for tag in TagColor::ALL {
        let name = tag.label().to_ascii_lowercase();
        let d = tag.hex_dark();
        let l = tag.hex_light();
        css.push_str(&format!(
            ".dark-theme .tag-{name} {{ background-color: {d}; }}\n\
             .light-theme .tag-{name} {{ background-color: {l}; }}\n"
        ));
    }
    css
}

pub fn load_css(dynamic: &str) -> gtk::CssProvider {
    let dyn_provider = gtk::CssProvider::new();
    if let Some(display) = gdk::Display::default() {
        let base = gtk::CssProvider::new();
        base.load_from_string(BASE_CSS);
        gtk::style_context_add_provider_for_display(
            &display,
            &base,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        dyn_provider.load_from_string(dynamic);
        gtk::style_context_add_provider_for_display(
            &display,
            &dyn_provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION + 1,
        );
    }
    dyn_provider
}

pub fn resolve_is_dark(mode: ThemeMode) -> bool {
    match mode {
        ThemeMode::Dark => true,
        ThemeMode::Light => false,
        ThemeMode::System => gnome_prefers_dark(),
    }
}

pub fn gnome_prefers_dark() -> bool {
    if let Some(src) = gio::SettingsSchemaSource::default() {
        if src.lookup("org.gnome.desktop.interface", true).is_some() {
            let s = gio::Settings::new("org.gnome.desktop.interface");
            return s.string("color-scheme").as_str() == "prefer-dark";
        }
    }
    true
}

pub fn apply_theme_classes(root: &impl IsA<gtk::Widget>, is_dark: bool) {
    if is_dark {
        root.add_css_class("dark-theme");
        root.remove_css_class("light-theme");
    } else {
        root.add_css_class("light-theme");
        root.remove_css_class("dark-theme");
    }
    if let Some(s) = gtk::Settings::default() {
        s.set_gtk_interface_color_scheme(if is_dark {
            gtk::InterfaceColorScheme::Dark
        } else {
            gtk::InterfaceColorScheme::Light
        });
    }
}
