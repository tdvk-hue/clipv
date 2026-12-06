use crate::markup::{highlight_code_pango, highlight_query_pango};
use clipv_proto::{ClipId, ClipItem, ClipKind, TagColor};
use gtk::prelude::*;
use gtk::{gdk, glib, pango};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone)]
pub struct CardCallbacks {
    pub on_paste: Rc<dyn Fn(ClipId, bool)>,
    pub on_copy_raw: Rc<dyn Fn(String)>,
    pub on_edit: Rc<dyn Fn(ClipId)>,
    pub on_toggle_pin: Rc<dyn Fn(ClipId)>,
    pub on_set_tag: Rc<dyn Fn(ClipId, Option<TagColor>)>,
    pub on_delete: Rc<dyn Fn(ClipId)>,
}

pub fn format_rel_time(ts: u64) -> String {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(ts);
    format_rel_time_at(ts, now)
}

fn format_exact_local(ts: u64, now: u64) -> Option<String> {
    let ts_i = i64::try_from(ts).ok()?;
    let now_i = i64::try_from(now).ok()?;
    let dt = glib::DateTime::from_unix_local(ts_i).ok()?;
    let now_dt = glib::DateTime::from_unix_local(now_i).ok()?;
    let fmt = if dt.year() == now_dt.year() && dt.day_of_year() == now_dt.day_of_year() {
        "%H:%M"
    } else if dt.year() == now_dt.year() {
        "%b %-d %H:%M"
    } else {
        "%b %-d %Y %H:%M"
    };
    dt.format(fmt).ok().map(|s| s.to_string())
}

fn format_full_local(ts: u64) -> Option<String> {
    let ts_i = i64::try_from(ts).ok()?;
    glib::DateTime::from_unix_local(ts_i)
        .ok()?
        .format("%Y-%m-%d %H:%M:%S")
        .ok()
        .map(|s| s.to_string())
}

fn format_rel_time_at(ts: u64, now: u64) -> String {
    let diff = now.saturating_sub(ts);
    let rel = if diff < 60 {
        "just now".into()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    };
    match format_exact_local(ts, now) {
        Some(exact) => format!("{rel} · {exact}"),
        None => rel,
    }
}

