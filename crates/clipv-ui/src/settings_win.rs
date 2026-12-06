use clipv_proto::{
    AnchorMode, AppSettings, PasteMode, RetentionMode, SyncRole, SyncStatusInfo, ThemeMode,
};
use gtk::glib;
use gtk::prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

pub struct SettingsCallbacks {
    pub on_back: Rc<dyn Fn()>,
    pub on_save: Rc<dyn Fn(AppSettings)>,
    pub on_clear_unpinned: Rc<dyn Fn()>,
    pub on_wipe_all: Rc<dyn Fn()>,
    pub on_toast: Rc<dyn Fn(String)>,
    pub on_get_sync_status: Rc<dyn Fn() -> Option<SyncStatusInfo>>,
    pub on_copy_pairing_code: Rc<dyn Fn() -> Result<String, String>>,
    pub on_apply_pairing_code: Rc<dyn Fn(&str) -> Result<SyncStatusInfo, String>>,
    pub on_sync_now: Rc<dyn Fn() -> Result<SyncStatusInfo, String>>,
    pub on_reset_sync_key: Rc<dyn Fn() -> Result<SyncStatusInfo, String>>,
}

pub fn build_settings_view(current: AppSettings, cb: SettingsCallbacks) -> gtk::Box {
    let state = Rc::new(RefCell::new(current));

    let root = gtk::Box::new(gtk::Orientation::Vertical, 8);
    root.set_vexpand(true);

    // Top bar: Ghost Back + Settings title
    let top = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    top.set_valign(gtk::Align::Center);

    let back_btn = gtk::Button::from_icon_name("go-previous-symbolic");
    back_btn.add_css_class("icon-btn");
    back_btn.set_tooltip_text(Some("Back to clipboard (Esc)"));
    {
        let f = Rc::clone(&cb.on_back);
        back_btn.connect_clicked(move |_| f());
    }
    top.append(&back_btn);

    let title_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    title_col.set_hexpand(true);
    let title = gtk::Label::builder().label("Settings").xalign(0.0).build();
    title.add_css_class("clipv-title");
    let sub = gtk::Label::builder()
        .label("Saved automatically · Encrypted locally")
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    sub.add_css_class("clipv-subtitle");
    title_col.append(&title);
    title_col.append(&sub);
    top.append(&title_col);
    root.append(&top);

    // Scrollable grouped preference cards
    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();

    scroller.add_css_class("gutter-scroll");
    let body = gtk::Box::new(gtk::Orientation::Vertical, 6);
    body.set_margin_bottom(4);
    body.set_margin_end(10);

    // ==================== APPEARANCE ====================
    body.append(&eyebrow("APPEARANCE"));
    let app_group = pref_group();

    // Row 1: Theme segmented pill (Auto | Dark | Light)
    let theme_row = pref_row("Theme", Some("Matches GNOME by default"), false);
    let theme_seg = segmented(
        &["Auto", "Dark", "Light"],
        match state.borrow().theme {
            ThemeMode::System => 0,
            ThemeMode::Dark => 1,
            ThemeMode::Light => 2,
        },
        {
            let st = Rc::clone(&state);
            let save = Rc::clone(&cb.on_save);
            move |idx| {
                st.borrow_mut().theme = match idx {
                    1 => ThemeMode::Dark,
                    2 => ThemeMode::Light,
                    _ => ThemeMode::System,
                };
                save(st.borrow().clone());
            }
        },
    );
    theme_row.append(&theme_seg);
    app_group.append(&theme_row);

    // Row 2: Frosted glass switch
    let glass_row = pref_row("Frosted glass", Some("Blur desktop behind card"), true);
    let glass_sw = gtk::Switch::builder()
        .active(state.borrow().glass_enabled)
        .valign(gtk::Align::Center)
        .build();
    glass_sw.add_css_class("clipv-switch");
    {
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        glass_sw.connect_state_set(move |_, active| {
            st.borrow_mut().glass_enabled = active;
            save(st.borrow().clone());
            gtk::glib::Propagation::Proceed
        });
    }
    glass_row.append(&glass_sw);
    app_group.append(&glass_row);

    // Row 3: Panel opacity slider + % pill
    let op_row = pref_row("Panel opacity", None, true);
    let op_pct = gtk::Label::new(Some(&format!("{}%", (state.borrow().panel_opacity * 100.0).round() as i32)));
    op_pct.add_css_class("value-pill");
    op_pct.set_valign(gtk::Align::Center);
    let op_scale = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.50, 0.98, 0.02);
    op_scale.add_css_class("clipv-scale");
    op_scale.set_width_request(132);
    op_scale.set_valign(gtk::Align::Center);
    op_scale.set_value(state.borrow().panel_opacity);
    {
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        let pct_lbl = op_pct.clone();
        op_scale.connect_value_changed(move |sc| {
            let v = sc.value();
            pct_lbl.set_text(&format!("{}%", (v * 100.0).round() as i32));
            st.borrow_mut().panel_opacity = v;
            save(st.borrow().clone());
        });
    }
    op_row.append(&op_scale);
    op_row.append(&op_pct);
    app_group.append(&op_row);

    body.append(&app_group);

    // ==================== BEHAVIOR ====================
    body.append(&eyebrow("BEHAVIOR"));
    let beh_group = pref_group();

    let pos_row = pref_row("Open at", Some("Where Win + V pops up"), false);
    let pos_seg = segmented(
        &["Smart", "Cursor", "Center"],
        match state.borrow().anchor_mode {
            AnchorMode::Smart => 0,
            AnchorMode::Pointer => 1,
            AnchorMode::Center => 2,
        },
        {
            let st = Rc::clone(&state);
            let save = Rc::clone(&cb.on_save);
            move |idx| {
                st.borrow_mut().anchor_mode = match idx {
                    1 => AnchorMode::Pointer,
                    2 => AnchorMode::Center,
                    _ => AnchorMode::Smart,
                };
                save(st.borrow().clone());
            }
        },
    );
    pos_row.append(&pos_seg);
    beh_group.append(&pos_row);

    let paste_row = pref_row(
        "Paste on select",
        Some("Smart pastes in text boxes & terminals; otherwise copies"),
        true,
    );
    let paste_seg = segmented(
        &["Smart", "Always", "Copy"],
        match state.borrow().paste_mode {
            PasteMode::Smart => 0,
            PasteMode::Always => 1,
            PasteMode::CopyOnly => 2,
        },
        {
            let st = Rc::clone(&state);
            let save = Rc::clone(&cb.on_save);
            move |idx| {
                st.borrow_mut().paste_mode = match idx {
                    1 => PasteMode::Always,
                    2 => PasteMode::CopyOnly,
                    _ => PasteMode::Smart,
                };
                save(st.borrow().clone());
            }
        },
    );
    paste_row.append(&paste_seg);
    beh_group.append(&paste_row);

    let pin_top_row = pref_row(
        "Pin items to top",
        Some("Keep pinned clips at the top of All instead of only in Pinned"),
        true,
    );
    let pin_top_sw = gtk::Switch::builder()
        .active(state.borrow().pin_to_top)
        .valign(gtk::Align::Center)
        .build();
    pin_top_sw.add_css_class("clipv-switch");
    {
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        pin_top_sw.connect_state_set(move |_, active| {
            st.borrow_mut().pin_to_top = active;
            save(st.borrow().clone());
            gtk::glib::Propagation::Proceed
        });
    }
    pin_top_row.append(&pin_top_sw);
    beh_group.append(&pin_top_row);

    let ret_block = gtk::Box::new(gtk::Orientation::Vertical, 6);
    ret_block.add_css_class("pref-row");
    ret_block.add_css_class("pref-row-sep");

    let ret_top = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    ret_top.set_valign(gtk::Align::Center);
    let ret_col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    ret_col.set_hexpand(true);
    ret_col.set_valign(gtk::Align::Center);
    let ret_t = gtk::Label::builder()
        .label("Keep history")
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    ret_t.add_css_class("pref-row-title");
    let ret_sub = gtk::Label::builder()
        .label("Pinned items are always kept")
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    ret_sub.add_css_class("pref-row-sub");
    ret_col.append(&ret_t);
    ret_col.append(&ret_sub);
    ret_top.append(&ret_col);

    let ages: [u32; 5] = [7, 14, 30, 60, 90];
    let cur_age = state.borrow().max_age_days;
    let age_idx = ages
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| v.abs_diff(cur_age))
        .map(|(i, _)| i)
        .unwrap_or(2);
    let age_seg = segmented(&["7d", "14d", "30d", "60d", "90d"], age_idx, {
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        move |idx| {
            st.borrow_mut().max_age_days = ages[idx];
            save(st.borrow().clone());
        }
    });
    make_bar_even(&age_seg);

    let limits = [100usize, 250, 500, 1000];
    let cur_lim = state.borrow().max_items;
    let lim_idx = limits
        .iter()
        .enumerate()
        .min_by_key(|(_, v)| v.abs_diff(cur_lim))
        .map(|(i, _)| i)
        .unwrap_or(1);
    let lim_seg = segmented(&["100", "250", "500", "1000"], lim_idx, {
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        move |idx| {
            st.borrow_mut().max_items = limits[idx];
            save(st.borrow().clone());
        }
    });
    make_bar_even(&lim_seg);

    let is_age = state.borrow().retention_mode == RetentionMode::Age;
    age_seg.set_visible(is_age);
    lim_seg.set_visible(!is_age);

    let mode_seg = segmented(
        &["By age", "By count"],
        if is_age { 0 } else { 1 },
        {
            let st = Rc::clone(&state);
            let save = Rc::clone(&cb.on_save);
            let age_w = age_seg.clone();
            let lim_w = lim_seg.clone();
            move |idx| {
                let use_age = idx == 0;
                st.borrow_mut().retention_mode = if use_age {
                    RetentionMode::Age
                } else {
                    RetentionMode::Count
                };
                age_w.set_visible(use_age);
                lim_w.set_visible(!use_age);
                save(st.borrow().clone());
            }
        },
    );
    ret_top.append(&mode_seg);

    ret_block.append(&ret_top);
    ret_block.append(&age_seg);
    ret_block.append(&lim_seg);
    beh_group.append(&ret_block);

    body.append(&beh_group);

    // ==================== PRIVACY ====================
    body.append(&eyebrow("PRIVACY"));
    let priv_group = pref_group();

    let pause_row = pref_row("Pause clipboard capture", Some("Temporarily stop recording new copies"), false);
    let pause_sw = gtk::Switch::builder()
        .active(state.borrow().paused)
        .valign(gtk::Align::Center)
        .build();
    pause_sw.add_css_class("clipv-switch");
    {
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        pause_sw.connect_state_set(move |_, active| {
            st.borrow_mut().paused = active;
            save(st.borrow().clone());
            gtk::glib::Propagation::Proceed
        });
    }
    pause_row.append(&pause_sw);
    priv_group.append(&pause_row);

    let priv_inner = gtk::Box::new(gtk::Orientation::Vertical, 8);
    priv_inner.add_css_class("pref-row");
    priv_inner.add_css_class("pref-row-sep");

    let ign_title = gtk::Label::builder()
        .label("Ignored apps")
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    ign_title.add_css_class("pref-row-title");
    let ign_sub = gtk::Label::builder()
        .label("Copies from these password & secret apps are never recorded")
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    ign_sub.add_css_class("pref-row-sub");
    priv_inner.append(&ign_title);
    priv_inner.append(&ign_sub);

    let chips_flow = gtk::FlowBox::builder()
        .selection_mode(gtk::SelectionMode::None)
        .row_spacing(5)
        .column_spacing(5)
        .build();

    let rebuild_chips: Rc<dyn Fn()> = {
        let flow = chips_flow.clone();
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        Rc::new(move || {
            rebuild_app_chips(&flow, &st, &save);
        })
    };
    rebuild_chips();
    priv_inner.append(&chips_flow);

    let add_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let add_entry = gtk::Entry::builder()
        .placeholder_text("Add app name to ignore…")
        .width_chars(8)
        .hexpand(true)
        .build();
    add_entry.add_css_class("app-add-entry");
    let add_btn = gtk::Button::with_label("Add");
    add_btn.add_css_class("secondary-pill");

    let do_add = {
        let entry = add_entry.clone();
        let st = Rc::clone(&state);
        let save = Rc::clone(&cb.on_save);
        let flow = chips_flow.clone();
        Rc::new(move || {
            let val = entry.text().trim().to_ascii_lowercase();
            if val.is_empty() {
                return;
            }
            {
                let mut s = st.borrow_mut();
                if !s.ignored_apps.iter().any(|a| a.eq_ignore_ascii_case(&val)) {
                    s.ignored_apps.push(val);
                    save(s.clone());
                }
            }
            entry.set_text("");
            rebuild_app_chips(&flow, &st, &save);
        })
    };
    {
        let f = Rc::clone(&do_add);
        add_btn.connect_clicked(move |_| f());
    }
    {
        let f = Rc::clone(&do_add);
        add_entry.connect_activate(move |_| f());
    }
    add_row.append(&add_entry);
    add_row.append(&add_btn);
    priv_inner.append(&add_row);

    priv_group.append(&priv_inner);
    body.append(&priv_group);

    // ==================== PINNED SYNC ====================
    body.append(&eyebrow("PINNED SYNC"));
    let sync_group = pref_group();

    let role_row = pref_row(
        "Sync pinned clips",
        Some("Encrypted over Tailscale · pinned only"),
        false,
    );

    let hub_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    hub_box.add_css_class("pref-row");
    hub_box.add_css_class("pref-row-sep");

    let hub_status_lbl = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    hub_status_lbl.add_css_class("pref-row-sub");
    hub_box.append(&hub_status_lbl);

    let hub_btns = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let copy_code_btn = gtk::Button::with_label("Copy pairing code");
    copy_code_btn.add_css_class("secondary-pill");
    copy_code_btn.set_hexpand(true);
    let reset_key_btn = gtk::Button::with_label("New key");
    reset_key_btn.add_css_class("secondary-pill");
    hub_btns.append(&copy_code_btn);
    hub_btns.append(&reset_key_btn);
    hub_box.append(&hub_btns);

    let client_box = gtk::Box::new(gtk::Orientation::Vertical, 8);
    client_box.add_css_class("pref-row");
    client_box.add_css_class("pref-row-sep");

    let client_status_lbl = gtk::Label::builder()
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    client_status_lbl.add_css_class("pref-row-sub");
    client_box.append(&client_status_lbl);

    let pair_row = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    let code_entry = gtk::Entry::builder()
        .placeholder_text("Paste pairing code from Hub…")
        .width_chars(8)
        .hexpand(true)
        .build();
    code_entry.add_css_class("app-add-entry");
    let link_btn = gtk::Button::with_label("Link");
    link_btn.add_css_class("secondary-pill");
    pair_row.append(&code_entry);
    pair_row.append(&link_btn);
    client_box.append(&pair_row);

    let sync_now_btn = gtk::Button::with_label("Sync now");
    sync_now_btn.add_css_class("secondary-pill");
    sync_now_btn.set_halign(gtk::Align::Start);
    client_box.append(&sync_now_btn);

    let update_sync_panel: Rc<dyn Fn(Option<SyncStatusInfo>)> = {
        let st = Rc::clone(&state);
        let hub_w = hub_box.clone();
        let cli_w = client_box.clone();
        let hub_lbl = hub_status_lbl.clone();
        let cli_lbl = client_status_lbl.clone();
        let get_st = Rc::clone(&cb.on_get_sync_status);
        Rc::new(move |explicit| {
            let role = st.borrow().sync_role;
            hub_w.set_visible(role == SyncRole::Hub);
            cli_w.set_visible(role == SyncRole::Client);
            let info = explicit.or_else(|| get_st());
            if role == SyncRole::Hub {
                let text = info
                    .as_ref()
                    .map(|s| format_sync_summary(s, true))
                    .unwrap_or_else(|| "Hub ready — click Copy pairing code to link another PC".into());
                hub_lbl.set_text(&text);
            } else if role == SyncRole::Client {
                let text = info
                    .as_ref()
                    .map(|s| format_sync_summary(s, false))
                    .unwrap_or_else(|| "Paste the pairing code from your Hub PC to link".into());
                cli_lbl.set_text(&text);
            }
        })
    };

    let role_seg = segmented(
        &["Off", "Hub", "Connect"],
        match state.borrow().sync_role {
            SyncRole::Off => 0,
            SyncRole::Hub => 1,
            SyncRole::Client => 2,
        },
        {
            let st = Rc::clone(&state);
            let save = Rc::clone(&cb.on_save);
            let refresh = Rc::clone(&update_sync_panel);
            move |idx| {
                st.borrow_mut().sync_role = match idx {
                    1 => SyncRole::Hub,
                    2 => SyncRole::Client,
                    _ => SyncRole::Off,
                };
                save(st.borrow().clone());
                refresh(None);
            }
        },
    );
    role_row.append(&role_seg);
    sync_group.append(&role_row);
    sync_group.append(&hub_box);
    sync_group.append(&client_box);
    body.append(&sync_group);

    update_sync_panel(None);

    {
        let copy_cb = Rc::clone(&cb.on_copy_pairing_code);
        let toast = Rc::clone(&cb.on_toast);
        let st = Rc::clone(&state);
        let refresh = Rc::clone(&update_sync_panel);
        copy_code_btn.connect_clicked(move |_| match copy_cb() {
            Ok(msg) => {
                st.borrow_mut().sync_role = SyncRole::Hub;
                toast(msg);
                refresh(None);
            }
            Err(e) => toast(e),
        });
    }
    {
        let reset_cb = Rc::clone(&cb.on_reset_sync_key);
        let toast = Rc::clone(&cb.on_toast);
        let refresh = Rc::clone(&update_sync_panel);
        confirm_on_second_click(&reset_key_btn, "New key", "Replace key?", move || {
            match reset_cb() {
                Ok(info) => {
                    toast("Created new Sync Key — re-pair connected devices".into());
                    refresh(Some(info));
                }
                Err(e) => toast(e),
            }
        });
    }
    {
        let entry = code_entry.clone();
        let apply_cb = Rc::clone(&cb.on_apply_pairing_code);
        let toast = Rc::clone(&cb.on_toast);
        let st = Rc::clone(&state);
        let refresh = Rc::clone(&update_sync_panel);
        let do_link: Rc<dyn Fn()> = Rc::new(move || {
            let txt = entry.text().to_string();
            match apply_cb(&txt) {
                Ok(info) => {
                    entry.set_text("");
                    st.borrow_mut().sync_role = info.role;
                    st.borrow_mut().sync_hub_addr = info.hub_addr.clone();
                    if let Some(err) = &info.last_error {
                        toast(format!("Paired ({err})"));
                    } else {
                        toast("Linked & synced pinned clips".into());
                    }
                    refresh(Some(info));
                }
                Err(e) => toast(e),
            }
        });
        let f1 = Rc::clone(&do_link);
        link_btn.connect_clicked(move |_| f1());
        let f2 = Rc::clone(&do_link);
        code_entry.connect_activate(move |_| f2());
    }
    {
        let sync_cb = Rc::clone(&cb.on_sync_now);
        let toast = Rc::clone(&cb.on_toast);
        let refresh = Rc::clone(&update_sync_panel);
        sync_now_btn.connect_clicked(move |_| match sync_cb() {
            Ok(info) => {
                if let Some(err) = &info.last_error {
                    toast(err.clone());
                } else {
                    toast("Pinned clips in sync".into());
                }
                refresh(Some(info));
            }
            Err(e) => toast(e),
        });
    }

    // ==================== DATA ====================
    body.append(&eyebrow("DATA"));
    let data_group = pref_group();
    let data_row = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    data_row.add_css_class("pref-row");

    let clear_btn = gtk::Button::with_label("Clear unpinned");
    clear_btn.add_css_class("secondary-pill");
    clear_btn.set_hexpand(true);
    {
        let clr = Rc::clone(&cb.on_clear_unpinned);
        let toast = Rc::clone(&cb.on_toast);
        confirm_on_second_click(&clear_btn, "Clear unpinned", "Confirm clear?", move || {
            clr();
            toast("Cleared unpinned clips".into());
        });
    }

    let wipe_btn = gtk::Button::with_label("Wipe all history");
    wipe_btn.add_css_class("danger-pill");
    wipe_btn.set_hexpand(true);
    {
        let wipe = Rc::clone(&cb.on_wipe_all);
        let toast = Rc::clone(&cb.on_toast);
        confirm_on_second_click(&wipe_btn, "Wipe all history", "Confirm wipe all?", move || {
            wipe();
            toast("Wiped all history".into());
        });
    }

    data_row.append(&clear_btn);
    data_row.append(&wipe_btn);
    data_group.append(&data_row);
    body.append(&data_group);

    scroller.set_child(Some(&body));
    root.append(&scroller);
    root
}

