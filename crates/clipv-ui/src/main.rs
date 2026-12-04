mod cards;
mod settings_win;
mod shell;
mod theme;

use cards::{CardCallbacks, build_card, demo_items, sample_preview_texture};
use clipv_proto::geometry::compute_popup_pos;
use clipv_proto::ipc::{Client, Reply, Request};
use clipv_proto::{
    AnchorPos, AnchorSource, AppSettings, ClipId, ClipItem, ClipKind, FilterKind, TagColor,
};
use gtk::prelude::*;
use gtk::{gdk, gio, glib, gsk};
use shell::{GlassTracker, ShellBridge};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::time::Duration;
use theme::{PANEL_H, PANEL_RADIUS, PANEL_W, apply_theme_classes, dynamic_css, load_css, resolve_is_dark};

const APP_ID: &str = "local.clipv.ui";
const MARGIN: i32 = 14;

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    if let Some(pos) = args.iter().position(|a| a == "--render-preview") {
        let out_path = args.get(pos + 1).expect("usage: --render-preview <png-path> [--dark|--light]").clone();
        let is_dark = !args.iter().any(|a| a == "--light");
        return render_preview_png(&out_path, is_dark);
    }

    let background = args.iter().any(|a| a == "--background");
    let open_settings = args.iter().any(|a| a == "--settings");

    if !background && !open_settings && activate_running(APP_ID) {
        return glib::ExitCode::SUCCESS;
    }

    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_COMMAND_LINE)
        .build();

    let state: Rc<RefCell<Option<Rc<ClipVApp>>>> = Rc::new(RefCell::new(None));
    let state_startup = Rc::clone(&state);
    app.connect_startup(move |app| {
        if let Some(s) = gtk::Settings::default() {
            s.set_gtk_error_bell(false);
        }
        let ui = ClipVApp::new(app);
        *state_startup.borrow_mut() = Some(ui);
        std::mem::forget(app.hold());
    });

    let state_act = Rc::clone(&state);
    app.connect_activate(move |_| {
        if let Some(ui) = state_act.borrow().as_ref() {
            ui.toggle();
        }
    });

    let state_cmd = Rc::clone(&state);
    app.connect_command_line(move |app, cmd| {
        let args: Vec<String> = cmd
            .arguments()
            .into_iter()
            .skip(1)
            .map(|s| s.to_string_lossy().into_owned())
            .collect();
        if args.iter().any(|a| a == "--settings") {
            if let Some(ui) = state_cmd.borrow().as_ref() {
                ui.open_settings();
            }
        } else if !args.iter().any(|a| a == "--background") {
            app.activate();
        }
        glib::ExitCode::SUCCESS
    });

    app.run()
}

fn activate_running(app_id: &str) -> bool {
    let Ok(bus) = gio::bus_get_sync(gio::BusType::Session, gio::Cancellable::NONE) else {
        return false;
    };
    let path = format!("/{}", app_id.replace('.', "/"));
    let args = glib::Variant::tuple_from_iter([glib::VariantDict::new(None).end()]);
    match bus.call_sync(
        Some(app_id),
        &path,
        "org.freedesktop.Application",
        "Activate",
        Some(&args),
        None,
        gio::DBusCallFlags::NO_AUTO_START,
        800,
        gio::Cancellable::NONE,
    ) {
        Ok(_) => true,
        Err(e) => !(e.matches(gio::DBusError::ServiceUnknown) || e.matches(gio::DBusError::NameHasNoOwner)),
    }
}