pub fn format_bytes(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{} KB", bytes / 1024)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

pub fn build_card(
    item: &ClipItem,
    index: usize,
    selected: bool,
    query: &str,
    is_dark: bool,
    image_texture: Option<&gdk::Texture>,
    cb: &CardCallbacks,
) -> gtk::Box {
    let outer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    outer.add_css_class("clip-card");
    if selected {
        outer.add_css_class("selected");
    }
    if item.pinned {
        outer.add_css_class("has-pin");
    }

    if let Some(tag) = item.tag {
        let bar = gtk::Box::new(gtk::Orientation::Vertical, 0);
        bar.add_css_class("tag-accent");
        bar.add_css_class(&format!("tag-{}", tag.label().to_ascii_lowercase()));
        outer.append(&bar);
    }

    let card = gtk::Box::new(gtk::Orientation::Vertical, 5);
    card.set_hexpand(true);

    // Top row: index + kind pill + tag dot + meta + actions
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    top.set_valign(gtk::Align::Center);

    if index < 9 {
        let idx_lbl = gtk::Label::new(Some(&format!("{}", index + 1)));
        idx_lbl.add_css_class("clip-index");
        idx_lbl.set_valign(gtk::Align::Center);
        top.append(&idx_lbl);
    }

    let (badge_text, badge_class) = match &item.kind {
        ClipKind::Text { .. } => ("Text", ""),
        ClipKind::Code { language, .. } => (language.as_str(), "code"),
        ClipKind::Link { .. } => ("Link", "link"),
        ClipKind::Color { .. } => ("Color", "color"),
        ClipKind::Image { .. } => ("Image", "image"),
        ClipKind::File { count, .. } => (if *count > 1 { "Files" } else { "File" }, "file"),
        ClipKind::Character { .. } => ("Glyph", ""),
    };
    let kind_lbl = gtk::Label::new(Some(badge_text));
    kind_lbl.add_css_class("kind-badge");
    kind_lbl.set_valign(gtk::Align::Center);
    if !badge_class.is_empty() {
        kind_lbl.add_css_class(badge_class);
    }
    top.append(&kind_lbl);

    if item.html.is_some() && matches!(item.kind, ClipKind::Text { .. } | ClipKind::Link { .. }) {
        let rich_lbl = gtk::Label::new(Some("Rich"));
        rich_lbl.add_css_class("kind-badge");
        rich_lbl.add_css_class("link");
        rich_lbl.set_valign(gtk::Align::Center);
        rich_lbl.set_tooltip_text(Some("Rich formatting preserved (Shift+Enter for plain text)"));
        top.append(&rich_lbl);
    }

    if let Some(tag) = item.tag {
        let dot = gtk::Box::new(gtk::Orientation::Horizontal, 0);
        dot.add_css_class("tag-dot");
        dot.add_css_class(&format!("tag-{}", tag.label().to_ascii_lowercase()));
        dot.set_valign(gtk::Align::Center);
        dot.set_tooltip_text(Some(tag.label()));
        top.append(&dot);
    }

    let app_short = item
        .source_app
        .strip_suffix(".desktop")
        .unwrap_or(&item.source_app)
        .split('.')
        .next_back()
        .unwrap_or(&item.source_app);
    let meta_str = if app_short.is_empty() {
        format_rel_time(item.used_at)
    } else {
        format!("{app_short} · {}", format_rel_time(item.used_at))
    };
    let meta_lbl = gtk::Label::builder()
        .label(&meta_str)
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(pango::EllipsizeMode::End)
        .build();
    meta_lbl.add_css_class("clip-meta");
    meta_lbl.set_valign(gtk::Align::Center);
    if let Some(full) = format_full_local(item.used_at) {
        meta_lbl.set_tooltip_text(Some(&full));
    }
    top.append(&meta_lbl);

    // Quick actions (native symbolic icons)
    let acts = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    acts.add_css_class("card-actions");

    let id = item.id;

    // Pin button
    let pin_btn = gtk::Button::from_icon_name("view-pin-symbolic");
    pin_btn.add_css_class("card-act");
    if item.pinned {
        pin_btn.add_css_class("pinned");
    }
    pin_btn.set_tooltip_text(Some(if item.pinned { "Unpin (Ctrl+P)" } else { "Pin (Ctrl+P)" }));
    {
        let f = Rc::clone(&cb.on_toggle_pin);
        pin_btn.connect_clicked(move |_| f(id));
    }
    acts.append(&pin_btn);

    // Tag picker popover
    let tag_btn = gtk::MenuButton::new();
    tag_btn.set_child(Some(&gtk::Image::from_icon_name("color-select-symbolic")));
    tag_btn.add_css_class("card-tag-menu");
    tag_btn.set_tooltip_text(Some("Color tag"));
    let pop = gtk::Popover::new();
    let pop_box = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    pop_box.set_margin_top(6);
    pop_box.set_margin_bottom(6);
    pop_box.set_margin_start(6);
    pop_box.set_margin_end(6);
    for t in TagColor::ALL {
        let dot_btn = gtk::Button::new();
        dot_btn.add_css_class("tag-chip");
        dot_btn.add_css_class(&format!("tag-{}", t.label().to_ascii_lowercase()));
        if item.tag == Some(t) {
            dot_btn.add_css_class("active");
        }
        dot_btn.set_tooltip_text(Some(t.label()));
        let f = Rc::clone(&cb.on_set_tag);
        let pop_ref = pop.clone();
        let next = if item.tag == Some(t) { None } else { Some(t) };
        dot_btn.connect_clicked(move |_| {
            pop_ref.popdown();
            f(id, next);
        });
        pop_box.append(&dot_btn);
    }
    let clr_tag = gtk::Button::from_icon_name("window-close-symbolic");
    clr_tag.add_css_class("card-act");
    {
        let f = Rc::clone(&cb.on_set_tag);
        let pop_ref = pop.clone();
        clr_tag.connect_clicked(move |_| {
            pop_ref.popdown();
            f(id, None);
        });
    }
    pop_box.append(&clr_tag);
    pop.set_child(Some(&pop_box));
    tag_btn.set_popover(Some(&pop));
    acts.append(&tag_btn);

    // Inspect / Edit button
    let edit_btn = gtk::Button::from_icon_name("document-edit-symbolic");
    edit_btn.add_css_class("card-act");
    edit_btn.set_tooltip_text(Some("Inspect / Edit (Ctrl+E)"));
    {
        let f = Rc::clone(&cb.on_edit);
        edit_btn.connect_clicked(move |_| f(id));
    }
    acts.append(&edit_btn);

    // Plain-text paste button
    if !matches!(item.kind, ClipKind::Image { .. }) {
        let plain_btn = gtk::Button::from_icon_name("edit-paste-symbolic");
        plain_btn.add_css_class("card-act");
        plain_btn.set_tooltip_text(Some("Paste as plain text (Shift+Enter)"));
        let f = Rc::clone(&cb.on_paste);
        plain_btn.connect_clicked(move |_| f(id, true));
        acts.append(&plain_btn);
    }

    // Delete button
    let del_btn = gtk::Button::from_icon_name("user-trash-symbolic");
    del_btn.add_css_class("card-act");
    del_btn.add_css_class("danger");
    del_btn.set_tooltip_text(Some("Delete (Ctrl+Del)"));
    {
        let f = Rc::clone(&cb.on_delete);
        del_btn.connect_clicked(move |_| f(id));
    }
    acts.append(&del_btn);

    top.append(&acts);
    card.append(&top);

    // Body by ClipKind
    match &item.kind {
        ClipKind::Text { chars, words, .. } => {
            let lbl = gtk::Label::builder()
                .xalign(0.0)
                .wrap(true)
                .wrap_mode(pango::WrapMode::WordChar)
                .lines(2)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            lbl.set_markup(&highlight_query_pango(&item.preview, query, is_dark));
            lbl.add_css_class("clip-text");
            card.append(&lbl);

            let sub = gtk::Label::builder()
                .label(&format!("{chars} chars · {words} words"))
                .xalign(0.0)
                .build();
            sub.add_css_class("clip-meta");
            card.append(&sub);
        }
        ClipKind::Code { language, lines } => {
            let snippet: String = item
                .preview
                .lines()
                .take(3)
                .collect::<Vec<_>>()
                .join("\n");
            let code_lbl = gtk::Label::builder()
                .xalign(0.0)
                // Code keeps its own line breaks; a line that is too long ends
                // in "…" instead of being chopped in the middle of a word.
                .wrap(false)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            code_lbl.set_markup(&highlight_code_pango(&snippet, language, is_dark));
            code_lbl.add_css_class("code-box");
            card.append(&code_lbl);

            let sub = gtk::Label::builder()
                .label(&format!("{language} · {lines} lines"))
                .xalign(0.0)
                .build();
            sub.add_css_class("clip-meta");
            card.append(&sub);
        }
        ClipKind::Link { domain, path } => {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            let col = gtk::Box::new(gtk::Orientation::Vertical, 2);
            col.set_hexpand(true);

            let dom_lbl = gtk::Label::builder()
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            dom_lbl.set_markup(&highlight_query_pango(domain, query, is_dark));
            dom_lbl.add_css_class("clip-text");
            col.append(&dom_lbl);

            let url_lbl = gtk::Label::builder()
                .label(&format!("{domain}{path}"))
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            url_lbl.add_css_class("clip-meta");
            col.append(&url_lbl);

            row.append(&col);

            let open_btn = gtk::Button::from_icon_name("web-browser-symbolic");
            open_btn.add_css_class("card-act");
            open_btn.set_valign(gtk::Align::Center);
            open_btn.set_tooltip_text(Some("Open link in browser"));
            let url = item.text.trim().to_string();
            open_btn.connect_clicked(move |_| {
                let _ = std::process::Command::new("xdg-open").arg(&url).spawn();
            });
            row.append(&open_btn);
            card.append(&row);
        }
        ClipKind::Color { r, g, b, a, hex, rgb, hsl } => {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
            row.set_valign(gtk::Align::Center);

            let swatch = gtk::DrawingArea::new();
            swatch.add_css_class("color-swatch");
            swatch.set_content_width(38);
            swatch.set_content_height(38);
            let (rf, gf, bf, af) = (*r as f64 / 255.0, *g as f64 / 255.0, *b as f64 / 255.0, *a as f64 / 255.0);
            swatch.set_draw_func(move |_, cr, w, h| {
                let radius = 9.0;
                let wf = w as f64;
                let hf = h as f64;
                cr.new_sub_path();
                cr.arc(wf - radius, radius, radius, -std::f64::consts::FRAC_PI_2, 0.0);
                cr.arc(wf - radius, hf - radius, radius, 0.0, std::f64::consts::FRAC_PI_2);
                cr.arc(radius, hf - radius, radius, std::f64::consts::FRAC_PI_2, std::f64::consts::PI);
                cr.arc(radius, radius, radius, std::f64::consts::PI, 3.0 * std::f64::consts::FRAC_PI_2);
                cr.close_path();
                cr.set_source_rgba(rf, gf, bf, af);
                let _ = cr.fill();
            });
            row.append(&swatch);

            let info = gtk::Box::new(gtk::Orientation::Vertical, 4);
            let hex_lbl = gtk::Label::builder().label(hex).xalign(0.0).build();
            hex_lbl.add_css_class("clip-text");
            info.append(&hex_lbl);

            let chips = gtk::Box::new(gtk::Orientation::Horizontal, 6);
            let rgb_btn = gtk::Button::with_label(rgb);
            rgb_btn.add_css_class("color-chip");
            rgb_btn.set_tooltip_text(Some("Copy RGB value"));
            {
                let f = Rc::clone(&cb.on_copy_raw);
                let val = rgb.clone();
                rgb_btn.connect_clicked(move |_| f(val.clone()));
            }
            let hsl_btn = gtk::Button::with_label(hsl);
            hsl_btn.add_css_class("color-chip");
            hsl_btn.set_tooltip_text(Some("Copy HSL value"));
            {
                let f = Rc::clone(&cb.on_copy_raw);
                let val = hsl.clone();
                hsl_btn.connect_clicked(move |_| f(val.clone()));
            }
            chips.append(&rgb_btn);
            chips.append(&hsl_btn);
            info.append(&chips);
            row.append(&info);
            card.append(&row);
        }
        ClipKind::Image { width, height, bytes, blob_id, .. } => {
            let dim = if *width > 0 && *height > 0 {
                format!("{width} × {height} · {}", format_bytes(*bytes))
            } else {
                format_bytes(*bytes)
            };
            let wrap = gtk::Box::new(gtk::Orientation::Vertical, 0);
            wrap.add_css_class("img-thumb-wrap");
            wrap.set_overflow(gtk::Overflow::Hidden);

            let overlay = gtk::Overlay::new();
            let pic = if let Some(tex) = image_texture {
                gtk::Picture::for_paintable(tex)
            } else {
                gtk::Picture::new()
            };
            pic.set_widget_name(&format!("img-pic-{blob_id}"));
            pic.set_content_fit(gtk::ContentFit::Cover);
            pic.set_can_shrink(true);
            pic.set_size_request(-1, 74);
            overlay.set_child(Some(&pic));

            let pill = gtk::Label::new(Some(&dim));
            pill.add_css_class("img-overlay-pill");
            // A caption on a soft shade along the picture's bottom edge
            // (no box), right-aligned.
            pill.set_halign(gtk::Align::Fill);
            pill.set_xalign(1.0);
            pill.set_valign(gtk::Align::End);
            overlay.add_overlay(&pill);

            wrap.append(&overlay);
            card.append(&wrap);
        }
        ClipKind::File { paths, count } => {
            let first = paths.first().map(String::as_str).unwrap_or("");
            let p = std::path::Path::new(first);
            let name = p
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| first.to_string());
            let parent = p
                .parent()
                .map(|d| d.to_string_lossy().into_owned())
                .unwrap_or_default();
            let title = if *count > 1 {
                format!("{name}  (+{} more)", count - 1)
            } else {
                name
            };
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            row.set_valign(gtk::Align::Center);
            let ico_name = if p.is_dir() {
                "folder-symbolic"
            } else if first.ends_with(".png") || first.ends_with(".jpg") || first.ends_with(".webp") {
                "image-x-generic-symbolic"
            } else {
                "text-x-generic-symbolic"
            };
            row.append(&gtk::Image::from_icon_name(ico_name));

            let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
            col.set_hexpand(true);
            let lbl = gtk::Label::builder()
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::End)
                .build();
            lbl.set_markup(&highlight_query_pango(&title, query, is_dark));
            lbl.add_css_class("clip-text");
            col.append(&lbl);

            let path_lbl = gtk::Label::builder()
                .label(&parent)
                .xalign(0.0)
                .ellipsize(pango::EllipsizeMode::Middle)
                .build();
            path_lbl.add_css_class("clip-meta");
            col.append(&path_lbl);
            row.append(&col);
            card.append(&row);
        }
        ClipKind::Character { codepoint } => {
            let row = gtk::Box::new(gtk::Orientation::Horizontal, 12);
            row.set_valign(gtk::Align::Center);
            let glyph = gtk::Label::new(None);
            glyph.set_markup(&format!(
                "<span size='21000'>{}</span>",
                glib::markup_escape_text(&item.preview)
            ));
            row.append(&glyph);
            let cp = gtk::Label::builder().label(codepoint).xalign(0.0).build();
            cp.add_css_class("clip-meta");
            row.append(&cp);
            card.append(&row);
        }
    }

    outer.append(&card);
    outer
}