/// Destructive buttons ask once more: the first click arms the button, a
/// second click within a few seconds runs `action`, otherwise it calms down.
fn confirm_on_second_click(
    btn: &gtk::Button,
    idle_label: &'static str,
    confirm_label: &'static str,
    action: impl Fn() + 'static,
) {
    let disarm_timer: Rc<RefCell<Option<glib::SourceId>>> = Rc::new(RefCell::new(None));
    btn.connect_clicked(move |b| {
        if let Some(id) = disarm_timer.borrow_mut().take() {
            id.remove();
        }
        if b.has_css_class("armed") {
            b.remove_css_class("armed");
            b.set_label(idle_label);
            action();
            return;
        }
        b.add_css_class("armed");
        b.set_label(confirm_label);
        let weak = b.downgrade();
        let timer = Rc::clone(&disarm_timer);
        let id = glib::timeout_add_local_once(std::time::Duration::from_secs(4), move || {
            *timer.borrow_mut() = None;
            if let Some(b) = weak.upgrade() {
                b.remove_css_class("armed");
                b.set_label(idle_label);
            }
        });
        *disarm_timer.borrow_mut() = Some(id);
    });
}

fn rebuild_app_chips(
    flow: &gtk::FlowBox,
    state: &Rc<RefCell<AppSettings>>,
    save: &Rc<dyn Fn(AppSettings)>,
) {
    while let Some(ch) = flow.first_child() {
        flow.remove(&ch);
    }
    let apps = state.borrow().ignored_apps.clone();
    for app in apps {
        let chip = gtk::Box::new(gtk::Orientation::Horizontal, 3);
        chip.add_css_class("app-chip");

        let lbl = gtk::Label::new(Some(&pretty_app_name(&app)));
        let del = gtk::Button::with_label("×");
        del.add_css_class("app-chip-del");
        del.set_tooltip_text(Some("Stop ignoring this app"));

        let st = Rc::clone(state);
        let sv = Rc::clone(save);
        let fl = flow.clone();
        let target = app.clone();
        del.connect_clicked(move |_| {
            {
                let mut s = st.borrow_mut();
                s.ignored_apps.retain(|a| a != &target);
                sv(s.clone());
            }
            rebuild_app_chips(&fl, &st, &sv);
        });

        chip.append(&lbl);
        chip.append(&del);
        flow.insert(&chip, -1);
    }
}

