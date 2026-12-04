use crate::cards::{format_bytes, format_rel_time};
use clipv_proto::transform::TextTransform;
use clipv_proto::{ClipId, ClipItem, ClipKind};
use gtk::prelude::*;
use gtk::{gdk, glib};
use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

pub struct EditorCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_paste_text: Rc<dyn Fn(ClipId, String, bool)>,
    pub on_save_text: Rc<dyn Fn(ClipId, String)>,
    pub on_paste_image: Rc<dyn Fn(ClipId)>,
    pub on_toast: Rc<dyn Fn(String)>,
}

pub fn build_editor_view(
    item: &ClipItem,
    image_path: Option<&str>,
    image_tex: Option<&gdk::Texture>,
    cb: &EditorCallbacks,
) -> gtk::Box {
    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    root.set_vexpand(true);

    // Top bar: Back + Type + Stats
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    top.set_valign(gtk::Align::Center);

    let back_btn = gtk::Button::from_icon_name("go-previous-symbolic");
    back_btn.add_css_class("icon-btn");
    back_btn.set_tooltip_text(Some("Back to list (Esc)"));
    {
        let f = Rc::clone(&cb.on_back);
        back_btn.connect_clicked(move |_| f());
    }
    top.append(&back_btn);

    let kind_name = match &item.kind {
        ClipKind::Text { .. } => "Text",
        ClipKind::Code { language, .. } => language.as_str(),
        ClipKind::Link { .. } => "Link",
        ClipKind::Color { .. } => "Color",
        ClipKind::Image { .. } => "Image",
        ClipKind::File { .. } => "Files",
        ClipKind::Character { .. } => "Glyph",
    };
    let title = gtk::Label::builder()
        .label(&format!("Inspect & Edit · {kind_name}"))
        .xalign(0.0)
        .hexpand(true)
        .build();
    title.add_css_class("clipv-title");
    top.append(&title);

    let time_lbl = gtk::Label::new(Some(&format_rel_time(item.used_at)));
    time_lbl.add_css_class("clip-meta");
    top.append(&time_lbl);
    root.append(&top);

    let id = item.id;
    match &item.kind {
        ClipKind::Image { width, height, bytes, .. } => {
            if let Some(tex) = image_tex {
                let wrap = gtk::Box::new(gtk::Orientation::Vertical, 0);
                wrap.add_css_class("img-thumb-wrap");
                wrap.set_overflow(gtk::Overflow::Hidden);
                wrap.set_vexpand(true);
                let pic = gtk::Picture::for_paintable(tex);
                pic.set_content_fit(gtk::ContentFit::Contain);
                pic.set_can_shrink(true);
                pic.set_vexpand(true);
                wrap.append(&pic);
                root.append(&wrap);
            }

            let info = gtk::Label::builder()
                .label(&format!("{width} × {height} px · {}", format_bytes(*bytes)))
                .xalign(0.0)
                .build();
            info.add_css_class("clip-meta");
            root.append(&info);

            let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            actions.set_halign(gtk::Align::End);

            if let Some(src_path) = image_path.map(str::to_string) {
                let save_btn = gtk::Button::new();
                let box_in = gtk::Box::new(gtk::Orientation::Horizontal, 6);
                box_in.append(&gtk::Image::from_icon_name("document-save-symbolic"));
                box_in.append(&gtk::Label::new(Some("Save to Pictures")));
                save_btn.set_child(Some(&box_in));
                save_btn.add_css_class("filter-pill");
                let toast = Rc::clone(&cb.on_toast);
                save_btn.connect_clicked(move |_| {
                    match save_to_pictures(&src_path) {
                        Ok(dest) => toast(format!("Saved {}", dest.file_name().unwrap_or_default().to_string_lossy())),
                        Err(e) => toast(format!("Save failed: {e}")),
                    }
                });
                actions.append(&save_btn);
            }

            let paste_btn = gtk::Button::with_label("Paste image");
            paste_btn.add_css_class("primary-pill");
            {
                let f = Rc::clone(&cb.on_paste_image);
                paste_btn.connect_clicked(move |_| f(id));
            }
            actions.append(&paste_btn);
            root.append(&actions);
        }
        _ => {
            let stats_lbl = gtk::Label::builder().xalign(0.0).build();
            stats_lbl.add_css_class("clip-meta");

            let buf = gtk::TextBuffer::new(None);
            buf.set_text(&item.text);
            update_stats(&stats_lbl, &item.text);

            {
                let st = stats_lbl.clone();
                buf.connect_changed(move |b| {
                    let s = b.text(&b.start_iter(), &b.end_iter(), false);
                    update_stats(&st, &s);
                });
            }

            let tv = gtk::TextView::with_buffer(&buf);
            tv.set_wrap_mode(gtk::WrapMode::WordChar);
            tv.add_css_class("editor-view");
            if matches!(item.kind, ClipKind::Code { .. } | ClipKind::Color { .. }) {
                tv.set_monospace(true);
            }
            let scroll = gtk::ScrolledWindow::builder()
                .vexpand(true)
                .hscrollbar_policy(gtk::PolicyType::Automatic)
                .vscrollbar_policy(gtk::PolicyType::Automatic)
                .build();
            scroll.add_css_class("editor-scroll");
            scroll.set_child(Some(&tv));
            root.append(&scroll);
            root.append(&stats_lbl);

            // Transform pills row
            let t_scroll = gtk::ScrolledWindow::builder()
                .hscrollbar_policy(gtk::PolicyType::Automatic)
                .vscrollbar_policy(gtk::PolicyType::Never)
                .build();
            let t_row = gtk::Box::new(gtk::Orientation::Horizontal, 5);
            let mut transforms = vec![
                TextTransform::TrimWhitespace,
                TextTransform::SingleLine,
                TextTransform::Lowercase,
                TextTransform::Uppercase,
                TextTransform::TitleCase,
            ];
            if matches!(item.kind, ClipKind::Link { .. }) || item.text.trim_start().starts_with("http") {
                transforms.insert(0, TextTransform::StripUrlTracking);
            }
            if TextTransform::FormatJson.apply(&item.text).is_some() {
                transforms.insert(0, TextTransform::FormatJson);
            }

            for tr in transforms {
                let b = gtk::Button::with_label(tr.label());
                b.add_css_class("filter-pill");
                let buf_ref = buf.clone();
                let toast = Rc::clone(&cb.on_toast);
                b.connect_clicked(move |_| {
                    let cur = buf_ref.text(&buf_ref.start_iter(), &buf_ref.end_iter(), false);
                    if let Some(next) = tr.apply(&cur) {
                        buf_ref.set_text(&next);
                    } else {
                        toast(format!("{} did not apply", tr.label()));
                    }
                });
                t_row.append(&b);
            }
            t_scroll.set_child(Some(&t_row));
            root.append(&t_scroll);

            // Bottom action buttons
            let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
            actions.set_halign(gtk::Align::End);

            let save_btn = gtk::Button::with_label("Save");
            save_btn.add_css_class("filter-pill");
            {
                let f = Rc::clone(&cb.on_save_text);
                let b = buf.clone();
                save_btn.connect_clicked(move |_| {
                    let txt = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
                    f(id, txt);
                });
            }

            let paste_btn = gtk::Button::with_label("Paste edited");
            paste_btn.add_css_class("primary-pill");
            {
                let f = Rc::clone(&cb.on_paste_text);
                let b = buf.clone();
                paste_btn.connect_clicked(move |_| {
                    let txt = b.text(&b.start_iter(), &b.end_iter(), false).to_string();
                    f(id, txt, true);
                });
            }

            actions.append(&save_btn);
            actions.append(&paste_btn);
            root.append(&actions);
        }
    }

    root
}

fn update_stats(lbl: &gtk::Label, text: &str) {
    let chars = text.chars().count();
    let words = text.split_whitespace().count();
    let lines = text.lines().count().max(1);
    lbl.set_text(&format!("{chars} chars · {words} words · {lines} lines"));
}

fn save_to_pictures(src: &str) -> std::io::Result<std::path::PathBuf> {
    let pics = glib::user_special_dir(glib::UserDirectory::Pictures)
        .unwrap_or_else(|| {
            let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
            std::path::PathBuf::from(home).join("Pictures")
        });
    std::fs::create_dir_all(&pics)?;
    let ext = std::path::Path::new(src)
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("png");
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let dest = pics.join(format!("ClipV-{ts}.{ext}"));
    std::fs::copy(src, &dest)?;
    Ok(dest)
}