/// Renders a crisp synthetic UI/chart screenshot graphic for `--render-preview`.
pub fn sample_preview_texture() -> gdk::Texture {
    let w = 400;
    let h = 92;
    let mut rgba = vec![0u8; (w * h * 4) as usize];

    for y in 0..h {
        for x in 0..w {
            let idx = ((y * w + x) * 4) as usize;
            let fx = x as f32 / w as f32;
            let fy = y as f32 / h as f32;

            let mut r = 18.0 + fx * 10.0;
            let mut g = 24.0 + fy * 14.0;
            let mut b = 42.0 + fx * 22.0;

            if y < 22 {
                r += 8.0;
                g += 10.0;
                b += 14.0;
            }
            if y == 22 {
                r = 55.0;
                g = 68.0;
                b = 98.0;
            }

            let dot = |cx: i32, cy: i32, cr: f32, cg: f32, cb: f32, r_out: &mut f32, g_out: &mut f32, b_out: &mut f32| {
                let dx = (x - cx) as f32;
                let dy = (y - cy) as f32;
                if dx * dx + dy * dy <= 16.0 {
                    *r_out = cr;
                    *g_out = cg;
                    *b_out = cb;
                }
            };
            dot(16, 11, 248.0, 113.0, 113.0, &mut r, &mut g, &mut b);
            dot(30, 11, 250.0, 204.0, 21.0, &mut r, &mut g, &mut b);
            dot(44, 11, 74.0, 222.0, 128.0, &mut r, &mut g, &mut b);

            if y > 26 {
                let wave = 66.0 - (fx * 6.5).sin() * 14.0 - (fx * 2.2) * 18.0;
                let yf = y as f32;
                if (yf - wave).abs() < 1.6 {
                    r = 96.0;
                    g = 185.0;
                    b = 255.0;
                } else if yf > wave {
                    let depth = ((h as f32 - yf) / 50.0).clamp(0.0, 1.0);
                    r += 24.0 * depth;
                    g += 72.0 * depth;
                    b += 130.0 * depth;
                }
            }

            rgba[idx] = r.clamp(0.0, 255.0) as u8;
            rgba[idx + 1] = g.clamp(0.0, 255.0) as u8;
            rgba[idx + 2] = b.clamp(0.0, 255.0) as u8;
            rgba[idx + 3] = 255;
        }
    }

    let bytes = glib::Bytes::from_owned(rgba);
    gdk::MemoryTexture::new(w, h, gdk::MemoryFormat::R8g8b8a8, &bytes, (w * 4) as usize).upcast()
}