fn pretty_app_name(raw: &str) -> String {
    match raw.to_ascii_lowercase().as_str() {
        "bitwarden" => "Bitwarden".into(),
        "keepassxc" => "KeePassXC".into(),
        "1password" => "1Password".into(),
        "seahorse" => "Seahorse".into(),
        "enpass" => "Enpass".into(),
        "dashlane" => "Dashlane".into(),
        "proton-pass" | "protonpass" => "Proton Pass".into(),
        "vaultwarden" => "Vaultwarden".into(),
        other => other.to_string(),
    }
}

fn eyebrow(text: &str) -> gtk::Label {
    let l = gtk::Label::builder().label(text).xalign(0.0).build();
    l.add_css_class("pref-eyebrow");
    l
}

fn pref_group() -> gtk::Box {
    let b = gtk::Box::new(gtk::Orientation::Vertical, 0);
    b.add_css_class("pref-group");
    b
}

fn pref_row(title: &str, subtitle: Option<&str>, sep: bool) -> gtk::Box {
    let row = gtk::Box::new(gtk::Orientation::Horizontal, 10);
    row.add_css_class("pref-row");
    if sep {
        row.add_css_class("pref-row-sep");
    }
    row.set_valign(gtk::Align::Center);

    let col = gtk::Box::new(gtk::Orientation::Vertical, 1);
    col.set_hexpand(true);
    col.set_valign(gtk::Align::Center);

    let t = gtk::Label::builder()
        .label(title)
        .xalign(0.0)
        .wrap(true)
        .wrap_mode(gtk::pango::WrapMode::WordChar)
        .build();
    t.add_css_class("pref-row-title");
    col.append(&t);

    if let Some(sub) = subtitle {
        let s = gtk::Label::builder()
            .label(sub)
            .xalign(0.0)
            .wrap(true)
            .wrap_mode(gtk::pango::WrapMode::WordChar)
            .build();
        s.add_css_class("pref-row-sub");
        col.append(&s);
    }

    row.append(&col);
    row
}

