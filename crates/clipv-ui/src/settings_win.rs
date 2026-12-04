use clipv_proto::{AnchorMode, AppSettings, ThemeMode};
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub fn open_settings_window(
    app: &gtk::Application,
    current: AppSettings,
    on_save: impl Fn(AppSettings) + 'static,
    on_clear_unpinned: impl Fn() + 'static,
    on_wipe_all: impl Fn() + 'static,
) {
    let state = Rc::new(RefCell::new(current));
    let on_save = Rc::new(on_save);

    let win = gtk::Window::builder()
        .application(app)
        .title("ClipV Settings")
        .default_width(440)
        .resizable(false)
        .build();

    let root = gtk::Box::new(gtk::Orientation::Vertical, 14);
    root.set_margin_top(18);
    root.set_margin_bottom(18);
    root.set_margin_start(18);
    root.set_margin_end(18);

    let header = gtk::Label::builder()
        .label("ClipV Preferences")
        .xalign(0.0)
        .build();
    header.add_css_class("clipv-title");
    root.append(&header);

    // Theme selector
    let theme_row = row("Appearance");
    let theme_dd = gtk::DropDown::from_strings(&["Follow System", "Dark", "Light"]);
    theme_dd.set_selected(match state.borrow().theme {
        ThemeMode::System => 0,
        ThemeMode::Dark => 1,
        ThemeMode::Light => 2,
    });
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_save);
        theme_dd.connect_selected_notify(move |dd| {
            st.borrow_mut().theme = match dd.selected() {
                1 => ThemeMode::Dark,
                2 => ThemeMode::Light,
                _ => ThemeMode::System,
            };
            cb(st.borrow().clone());
        });
    }
    theme_row.append(&theme_dd);
    root.append(&theme_row);

    // Popup anchor mode
    let pos_row = row("Open position");
    let pos_dd = gtk::DropDown::from_strings(&["Smart (Caret → Cursor)", "Mouse Cursor", "Screen Center"]);
    pos_dd.set_selected(match state.borrow().anchor_mode {
        AnchorMode::Smart => 0,
        AnchorMode::Pointer => 1,
        AnchorMode::Center => 2,
    });
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_save);
        pos_dd.connect_selected_notify(move |dd| {
            st.borrow_mut().anchor_mode = match dd.selected() {
                1 => AnchorMode::Pointer,
                2 => AnchorMode::Center,
                _ => AnchorMode::Smart,
            };
            cb(st.borrow().clone());
        });
    }
    pos_row.append(&pos_dd);
    root.append(&pos_row);

    // Auto-paste toggle
    let paste_row = row("Paste immediately when item is chosen");
    let paste_sw = gtk::Switch::builder()
        .active(state.borrow().auto_paste)
        .valign(gtk::Align::Center)
        .build();
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_save);
        paste_sw.connect_state_set(move |_, active| {
            st.borrow_mut().auto_paste = active;
            cb(st.borrow().clone());
            gtk::glib::Propagation::Proceed
        });
    }
    paste_row.append(&paste_sw);
    root.append(&paste_row);

    // Frosted glass toggle
    let glass_row = row("Frosted glass background blur");
    let glass_sw = gtk::Switch::builder()
        .active(state.borrow().glass_enabled)
        .valign(gtk::Align::Center)
        .build();
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_save);
        glass_sw.connect_state_set(move |_, active| {
            st.borrow_mut().glass_enabled = active;
            cb(st.borrow().clone());
            gtk::glib::Propagation::Proceed
        });
    }
    glass_row.append(&glass_sw);
    root.append(&glass_row);

    // Panel opacity slider
    let op_row = row("Panel opacity");
    let op_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.50, 0.98, 0.02);
    op_scale.set_width_request(180);
    op_scale.set_value(state.borrow().panel_opacity);
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_save);
        op_scale.connect_value_changed(move |sc| {
            st.borrow_mut().panel_opacity = sc.value();
            cb(st.borrow().clone());
        });
    }
    op_row.append(&op_scale);
    root.append(&op_row);

    // History limit
    let limit_row = row("Max unpinned history items");
    let limit_spin = gtk::SpinButton::with_range(25.0, 1000.0, 25.0);
    limit_spin.set_value(state.borrow().max_items as f64);
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_save);
        limit_spin.connect_value_changed(move |sp| {
            st.borrow_mut().max_items = sp.value() as usize;
            cb(st.borrow().clone());
        });
    }
    limit_row.append(&limit_spin);
    root.append(&limit_row);

    // Ignored apps
    let ign_lbl = gtk::Label::builder()
        .label("Ignored apps (comma-separated, never recorded)")
        .xalign(0.0)
        .build();
    ign_lbl.add_css_class("clip-meta");
    root.append(&ign_lbl);

    let ign_entry = gtk::Entry::new();
    ign_entry.set_text(&state.borrow().ignored_apps.join(", "));
    {
        let st = Rc::clone(&state);
        let cb = Rc::clone(&on_save);
        ign_entry.connect_changed(move |e| {
            st.borrow_mut().ignored_apps = e
                .text()
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect();
            cb(st.borrow().clone());
        });
    }
    root.append(&ign_entry);

    // Data actions
    let sep = gtk::Separator::new(gtk::Orientation::Horizontal);
    root.append(&sep);

    let actions = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    let clear_btn = gtk::Button::with_label("Clear unpinned");
    clear_btn.connect_clicked(move |_| on_clear_unpinned());
    let wipe_btn = gtk::Button::with_label("Wipe all history");
    wipe_btn.add_css_class("destructive-action");
    let wipe_armed = Rc::new(RefCell::new(false));
    let on_wipe_all = Rc::new(on_wipe_all);
    wipe_btn.connect_clicked(move |b| {
        let mut armed = wipe_armed.borrow_mut();
        if !*armed {
            *armed = true;
            b.set_label("Click again to wipe all");
        } else {
            *armed = false;
            b.set_label("Wiped");
            on_wipe_all();
        }
    });
    actions.append(&clear_btn);
    actions.append(&wipe_btn);
    root.append(&actions);

    win.set_child(Some(&root));
    win.present();
}

fn row(title: &str) -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    let l = gtk::Label::builder().label(title).xalign(0.0).hexpand(true).build();
    b.append(&l);
    b
}
