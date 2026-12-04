use clipv_proto::{AppSettings, TagColor, ThemeMode};
use gtk::prelude::*;
use gtk::{gdk, gio};

pub const PANEL_W: i32 = 444;
pub const PANEL_H: i32 = 556;
pub const PANEL_RADIUS: f64 = 20.0;

pub const BASE_CSS: &str = r#"
window.clipv-popup, window.clipv-popup > * {
  background: transparent;
}

.dark-theme .clipv-preview-backdrop {
  background-image: linear-gradient(135deg, #0b1120 0%, #17153b 50%, #090d16 100%);
}
.light-theme .clipv-preview-backdrop {
  background-image: linear-gradient(135deg, #dbeafe 0%, #e0e7ff 50%, #f1f5f9 100%);
}

.clipv-panel {
  border-radius: 20px;
  padding: 13px 13px 10px;
  transition: background-color 140ms ease-out;
}

/* ==================== DARK THEME ==================== */
.dark-theme .clipv-panel {
  background-color: rgba(18, 19, 24, 0.95);
  background-image: linear-gradient(to bottom, rgba(255, 255, 255, 0.055), rgba(255, 255, 255, 0.0) 32%);
  border: 1px solid rgba(255, 255, 255, 0.11);
  box-shadow: 0 24px 64px rgba(0, 0, 0, 0.62), 0 4px 16px rgba(0, 0, 0, 0.38);
}
.dark-theme .clipv-panel.glass {
  background-color: rgba(18, 19, 24, 0.80);
}

.dark-theme .clipv-title { color: rgba(243, 244, 246, 0.95); font-size: 13px; font-weight: 700; letter-spacing: 0.2px; }
.dark-theme .clipv-subtitle { color: rgba(156, 163, 175, 0.80); font-size: 11px; font-weight: 500; }

.dark-theme entry.clipv-search {
  min-height: 38px;
  padding: 0 12px;
  border-radius: 13px;
  border: 1px solid rgba(255, 255, 255, 0.10);
  background-color: rgba(255, 255, 255, 0.06);
  color: rgba(243, 244, 246, 0.96);
  font-size: 13.5px;
  caret-color: #60A5FA;
  box-shadow: none;
  outline: none;
}
.dark-theme entry.clipv-search:focus-within {
  border-color: rgba(96, 165, 250, 0.55);
  background-color: rgba(255, 255, 255, 0.085);
}

.dark-theme .icon-btn {
  min-width: 30px; min-height: 30px; padding: 0 8px;
  border-radius: 10px;
  background-color: rgba(255, 255, 255, 0.06);
  border: 1px solid rgba(255, 255, 255, 0.09);
  color: rgba(229, 231, 235, 0.85);
  box-shadow: none;
}
.dark-theme .icon-btn:hover {
  background-color: rgba(255, 255, 255, 0.12);
  color: #ffffff;
}
.dark-theme .icon-btn.paused {
  background-color: rgba(245, 158, 11, 0.22);
  border-color: rgba(251, 191, 36, 0.45);
  color: #FCD34D;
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

.dark-theme .clip-card {
  background-color: rgba(255, 255, 255, 0.045);
  border: 1px solid rgba(255, 255, 255, 0.075);
  border-radius: 13px;
  padding: 8px 11px;
  transition: background-color 110ms ease-out, border-color 110ms ease-out;
}
.dark-theme .clip-card:hover {
  background-color: rgba(255, 255, 255, 0.082);
  border-color: rgba(255, 255, 255, 0.14);
}
.dark-theme .clip-card.selected {
  background-color: rgba(96, 165, 250, 0.14);
  border-color: rgba(96, 165, 250, 0.52);
  box-shadow: inset 0 0 0 1px rgba(96, 165, 250, 0.18);
}

.dark-theme .clip-text { color: rgba(243, 244, 246, 0.94); font-size: 13px; }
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
  border: 1px solid rgba(255, 255, 255, 0.07);
  border-radius: 8px;
  padding: 7px 9px;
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

.dark-theme .card-act {
  min-width: 24px; min-height: 24px; padding: 0 5px;
  border-radius: 7px;
  background-color: rgba(255, 255, 255, 0.06);
  border: 1px solid rgba(255, 255, 255, 0.08);
  color: rgba(209, 213, 219, 0.82);
  font-size: 11px;
  box-shadow: none;
}
.dark-theme .card-act:hover { background-color: rgba(255, 255, 255, 0.15); color: #ffffff; }
.dark-theme .card-act.pinned {
  background-color: rgba(245, 158, 11, 0.24);
  border-color: rgba(251, 191, 36, 0.50);
  color: #FCD34D;
}
.dark-theme .card-act.danger:hover {
  background-color: rgba(239, 68, 68, 0.35);
  border-color: rgba(248, 113, 113, 0.50);
  color: #FECACA;
}

.dark-theme .footer-bar {
  border-top: 1px solid rgba(255, 255, 255, 0.08);
  padding-top: 8px; margin-top: 6px;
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

/* ==================== LIGHT THEME ==================== */
.light-theme .clipv-panel {
  background-color: rgba(250, 251, 253, 0.96);
  background-image: linear-gradient(to bottom, rgba(255, 255, 255, 0.75), rgba(255, 255, 255, 0.0) 34%);
  border: 1px solid rgba(15, 23, 42, 0.11);
  box-shadow: 0 22px 54px rgba(15, 23, 42, 0.18), 0 4px 14px rgba(15, 23, 42, 0.08);
}
.light-theme .clipv-panel.glass {
  background-color: rgba(249, 250, 252, 0.84);
}

.light-theme .clipv-title { color: #0F172A; font-size: 13px; font-weight: 700; letter-spacing: 0.2px; }
.light-theme .clipv-subtitle { color: #64748B; font-size: 11px; font-weight: 500; }

.light-theme entry.clipv-search {
  min-height: 38px;
  padding: 0 12px;
  border-radius: 13px;
  border: 1px solid rgba(15, 23, 42, 0.12);
  background-color: rgba(255, 255, 255, 0.78);
  color: #0F172A;
  font-size: 13.5px;
  caret-color: #2563EB;
  box-shadow: none;
  outline: none;
}
.light-theme entry.clipv-search:focus-within {
  border-color: rgba(37, 99, 235, 0.55);
  background-color: #ffffff;
}

.light-theme .icon-btn {
  min-width: 30px; min-height: 30px; padding: 0 8px;
  border-radius: 10px;
  background-color: rgba(15, 23, 42, 0.05);
  border: 1px solid rgba(15, 23, 42, 0.09);
  color: #334155;
  box-shadow: none;
}
.light-theme .icon-btn:hover { background-color: rgba(15, 23, 42, 0.10); color: #0F172A; }
.light-theme .icon-btn.paused {
  background-color: rgba(245, 158, 11, 0.18);
  border-color: rgba(217, 119, 6, 0.42);
  color: #B45309;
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

.light-theme .clip-card {
  background-color: rgba(255, 255, 255, 0.72);
  border: 1px solid rgba(15, 23, 42, 0.08);
  border-radius: 13px;
  padding: 8px 11px;
  transition: background-color 110ms ease-out, border-color 110ms ease-out;
}
.light-theme .clip-card:hover {
  background-color: rgba(255, 255, 255, 0.94);
  border-color: rgba(15, 23, 42, 0.16);
}
.light-theme .clip-card.selected {
  background-color: rgba(239, 246, 255, 0.95);
  border-color: rgba(37, 99, 235, 0.50);
  box-shadow: inset 0 0 0 1px rgba(37, 99, 235, 0.14);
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
  padding: 7px 9px;
  font-family: monospace;
  font-size: 11.5px;
  color: #1E293B;
}
.light-theme .color-chip {
  min-height: 20px; padding: 1px 7px; border-radius: 6px;
  font-family: monospace; font-size: 11px; font-weight: 600;
  background-color: rgba(15, 23, 42, 0.06);
  border: 1px solid rgba(15, 23, 42, 0.10);
  color: #1E293B;
  box-shadow: none;
}
.light-theme .color-chip:hover { background-color: rgba(15, 23, 42, 0.12); }

.light-theme .card-act {
  min-width: 24px; min-height: 24px; padding: 0 5px;
  border-radius: 7px;
  background-color: rgba(15, 23, 42, 0.05);
  border: 1px solid rgba(15, 23, 42, 0.08);
  color: #475569;
  font-size: 11px;
  box-shadow: none;
}
.light-theme .card-act:hover { background-color: rgba(15, 23, 42, 0.12); color: #0F172A; }
.light-theme .card-act.pinned {
  background-color: rgba(245, 158, 11, 0.18);
  border-color: rgba(217, 119, 6, 0.42);
  color: #B45309;
}
.light-theme .card-act.danger:hover {
  background-color: rgba(239, 68, 68, 0.16);
  border-color: rgba(220, 38, 38, 0.35);
  color: #B91C1C;
}

.light-theme .footer-bar {
  border-top: 1px solid rgba(15, 23, 42, 0.08);
  padding-top: 8px; margin-top: 6px;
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

/* ==================== SHARED CONTROLS ==================== */
.card-actions { opacity: 0.0; transition: opacity 100ms ease-out; }
.clip-card:hover .card-actions,
.clip-card.selected .card-actions,
.clip-card.has-pin .card-actions { opacity: 1.0; }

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
  background-color: rgba(255, 255, 255, 0.06);
  border: 1px solid rgba(255, 255, 255, 0.08);
  color: rgba(209, 213, 219, 0.82);
  font-size: 11px;
  box-shadow: none;
}
.dark-theme .card-tag-menu > button:hover { background-color: rgba(255, 255, 255, 0.15); color: #ffffff; }
.light-theme .card-tag-menu > button {
  min-width: 24px; min-height: 24px; padding: 0 5px;
  border-radius: 7px;
  background-color: rgba(15, 23, 42, 0.05);
  border: 1px solid rgba(15, 23, 42, 0.08);
  color: #475569;
  font-size: 11px;
  box-shadow: none;
}
.light-theme .card-tag-menu > button:hover { background-color: rgba(15, 23, 42, 0.12); color: #0F172A; }

.confirm-bar {
  padding: 6px 10px;
  margin-bottom: 6px;
  border-radius: 10px;
  background-color: rgba(239, 68, 68, 0.12);
  border: 1px solid rgba(239, 68, 68, 0.28);
}

.toast-pill {
  padding: 4px 12px;
  border-radius: 999px;
  background-color: rgba(37, 99, 235, 0.90);
  color: #ffffff;
  font-size: 11.5px;
  font-weight: 600;
}

scrollbar { background: transparent; }
scrollbar slider { min-width: 5px; border-radius: 3px; background-color: rgba(128, 128, 128, 0.35); }
"#;

pub fn dynamic_css(settings: &AppSettings, is_dark: bool) -> String {
    let op = settings.panel_opacity.clamp(0.45, 0.98);
    let mut css = String::new();
    if is_dark {
        css.push_str(&format!(
            ".dark-theme .clipv-panel.glass {{ background-color: rgba(20, 21, 26, {op:.3}); }}\n"
        ));
    } else {
        let light_op = (op + 0.08).clamp(0.55, 0.98);
        css.push_str(&format!(
            ".light-theme .clipv-panel.glass {{ background-color: rgba(249, 250, 252, {light_op:.3}); }}\n"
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