pub fn demo_items() -> Vec<ClipItem> {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(1_700_000_000);
    vec![
        ClipItem {
            id: 1,
            hash: "h1".into(),
            kind: ClipKind::Text { chars: 72, words: 12, lines: 1 },
            text: "Review release checklist after 14:00 and sync project docs cleanly.".into(),
            preview: "Review release checklist after 14:00 and sync project docs cleanly.".into(),
            html: None,
            mime: "text/plain".into(),
            source_app: "obsidian.desktop".into(),
            created_at: now - 40,
            used_at: now - 40,
            pinned: true,
            pin_updated_at: now.saturating_mul(1000),
            tag: Some(TagColor::Blue),
        },
        ClipItem {
            id: 2,
            hash: "h2".into(),
            kind: ClipKind::Color {
                r: 59,
                g: 130,
                b: 246,
                a: 255,
                hex: "#3B82F6".into(),
                rgb: "rgb(59, 130, 246)".into(),
                hsl: "hsl(217, 91%, 60%)".into(),
            },
            text: "#3B82F6".into(),
            preview: "#3B82F6".into(),
            html: None,
            mime: "text/plain".into(),
            source_app: "figma.desktop".into(),
            created_at: now - 180,
            used_at: now - 180,
            pinned: false,
            pin_updated_at: 0,
            tag: Some(TagColor::Purple),
        },
        ClipItem {
            id: 3,
            hash: "h3".into(),
            kind: ClipKind::Image {
                mime: "image/png".into(),
                width: 1440,
                height: 900,
                bytes: 284_120,
                blob_id: "demo".into(),
            },
            text: "Image 1440×900".into(),
            preview: "Image · 1440×900".into(),
            html: None,
            mime: "image/png".into(),
            source_app: "org.gnome.Shell".into(),
            created_at: now - 420,
            used_at: now - 420,
            pinned: false,
            pin_updated_at: 0,
            tag: None,
        },
        ClipItem {
            id: 4,
            hash: "h4".into(),
            kind: ClipKind::Code { language: "Rust".into(), lines: 3 },
            text: "pub fn compute_popup_pos(x: i32, y: i32) -> (i32, i32) {\n    // Clamp cleanly inside active monitor\n    (x.clamp(14, 1478), y.clamp(14, 518))\n}".into(),
            preview: "pub fn compute_popup_pos(x: i32, y: i32) -> (i32, i32) {\n    // Clamp cleanly inside active monitor\n    (x.clamp(14, 1478), y.clamp(14, 518))\n}".into(),
            html: None,
            mime: "text/plain".into(),
            source_app: "code.desktop".into(),
            created_at: now - 900,
            used_at: now - 900,
            pinned: false,
            pin_updated_at: 0,
            tag: Some(TagColor::Green),
        },
        ClipItem {
            id: 5,
            hash: "h5".into(),
            kind: ClipKind::Link {
                domain: "github.com".into(),
                path: "/boerdereinar/copyous".into(),
            },
            text: "https://github.com/boerdereinar/copyous".into(),
            preview: "https://github.com/boerdereinar/copyous".into(),
            html: None,
            mime: "text/plain".into(),
            source_app: "google-chrome.desktop".into(),
            created_at: now - 1600,
            used_at: now - 1600,
            pinned: false,
            pin_updated_at: 0,
            tag: None,
        },
        ClipItem {
            id: 6,
            hash: "h6".into(),
            kind: ClipKind::File {
                paths: vec!["/usr/local/share/clipv/README.md".into()],
                count: 1,
            },
            text: "file:///usr/local/share/clipv/README.md".into(),
            preview: "README.md".into(),
            html: None,
            mime: "text/uri-list".into(),
            source_app: "org.gnome.Nautilus.desktop".into(),
            created_at: now - 3600,
            used_at: now - 3600,
            pinned: false,
            pin_updated_at: 0,
            tag: None,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::format_rel_time_at;
    use gtk::glib;

    #[test]
    fn format_rel_time_includes_exact_local_time() {
        let now_dt = glib::DateTime::from_local(2026, 12, 5, 20, 53, 30.0).unwrap();
        let now = now_dt.to_unix() as u64;

        // Under 60s -> just now + HH:MM
        assert_eq!(format_rel_time_at(now - 30, now), "just now · 20:53");
        // Minutes -> Nm ago + HH:MM
        assert_eq!(format_rel_time_at(now - 5 * 60, now), "5m ago · 20:48");
        // Hours same day -> Nh ago + HH:MM
        assert_eq!(format_rel_time_at(now - 3 * 3600, now), "3h ago · 17:53");
        // Previous day -> Nd ago + date + HH:MM
        let prev = format_rel_time_at(now - 86_400, now);
        assert!(prev.starts_with("1d ago · "), "got: {prev}");
        assert!(prev.contains("20:53"), "got: {prev}");
        assert!(prev.contains('4'), "expected day 4 in {prev}");
        // Huge timestamp falls back cleanly without panicking
        assert_eq!(format_rel_time_at(u64::MAX, u64::MAX), "just now");
    }
}