struct ClipVApp {
    app: gtk::Application,
    win: gtk::ApplicationWindow,
    fixed: gtk::Fixed,
    panel: gtk::Box,
    search_entry: gtk::SearchEntry,
    filter_strip: gtk::Box,
    list_box: gtk::Box,
    scroller: gtk::ScrolledWindow,
    confirm_bar: gtk::Box,
    pause_btn: gtk::Button,
    subtitle_lbl: gtk::Label,
    toast_lbl: gtk::Label,
    dyn_css: gtk::CssProvider,
    shell: ShellBridge,
    glass: Rc<GlassTracker>,
    settings: RefCell<AppSettings>,
    items: RefCell<Vec<ClipItem>>,
    selected_idx: Cell<usize>,
    filter: Cell<FilterKind>,
    shown: Cell<bool>,
    was_active: Cell<bool>,
    tex_cache: RefCell<HashMap<String, gdk::Texture>>,
    search_timer: RefCell<Option<glib::SourceId>>,
    _gnome_settings: Option<gio::Settings>,
}

impl ClipVApp {
    fn new(app: &gtk::Application) -> Rc<Self> {
        let initial_settings = fetch_settings();
        let is_dark = resolve_is_dark(initial_settings.theme);
        let dyn_css = load_css(&dynamic_css(&initial_settings, is_dark));

        let win = gtk::ApplicationWindow::builder()
            .application(app)
            .decorated(false)
            .title("ClipV")
            .build();
        win.add_css_class("clipv-popup");
        win.set_hide_on_close(true);
        apply_theme_classes(&win, is_dark);

        let fixed = gtk::Fixed::new();
        let (panel, search_entry, filter_strip, list_box, scroller, confirm_bar, pause_btn, subtitle_lbl, toast_lbl) =
            build_panel_widgets(&initial_settings);
        panel.set_size_request(PANEL_W, PANEL_H);
        fixed.put(&panel, 100.0, 100.0);
        win.set_child(Some(&fixed));

        let shell = ShellBridge::new(app);
        let glass = GlassTracker::new(shell.clone(), &win, &panel, PANEL_RADIUS);

        // Watch GNOME system color-scheme live
        let gnome_settings = gio::SettingsSchemaSource::default()
            .and_then(|src| src.lookup("org.gnome.desktop.interface", true))
            .map(|_| gio::Settings::new("org.gnome.desktop.interface"));

        let me = Rc::new(Self {
            app: app.clone(),
            win: win.clone(),
            fixed,
            panel,
            search_entry,
            filter_strip,
            list_box,
            scroller,
            confirm_bar,
            pause_btn,
            subtitle_lbl,
            toast_lbl,
            dyn_css,
            shell,
            glass,
            settings: RefCell::new(initial_settings),
            items: RefCell::new(Vec::new()),
            selected_idx: Cell::new(0),
            filter: Cell::new(FilterKind::All),
            shown: Cell::new(false),
            was_active: Cell::new(false),
            tex_cache: RefCell::new(HashMap::new()),
            search_timer: RefCell::new(None),
            _gnome_settings: gnome_settings.clone(),
        });

        me.wire_events(gnome_settings);
        me.rebuild_filter_pills();
        WidgetExt::realize(&me.win);
        me
    }