fn segmented(labels: &[&str], active_idx: usize, on_pick: impl Fn(usize) + 'static) -> gtk::Box {
    let group = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    group.add_css_class("seg-group");
    group.set_valign(gtk::Align::Center);

    let cb = Rc::new(on_pick);

    for (idx, label) in labels.iter().enumerate() {
        let btn = gtk::Button::with_label(label);
        btn.add_css_class("seg-btn");
        if idx == active_idx {
            btn.add_css_class("active");
        }
        let f = Rc::clone(&cb);
        // Siblings are found through the parent, so buttons never hold strong
        // references to each other (which would keep closed settings alive).
        btn.connect_clicked(move |clicked| {
            let mut sibling = clicked.parent().and_then(|p| p.first_child());
            while let Some(w) = sibling {
                if &w == clicked.upcast_ref::<gtk::Widget>() {
                    w.add_css_class("active");
                } else {
                    w.remove_css_class("active");
                }
                sibling = w.next_sibling();
            }
            f(idx);
        });
        group.append(&btn);
    }

    group
}

fn make_bar_even(bar: &gtk::Box) {
    bar.set_hexpand(true);
    bar.set_homogeneous(true);
    let mut child = bar.first_child();
    while let Some(c) = child {
        c.set_hexpand(true);
        child = c.next_sibling();
    }
}

fn format_sync_summary(st: &SyncStatusInfo, is_hub: bool) -> String {
    let pins = format!("{} pinned", st.pinned_count);
    if let Some(err) = &st.last_error {
        return format!("{err} · {pins}");
    }
    let last = st
        .last_sync_at
        .map(format_sync_age)
        .unwrap_or_else(|| "never".into());
    if is_hub {
        if st.listen_addr.is_some() {
            if st.last_sync_at.is_some() {
                format!("Listening over Tailscale · synced {last} · {pins}")
            } else {
                format!("Listening over Tailscale · {pins}")
            }
        } else {
            format!("Starting Tailscale listener… · {pins}")
        }
    } else if !st.paired {
        format!("Not linked yet — paste pairing code from Hub · {pins}")
    } else if st.last_sync_at.is_some() {
        format!("Linked · synced {last} · {pins}")
    } else {
        format!("Linked · waiting for sync · {pins}")
    }
}

fn format_sync_age(ts: u64) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(ts);
    let diff = now.saturating_sub(ts);
    if diff < 60 {
        "just now".into()
    } else if diff < 3600 {
        format!("{}m ago", diff / 60)
    } else if diff < 86400 {
        format!("{}h ago", diff / 3600)
    } else {
        format!("{}d ago", diff / 86400)
    }
}