    fn wire_events(self: &Rc<Self>, gnome_settings: Option<gio::Settings>) {
        if let Some(gs) = gnome_settings {
            let me = Rc::clone(self);
            gs.connect_changed(Some("color-scheme"), move |_, _| {
                me.refresh_theme();
            });
        }

        // Click outside panel hides
        let click = gtk::GestureClick::new();
        {
            let me = Rc::clone(self);
            click.connect_released(move |_, _, x, y| {
                if let Some(b) = me.panel.compute_bounds(&me.win) {
                    let inside = x >= b.x() as f64
                        && x <= (b.x() + b.width()) as f64
                        && y >= b.y() as f64
                        && y <= (b.y() + b.height()) as f64;
                    if !inside {
                        me.hide();
                    }
                }
            });
        }
        self.win.add_controller(click);

        // Focus loss hides
        {
            let me = Rc::clone(self);
            self.win.connect_is_active_notify(move |w| {
                if w.is_active() {
                    me.was_active.set(true);
                } else if me.was_active.get() && me.shown.get() {
                    me.hide();
                }
            });
        }

        // Search input debounced
        self.search_entry.set_key_capture_widget(Some(&self.win));
        {
            let me = Rc::clone(self);
            self.search_entry.connect_search_changed(move |_| {
                if let Some(id) = me.search_timer.borrow_mut().take() {
                    id.remove();
                }
                let me2 = Rc::clone(&me);
                let src = glib::timeout_add_local_once(Duration::from_millis(20), move || {
                    *me2.search_timer.borrow_mut() = None;
                    me2.selected_idx.set(0);
                    me2.reload_items();
                });
                *me.search_timer.borrow_mut() = Some(src);
            });
        }

        // Keyboard controller on window
        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let me = Rc::clone(self);
            keys.connect_key_pressed(move |_, key, _, mods| {
                let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                match key {
                    gdk::Key::Escape => {
                        if !me.search_entry.text().is_empty() {
                            me.search_entry.set_text("");
                        } else {
                            me.hide();
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Down => {
                        me.move_selection(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Up => {
                        me.move_selection(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        if let Some(id) = me.selected_item_id() {
                            me.paste_by_id(id, shift);
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::comma if ctrl => {
                        me.hide();
                        me.open_settings();
                        glib::Propagation::Stop
                    }
                    gdk::Key::p | gdk::Key::P if ctrl => {
                        if let Some(id) = me.selected_item_id() {
                            me.toggle_pin(id);
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Delete if ctrl => {
                        if let Some(id) = me.selected_item_id() {
                            me.delete_item(id);
                        }
                        glib::Propagation::Stop
                    }
                    k if ctrl => {
                        if let Some(idx) = digit_key_index(k) {
                            if let Some(id) = me.items.borrow().get(idx).map(|i| i.id) {
                                me.paste_by_id(id, shift);
                            }
                            glib::Propagation::Stop
                        } else {
                            glib::Propagation::Proceed
                        }
                    }
                    _ => glib::Propagation::Proceed,
                }
            });
        }
        self.win.add_controller(keys);

        // Pause toggle
        {
            let me = Rc::clone(self);
            self.pause_btn.connect_clicked(move |_| {
                let mut s = me.settings.borrow().clone();
                s.paused = !s.paused;
                me.save_settings(s);
            });
        }

        // Settings button & Confirm clear buttons wired via lookup in panel
        wire_footer_and_header_buttons(self);
    }

    fn refresh_theme(&self) {
        let s = self.settings.borrow().clone();
        let is_dark = resolve_is_dark(s.theme);
        apply_theme_classes(&self.win, is_dark);
        self.dyn_css.load_from_string(&dynamic_css(&s, is_dark));
    }

    fn save_settings(&self, s: AppSettings) {
        if let Ok(mut c) = Client::connect() {
            if let Ok(Reply::Settings(saved)) = c.call(&Request::UpdateSettings { settings: s.clone() }) {
                *self.settings.borrow_mut() = saved;
            } else {
                *self.settings.borrow_mut() = s;
            }
        } else {
            *self.settings.borrow_mut() = s;
        }
        self.sync_pause_btn();
        self.refresh_theme();
    }

    fn sync_pause_btn(&self) {
        let paused = self.settings.borrow().paused;
        if paused {
            self.pause_btn.add_css_class("paused");
            self.pause_btn.set_label("Paused");
            self.pause_btn.set_tooltip_text(Some("Resume clipboard capture"));
        } else {
            self.pause_btn.remove_css_class("paused");
            self.pause_btn.set_label("⏸");
            self.pause_btn.set_tooltip_text(Some("Pause clipboard capture"));
        }
    }

    fn toggle(self: &Rc<Self>) {
        if self.shown.get() {
            self.hide();
        } else {
            self.show();
        }
    }

    fn show(self: &Rc<Self>) {
        if let Ok(mut c) = Client::connect() {
            if let Ok(Reply::Settings(s)) = c.call(&Request::GetSettings) {
                *self.settings.borrow_mut() = s;
            }
        }
        self.sync_pause_btn();
        self.refresh_theme();
        self.confirm_bar.set_visible(false);
        self.selected_idx.set(0);
        self.search_entry.set_text("");
        self.reload_items();

        // Determine monitor & anchor
        let (mw, mh) = active_monitor_size(&self.win);
        self.win.set_default_size(mw, mh);

        let anchor = self.shell.get_anchor().unwrap_or(AnchorPos {
            x: mw / 2,
            y: mh / 2,
            mon_x: 0,
            mon_y: 0,
            mon_w: mw,
            mon_h: mh,
            source: AnchorSource::Center,
        });
        let mode = self.settings.borrow().anchor_mode;
        let (px, py) = compute_popup_pos(anchor, mode, PANEL_W, PANEL_H, MARGIN);
        self.fixed.move_(&self.panel, px as f64, py as f64);

        self.shown.set(true);
        self.was_active.set(false);
        if self.settings.borrow().glass_enabled {
            self.glass.start();
        } else {
            self.glass.stop();
        }
        self.win.present();
        self.search_entry.grab_focus();
    }

    fn hide(&self) {
        self.shown.set(false);
        self.was_active.set(false);
        self.glass.stop();
        self.win.set_visible(false);
    }

    fn reload_items(self: &Rc<Self>) {
        let query = self.search_entry.text().to_string();
        let filter = self.filter.get();
        let mut fetched = Vec::new();
        let mut total = 0;
        let mut pinned_total = 0;
        if let Ok(mut c) = Client::connect() {
            if let Ok(Reply::Items { items, total: t, pinned_total: pt }) = c.call(&Request::List {
                query,
                filter,
                limit: 120,
            }) {
                fetched = items;
                total = t;
                pinned_total = pt;
            }
        }
        self.subtitle_lbl.set_text(&format!("{total} saved · {pinned_total} pinned"));
        let len = fetched.len();
        if len == 0 {
            self.selected_idx.set(0);
        } else if self.selected_idx.get() >= len {
            self.selected_idx.set(len - 1);
        }
        *self.items.borrow_mut() = fetched;
        self.render_cards();
    }

    fn render_cards(self: &Rc<Self>) {
        while let Some(ch) = self.list_box.first_child() {
            self.list_box.remove(&ch);
        }

        let items = self.items.borrow();
        if items.is_empty() {
            let empty = gtk::Label::builder()
                .label("No matching clips yet.\nCopy text, links, code, colors, files or images.")
                .justify(gtk::Justification::Center)
                .margin_top(48)
                .build();
            empty.add_css_class("clip-meta");
            self.list_box.append(&empty);
            return;
        }

        let cb = self.card_callbacks();
        let sel = self.selected_idx.get();
        for (idx, item) in items.iter().enumerate() {
            let tex = self.texture_for_item(item);
            let card = build_card(item, idx, idx == sel, tex.as_ref(), &cb);

            // Click on card body pastes it
            let click = gtk::GestureClick::new();
            let me = Rc::clone(self);
            let item_id = item.id;
            click.connect_released(move |g, _, _, _| {
                let shift = g
                    .current_event_state()
                    .contains(gdk::ModifierType::SHIFT_MASK);
                me.paste_by_id(item_id, shift);
            });
            card.add_controller(click);
            self.list_box.append(&card);
        }
    }

    fn card_callbacks(self: &Rc<Self>) -> CardCallbacks {
        let me1 = Rc::clone(self);
        let me2 = Rc::clone(self);
        let me3 = Rc::clone(self);
        let me4 = Rc::clone(self);
        let me5 = Rc::clone(self);
        CardCallbacks {
            on_paste: Rc::new(move |id, plain| me1.paste_by_id(id, plain)),
            on_copy_raw: Rc::new(move |text| me2.paste_raw_text(&text)),
            on_toggle_pin: Rc::new(move |id| me3.toggle_pin(id)),
            on_set_tag: Rc::new(move |id, tag| me4.set_tag(id, tag)),
            on_delete: Rc::new(move |id| me5.delete_item(id)),
        }
    }

    fn texture_for_item(&self, item: &ClipItem) -> Option<gdk::Texture> {
        let ClipKind::Image { blob_id, .. } = &item.kind else {
            return None;
        };
        if let Some(t) = self.tex_cache.borrow().get(blob_id) {
            return Some(t.clone());
        }
        let Ok(mut c) = Client::connect() else { return None };
        let Ok(Reply::Item { image_file: Some(path), .. }) = c.call(&Request::GetItem { id: item.id }) else {
            return None;
        };
        let tex = gdk::Texture::from_filename(&path).ok()?;
        self.tex_cache.borrow_mut().insert(blob_id.clone(), tex.clone());
        Some(tex)
    }

    fn move_selection(self: &Rc<Self>, delta: isize) {
        let len = self.items.borrow().len();
        if len == 0 {
            return;
        }
        let cur = self.selected_idx.get() as isize;
        let next = (cur + delta).clamp(0, len as isize - 1) as usize;
        if next != self.selected_idx.get() {
            self.selected_idx.set(next);
            self.render_cards();
            if let Some(child) = self.list_box.observe_children().item(next as u32) {
                if let Ok(w) = child.downcast::<gtk::Widget>() {
                    if let Some(b) = w.compute_bounds(&self.list_box) {
                        let vadj = self.scroller.vadjustment();
                        let top = b.y() as f64;
                        let bot = top + b.height() as f64;
                        let page = vadj.page_size();
                        let val = vadj.value();
                        if top < val {
                            vadj.set_value(top);
                        } else if bot > val + page {
                            vadj.set_value((bot - page).max(0.0));
                        }
                    }
                }
            }
        }
    }

    fn selected_item_id(&self) -> Option<ClipId> {
        let idx = self.selected_idx.get();
        self.items.borrow().get(idx).map(|i| i.id)
    }

    fn paste_by_id(&self, id: ClipId, force_plain: bool) {
        let Ok(mut c) = Client::connect() else { return };
        let Ok(Reply::Item { item, image_file }) = c.call(&Request::GetItem { id }) else {
            return;
        };
        let _ = c.call(&Request::Touch { id });
        let auto_paste = self.settings.borrow().auto_paste;
        self.hide();

        if let Some(img_path) = image_file {
            self.shell.paste_item(&item.mime, &img_path, true, auto_paste);
        } else {
            let mime = if force_plain { "text/plain" } else { item.mime.as_str() };
            self.shell.paste_item(mime, &item.text, false, auto_paste);
        }
    }

    fn paste_raw_text(&self, text: &str) {
        let auto_paste = self.settings.borrow().auto_paste;
        self.hide();
        self.shell.paste_item("text/plain", text, false, auto_paste);
    }

    fn toggle_pin(self: &Rc<Self>, id: ClipId) {
        if let Ok(mut c) = Client::connect() {
            let _ = c.call(&Request::TogglePin { id });
        }
        self.reload_items();
    }

    fn set_tag(self: &Rc<Self>, id: ClipId, tag: Option<TagColor>) {
        if let Ok(mut c) = Client::connect() {
            let _ = c.call(&Request::SetTag { id, tag });
        }
        self.reload_items();
    }

    fn delete_item(self: &Rc<Self>, id: ClipId) {
        if let Ok(mut c) = Client::connect() {
            let _ = c.call(&Request::Delete { id });
        }
        self.reload_items();
    }

    fn rebuild_filter_pills(self: &Rc<Self>) {
        while let Some(ch) = self.filter_strip.first_child() {
            self.filter_strip.remove(&ch);
        }
        let specs = [
            ("All", FilterKind::All),
            ("Pinned", FilterKind::Pinned),
            ("Text", FilterKind::Text),
            ("Images", FilterKind::Images),
            ("Links", FilterKind::Links),
            ("Code", FilterKind::Code),
            ("Files", FilterKind::Files),
            ("Colors", FilterKind::Colors),
        ];
        let active = self.filter.get();
        for (label, fk) in specs {
            let btn = gtk::Button::with_label(label);
            btn.add_css_class("filter-pill");
            if active == fk {
                btn.add_css_class("active");
            }
            let me = Rc::clone(self);
            btn.connect_clicked(move |_| {
                me.filter.set(fk);
                me.selected_idx.set(0);
                me.rebuild_filter_pills();
                me.reload_items();
            });
            self.filter_strip.append(&btn);
        }
    }

    fn open_settings(self: &Rc<Self>) {
        let current = self.settings.borrow().clone();
        let me1 = Rc::clone(self);
        let me2 = Rc::clone(self);
        let me3 = Rc::clone(self);
        settings_win::open_settings_window(
            &self.app,
            current,
            move |s| me1.save_settings(s),
            move || {
                if let Ok(mut c) = Client::connect() {
                    let _ = c.call(&Request::ClearUnpinned);
                }
                me2.reload_items();
            },
            move || {
                if let Ok(mut c) = Client::connect() {
                    let _ = c.call(&Request::WipeAll);
                }
                me3.reload_items();
            },
        );
    }

    #[allow(dead_code)]
    fn show_toast(&self, msg: &str) {
        self.toast_lbl.set_text(msg);
        self.toast_lbl.set_visible(true);
    }
}

fn build_panel_widgets(
    settings: &AppSettings,
) -> (
    gtk::Box,
    gtk::SearchEntry,
    gtk::Box,
    gtk::Box,
    gtk::ScrolledWindow,
    gtk::Box,
    gtk::Button,
    gtk::Label,
    gtk::Label,
) {
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 8);
    panel.add_css_class("clipv-panel");

    // Header bar
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.set_valign(gtk::Align::Center);
    let title_box = gtk::Box::new(gtk::Orientation::Vertical, 1);
    title_box.set_hexpand(true);
    let title = gtk::Label::builder().label("Clipboard").xalign(0.0).build();
    title.add_css_class("clipv-title");
    let subtitle = gtk::Label::builder().label("Encrypted local history").xalign(0.0).build();
    subtitle.add_css_class("clipv-subtitle");
    title_box.append(&title);
    title_box.append(&subtitle);
    header.append(&title_box);

    let pause_btn = gtk::Button::with_label(if settings.paused { "Paused" } else { "⏸" });
    pause_btn.set_widget_name("pause-btn");
    pause_btn.add_css_class("icon-btn");
    if settings.paused {
        pause_btn.add_css_class("paused");
    }
    let settings_btn = gtk::Button::with_label("⚙");
    settings_btn.set_widget_name("settings-btn");
    settings_btn.add_css_class("icon-btn");
    settings_btn.set_tooltip_text(Some("Settings (Ctrl+,)"));
    header.append(&pause_btn);
    header.append(&settings_btn);
    panel.append(&header);

    // Search entry
    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text("Search text, links, code, colors…")
        .search_delay(0)
        .hexpand(true)
        .build();
    search_entry.add_css_class("clipv-search");
    panel.append(&search_entry);

    // Horizontal filter strip
    let filter_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::Automatic)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let filter_strip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    filter_scroll.set_child(Some(&filter_strip));
    panel.append(&filter_scroll);

    // Inline clear confirmation bar
    let confirm_bar = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    confirm_bar.add_css_class("confirm-bar");
    confirm_bar.set_visible(false);
    let confirm_lbl = gtk::Label::builder()
        .label("Clear unpinned clips? Pinned stay safe.")
        .xalign(0.0)
        .hexpand(true)
        .build();
    confirm_lbl.add_css_class("clip-meta");
    let confirm_yes = gtk::Button::with_label("Clear");
    confirm_yes.set_widget_name("confirm-yes");
    confirm_yes.add_css_class("card-act");
    confirm_yes.add_css_class("danger");
    let confirm_no = gtk::Button::with_label("Cancel");
    confirm_no.set_widget_name("confirm-no");
    confirm_no.add_css_class("card-act");
    confirm_bar.append(&confirm_lbl);
    confirm_bar.append(&confirm_yes);
    confirm_bar.append(&confirm_no);
    panel.append(&confirm_bar);

    // Card scroller
    let list_box = gtk::Box::new(gtk::Orientation::Vertical, 7);
    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    scroller.set_child(Some(&list_box));
    panel.append(&scroller);

    let toast_lbl = gtk::Label::new(None);
    toast_lbl.add_css_class("toast-pill");
    toast_lbl.set_visible(false);
    panel.append(&toast_lbl);

    // Footer bar
    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.add_css_class("footer-bar");
    let hint = gtk::Label::builder()
        .label("Enter paste · Shift+Enter plain · Ctrl+1-9 quick · Esc close")
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    hint.add_css_class("footer-hint");
    let clear_btn = gtk::Button::with_label("Clear");
    clear_btn.set_widget_name("clear-btn");
    clear_btn.add_css_class("clear-btn");
    footer.append(&hint);
    footer.append(&clear_btn);
    panel.append(&footer);

    (panel, search_entry, filter_strip, list_box, scroller, confirm_bar, pause_btn, subtitle, toast_lbl)
}

fn find_named(root: &gtk::Widget, name: &str) -> Option<gtk::Widget> {
    if root.widget_name() == name {
        return Some(root.clone());
    }
    let mut child = root.first_child();
    while let Some(c) = child {
        if let Some(found) = find_named(&c, name) {
            return Some(found);
        }
        child = c.next_sibling();
    }
    None
}

fn wire_footer_and_header_buttons(me: &Rc<ClipVApp>) {
    let root: gtk::Widget = me.panel.clone().upcast();
    if let Some(btn) = find_named(&root, "settings-btn").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let me_ref = Rc::clone(me);
        btn.connect_clicked(move |_| {
            me_ref.hide();
            me_ref.open_settings();
        });
    }
    if let Some(btn) = find_named(&root, "clear-btn").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let bar = me.confirm_bar.clone();
        btn.connect_clicked(move |_| bar.set_visible(!bar.is_visible()));
    }
    if let Some(btn) = find_named(&root, "confirm-no").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let bar = me.confirm_bar.clone();
        btn.connect_clicked(move |_| bar.set_visible(false));
    }
    if let Some(btn) = find_named(&root, "confirm-yes").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let me_ref = Rc::clone(me);
        btn.connect_clicked(move |_| {
            me_ref.confirm_bar.set_visible(false);
            if let Ok(mut c) = Client::connect() {
                let _ = c.call(&Request::ClearUnpinned);
            }
            me_ref.reload_items();
        });
    }
}

fn fetch_settings() -> AppSettings {
    Client::connect()
        .ok()
        .and_then(|mut c| c.call(&Request::GetSettings).ok())
        .and_then(|r| match r {
            Reply::Settings(s) => Some(s),
            _ => None,
        })
        .unwrap_or_default()
}

fn active_monitor_size(widget: &impl IsA<gtk::Widget>) -> (i32, i32) {
    let display = WidgetExt::display(widget);
    if let Some(surface) = widget.native().and_then(|n| n.surface()) {
        if let Some(m) = display.monitor_at_surface(&surface) {
            let g = m.geometry();
            return (g.width(), g.height());
        }
    }
    display
        .monitors()
        .item(0)
        .and_then(|m| m.downcast::<gdk::Monitor>().ok())
        .map(|m| (m.geometry().width(), m.geometry().height()))
        .unwrap_or((1920, 1080))
}

fn digit_key_index(k: gdk::Key) -> Option<usize> {
    match k {
        gdk::Key::_1 | gdk::Key::KP_1 => Some(0),
        gdk::Key::_2 | gdk::Key::KP_2 => Some(1),
        gdk::Key::_3 | gdk::Key::KP_3 => Some(2),
        gdk::Key::_4 | gdk::Key::KP_4 => Some(3),
        gdk::Key::_5 | gdk::Key::KP_5 => Some(4),
        gdk::Key::_6 | gdk::Key::KP_6 => Some(5),
        gdk::Key::_7 | gdk::Key::KP_7 => Some(6),
        gdk::Key::_8 | gdk::Key::KP_8 => Some(7),
        gdk::Key::_9 | gdk::Key::KP_9 => Some(8),
        _ => None,
    }
}

/// Renders the live GTK4 widget tree with sample rich cards into a crisp PNG
/// for visual verification in both Dark and Light themes.
fn render_preview_png(out_path: &str, is_dark: bool) -> glib::ExitCode {
    if gtk::init().is_err() {
        eprintln!("Failed to initialize GTK4 for preview render");
        return glib::ExitCode::FAILURE;
    }

    let settings = AppSettings::default();
    let _dyn = load_css(&dynamic_css(&settings, is_dark));

    let win = gtk::Window::builder()
        .decorated(false)
        .default_width(PANEL_W + 64)
        .default_height(PANEL_H + 64)
        .build();
    apply_theme_classes(&win, is_dark);

    let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
    backdrop.add_css_class("clipv-preview-backdrop");
    backdrop.set_halign(gtk::Align::Fill);
    backdrop.set_valign(gtk::Align::Fill);

    let (panel, _search_entry, filter_strip, list_box, _scroller, _confirm, _pause, subtitle, _toast) =
        build_panel_widgets(&settings);
    panel.add_css_class("glass");
    panel.set_size_request(PANEL_W, PANEL_H);
    panel.set_margin_top(32);
    panel.set_margin_bottom(32);
    panel.set_margin_start(32);
    panel.set_margin_end(32);

    subtitle.set_text("6 saved · 1 pinned");

    for (idx, (lbl, active)) in [
        ("All", true),
        ("Pinned", false),
        ("Text", false),
        ("Images", false),
        ("Links", false),
        ("Code", false),
        ("Files", false),
        ("Colors", false),
    ]
    .into_iter()
    .enumerate()
    {
        let _ = idx;
        let b = gtk::Button::with_label(lbl);
        b.add_css_class("filter-pill");
        if active {
            b.add_css_class("active");
        }
        filter_strip.append(&b);
    }

    let noop_cb = CardCallbacks {
        on_paste: Rc::new(|_, _| {}),
        on_copy_raw: Rc::new(|_| {}),
        on_toggle_pin: Rc::new(|_| {}),
        on_set_tag: Rc::new(|_, _| {}),
        on_delete: Rc::new(|_| {}),
    };
    let sample_tex = sample_preview_texture();
    for (idx, item) in demo_items().iter().enumerate() {
        let tex = match item.kind {
            ClipKind::Image { .. } => Some(&sample_tex),
            _ => None,
        };
        let card = build_card(item, idx, idx == 0, tex, &noop_cb);
        list_box.append(&card);
    }

    backdrop.append(&panel);
    win.set_child(Some(&backdrop));
    win.present();

    // Pump main loop briefly so layout, fonts, and CSS settle before snapshot.
    let ctx = glib::MainContext::default();
    let deadline = std::time::Instant::now() + Duration::from_millis(220);
    while std::time::Instant::now() < deadline {
        while ctx.pending() {
            ctx.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(12));
    }

    let paintable = gtk::WidgetPaintable::new(Some(&backdrop));
    let snapshot = gtk::Snapshot::new();
    let pw = backdrop.width() as f64;
    let ph = backdrop.height() as f64;
    paintable.snapshot(&snapshot, pw, ph);

    let result = (|| -> Result<(), String> {
        let node = snapshot.to_node().ok_or("snapshot produced no render node")?;
        let surface = win.surface().ok_or("window has no GDK surface")?;
        let renderer = gsk::Renderer::for_surface(&surface).ok_or("could not create GSK renderer")?;
        let texture = renderer.render_texture(&node, None);
        texture.save_to_png(out_path).map_err(|e| format!("save_to_png: {e}"))?;
        Ok(())
    })();

    win.close();
    if let Err(e) = result {
        eprintln!("render-preview failed: {e}");
        return glib::ExitCode::FAILURE;
    }
    glib::ExitCode::SUCCESS
}
