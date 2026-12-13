mod cards;
mod editor;
mod emoji;
mod hypr;
mod markup;
mod settings_win;
mod shell;
mod theme;

use cards::{CardCallbacks, build_card, demo_items, sample_preview_texture};
use clipv_proto::geometry::{compute_popup_pos, is_valid_anchor, scale_anchor_to_window};
use clipv_proto::ipc::{Client, Reply, Request};
use clipv_proto::{
    AnchorMode, AnchorPos, AnchorSource, AppSettings, ClipId, ClipItem, ClipKind, FilterKind,
    TagColor,
};
use editor::{EditorCallbacks, build_editor_view};
use emoji::EmojiCategory;
use gtk::prelude::*;
use gtk::{gdk, gdk_pixbuf, gio, glib, gsk};
use shell::{GlassTracker, ShellBridge};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::rc::Rc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};
use std::time::{Duration, Instant};
use theme::{PANEL_H, PANEL_RADIUS, PANEL_W, apply_theme_classes, dynamic_css, load_css, resolve_is_dark};

const APP_ID: &str = "local.clipv.ui";
const MARGIN: i32 = 14;
/// Reopening within this long of closing puts the panel back where it was.
const REOPEN_SAME_SPOT: Duration = Duration::from_millis(2500);
const BATCH_SIZE: usize = 30;
const THUMB_LOGICAL_W: i32 = 404;
const THUMB_LOGICAL_H: i32 = 74;
const MAX_THUMB_CACHE: usize = 40;

struct ThumbJob {
    epoch: u64,
    id: ClipId,
    blob_id: String,
    target_w: i32,
    target_h: i32,
}

thread_local! {
    static LIVE_RELOAD_CB: RefCell<Option<Rc<dyn Fn()>>> = RefCell::new(None);
    static THUMB_DONE_CB: RefCell<Option<Rc<dyn Fn(u64, String, Option<gdk::Texture>)>>> = RefCell::new(None);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum ViewMode {
    Clipboard,
    Emoji,
    Editor(ClipId),
    Settings,
}

fn main() -> glib::ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();

    // Hyprland / Omarchy: the clipboard watcher and its per-change report (no window).
    if args.iter().any(|a| a == "--hypr-clip-event") {
        hypr::clip_event();
        return glib::ExitCode::SUCCESS;
    }
    if args.iter().any(|a| a == "--hypr-watch") {
        return if hypr::watch() == std::process::ExitCode::SUCCESS {
            glib::ExitCode::SUCCESS
        } else {
            glib::ExitCode::FAILURE
        };
    }

    if let Some(pos) = args.iter().position(|a| a == "--render-preview") {
        let out_path = args.get(pos + 1).expect("usage: --render-preview <png-path> [--dark|--light] [--emoji|--settings]").clone();
        let is_dark = !args.iter().any(|a| a == "--light");
        let emoji_mode = args.iter().any(|a| a == "--emoji");
        let settings_mode = args.iter().any(|a| a == "--settings");
        return render_preview_png(&out_path, is_dark, emoji_mode, settings_mode);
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

struct PanelChrome {
    panel: gtk::Box,
    drag_bar: gtk::Box,
    title_box: gtk::Box,
    clip_mode_btn: gtk::Button,
    emoji_mode_btn: gtk::Button,
    search_entry: gtk::SearchEntry,
    filter_scroll: gtk::ScrolledWindow,
    filter_strip: gtk::Box,
    confirm_bar: gtk::Box,
    body_stack: gtk::Stack,
    list_box: gtk::Box,
    scroller: gtk::ScrolledWindow,
    subtitle_lbl: gtk::Label,
    toast_lbl: gtk::Label,
    footer: gtk::Box,
    hint_lbl: gtk::Label,
    clear_btn: gtk::Button,
}

struct ClipVApp {
    win: gtk::ApplicationWindow,
    overlay: gtk::Overlay,
    chrome: PanelChrome,
    dyn_css: gtk::CssProvider,
    shell: ShellBridge,
    glass: Rc<GlassTracker>,
    settings: RefCell<AppSettings>,
    items: RefCell<Vec<ClipItem>>,
    selected_idx: Cell<usize>,
    emoji_idx: Cell<usize>,
    emoji_cat: Cell<EmojiCategory>,
    filter: Cell<FilterKind>,
    filter_order: RefCell<Vec<FilterKind>>,
    mode: Cell<ViewMode>,
    shown: Cell<bool>,
    was_active: Cell<bool>,
    panel_pos: Rc<Cell<(f64, f64)>>,
    dragging: Cell<bool>,
    drag_origin: Cell<(f64, f64)>,
    just_dragged: Cell<bool>,
    pending_pointer_snap: Cell<bool>,
    /// Where the panel was, and when, the last time it was closed.
    last_close: Cell<Option<(Instant, (f64, f64))>>,
    motion_fallback_timer: RefCell<Option<glib::SourceId>>,
    subview_cleanup_timer: RefCell<Option<glib::SourceId>>,
    rendered_count: Cell<usize>,
    list_showing_clips: Cell<bool>,
    cache_gen: Cell<u64>,
    thumb_epoch: Arc<AtomicU64>,
    thumb_tx: mpsc::Sender<ThumbJob>,
    last_query_key: RefCell<(String, FilterKind)>,
    tex_cache: RefCell<HashMap<String, gdk::Texture>>,
    tex_cache_order: RefCell<VecDeque<String>>,
    pending_thumbs: RefCell<HashSet<String>>,
    thumb_pics: RefCell<HashMap<String, Vec<glib::WeakRef<gtk::Picture>>>>,
    search_timer: RefCell<Option<glib::SourceId>>,
    toast_timer: RefCell<Option<glib::SourceId>>,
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

        let panel_pos = Rc::new(Cell::new((100.0_f64, 100.0_f64)));
        let overlay = gtk::Overlay::new();
        overlay.set_hexpand(true);
        overlay.set_vexpand(true);
        overlay.set_halign(gtk::Align::Fill);
        overlay.set_valign(gtk::Align::Fill);
        let backdrop = gtk::Box::new(gtk::Orientation::Vertical, 0);
        backdrop.set_hexpand(true);
        backdrop.set_vexpand(true);
        overlay.set_child(Some(&backdrop));

        let chrome = build_panel_chrome();
        chrome.panel.set_size_request(PANEL_W, PANEL_H);
        chrome.panel.set_halign(gtk::Align::Start);
        chrome.panel.set_valign(gtk::Align::Start);
        overlay.add_overlay(&chrome.panel);

        {
            let pos_ref = Rc::clone(&panel_pos);
            let panel_ref: gtk::Widget = chrome.panel.clone().upcast();
            overlay.connect_get_child_position(move |ov, widget| {
                if widget == &panel_ref {
                    let (px, py) = pos_ref.get();
                    let w = ov.width();
                    let h = ov.height();
                    let max_x = if w > PANEL_W + 16 { (w - PANEL_W - 8) as f64 } else { px.max(8.0) };
                    let max_y = if h > PANEL_H + 16 { (h - PANEL_H - 8) as f64 } else { py.max(8.0) };
                    let cx = px.clamp(8.0, max_x).round() as i32;
                    let cy = py.clamp(8.0, max_y).round() as i32;
                    return Some(gdk::Rectangle::new(cx, cy, PANEL_W, PANEL_H));
                }
                None
            });
        }
        win.set_child(Some(&overlay));

        let shell = ShellBridge::new(app);
        let glass = GlassTracker::new(shell.clone(), &win, &chrome.panel, PANEL_RADIUS);

        let gnome_settings = gio::SettingsSchemaSource::default()
            .and_then(|src| src.lookup("org.gnome.desktop.interface", true))
            .map(|_| gio::Settings::new("org.gnome.desktop.interface"));

        let thumb_epoch = Arc::new(AtomicU64::new(0));
        let thumb_tx = spawn_thumb_worker(Arc::clone(&thumb_epoch));

        let me = Rc::new(Self {
            win: win.clone(),
            overlay,
            chrome,
            dyn_css,
            shell,
            glass,
            settings: RefCell::new(initial_settings),
            items: RefCell::new(Vec::new()),
            selected_idx: Cell::new(0),
            emoji_idx: Cell::new(0),
            emoji_cat: Cell::new(EmojiCategory::All),
            filter: Cell::new(FilterKind::All),
            filter_order: RefCell::new(Vec::new()),
            mode: Cell::new(ViewMode::Clipboard),
            shown: Cell::new(false),
            was_active: Cell::new(false),
            panel_pos,
            dragging: Cell::new(false),
            drag_origin: Cell::new((100.0, 100.0)),
            just_dragged: Cell::new(false),
            pending_pointer_snap: Cell::new(false),
            last_close: Cell::new(None),
            motion_fallback_timer: RefCell::new(None),
            subview_cleanup_timer: RefCell::new(None),
            rendered_count: Cell::new(0),
            list_showing_clips: Cell::new(false),
            cache_gen: Cell::new(0),
            thumb_epoch,
            thumb_tx,
            last_query_key: RefCell::new((String::new(), FilterKind::All)),
            tex_cache: RefCell::new(HashMap::new()),
            tex_cache_order: RefCell::new(VecDeque::new()),
            pending_thumbs: RefCell::new(HashSet::new()),
            thumb_pics: RefCell::new(HashMap::new()),
            search_timer: RefCell::new(None),
            toast_timer: RefCell::new(None),
            _gnome_settings: gnome_settings.clone(),
        });

        me.wire_events(gnome_settings);
        me.register_background_callbacks();
        me.rebuild_filter_pills(&[]);
        WidgetExt::realize(&me.win);
        if std::env::var_os("CLIPV_DEBUG").is_some() {
            let (mw, mh) = active_monitor_size(&me.win);
            let anc = me.shell.get_anchor();
            eprintln!("clipv-ui: startup probe monitor=({mw}x{mh}) anchor={anc:?}");
        }
        me
    }

    fn wire_events(self: &Rc<Self>, gnome_settings: Option<gio::Settings>) {
        if let Some(gs) = gnome_settings {
            let me = Rc::clone(self);
            gs.connect_changed(Some("color-scheme"), move |_, _| {
                me.refresh_theme();
                if me.mode.get() == ViewMode::Clipboard && !me.items.borrow().is_empty() {
                    me.render_cards();
                }
            });
        }

        let click = gtk::GestureClick::new();
        {
            let me = Rc::clone(self);
            click.connect_released(move |_, _, x, y| {
                if me.just_dragged.take() || me.dragging.get() {
                    return;
                }
                if let Some(b) = me.chrome.panel.compute_bounds(&me.win) {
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

        let motion = gtk::EventControllerMotion::new();
        {
            let me = Rc::clone(self);
            motion.connect_enter(move |_, x, y| {
                if me.shown.get() && me.pending_pointer_snap.get() {
                    me.apply_pointer_snap(x, y);
                }
            });
        }
        {
            let me = Rc::clone(self);
            motion.connect_motion(move |_, x, y| {
                if me.shown.get() && me.pending_pointer_snap.get() {
                    me.apply_pointer_snap(x, y);
                }
            });
        }
        self.win.add_controller(motion);

        // Smooth drag-to-move on top drag grip & title header
        attach_drag_handlers(self, &self.chrome.drag_bar);
        attach_drag_handlers(self, &self.chrome.title_box);

        // Double-click grip bar to recenter cleanly
        let dbl = gtk::GestureClick::new();
        {
            let me = Rc::clone(self);
            dbl.connect_pressed(move |_, n_press, _, _| {
                if n_press == 2 {
                    let (ww, wh) = me.canvas_size();
                    let cx = ((ww - PANEL_W) / 2).max(MARGIN) as f64;
                    let cy = ((wh - PANEL_H) / 2).max(MARGIN) as f64;
                    me.move_panel(cx, cy);
                    // The second press also starts a drag; keep it anchored to
                    // the new spot so a tiny mouse move cannot snap the panel back.
                    me.drag_origin.set((cx, cy));
                }
            });
        }
        self.chrome.drag_bar.add_controller(dbl);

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

        {
            let me = Rc::clone(self);
            self.chrome.clip_mode_btn.connect_clicked(move |_| me.set_mode(ViewMode::Clipboard));
        }
        {
            let me = Rc::clone(self);
            self.chrome.emoji_mode_btn.connect_clicked(move |_| me.set_mode(ViewMode::Emoji));
        }

        {
            let me = Rc::clone(self);
            self.chrome.search_entry.connect_search_changed(move |_| {
                if let Some(id) = me.search_timer.borrow_mut().take() {
                    id.remove();
                }
                let me2 = Rc::clone(&me);
                let src = glib::timeout_add_local_once(Duration::from_millis(18), move || {
                    *me2.search_timer.borrow_mut() = None;
                    match me2.mode.get() {
                        ViewMode::Clipboard => {
                            me2.selected_idx.set(0);
                            me2.reload_items();
                        }
                        ViewMode::Emoji => {
                            me2.emoji_idx.set(0);
                            me2.render_emoji_grid();
                        }
                        ViewMode::Editor(_) | ViewMode::Settings => {}
                    }
                });
                *me.search_timer.borrow_mut() = Some(src);
            });
        }

        let keys = gtk::EventControllerKey::new();
        keys.set_propagation_phase(gtk::PropagationPhase::Capture);
        {
            let me = Rc::clone(self);
            keys.connect_key_pressed(move |_, key, _, mods| {
                let ctrl = mods.contains(gdk::ModifierType::CONTROL_MASK);
                let shift = mods.contains(gdk::ModifierType::SHIFT_MASK);
                let mode = me.mode.get();

                if key == gdk::Key::Escape {
                    if matches!(mode, ViewMode::Editor(_) | ViewMode::Settings) {
                        me.set_mode(ViewMode::Clipboard);
                    } else if !me.chrome.search_entry.text().is_empty() {
                        me.chrome.search_entry.set_text("");
                    } else {
                        me.hide();
                    }
                    return glib::Propagation::Stop;
                }

                if key == gdk::Key::comma && ctrl {
                    me.open_settings();
                    return glib::Propagation::Stop;
                }

                if matches!(mode, ViewMode::Editor(_) | ViewMode::Settings) {
                    return glib::Propagation::Proceed;
                }

                match key {
                    gdk::Key::Tab | gdk::Key::ISO_Left_Tab => {
                        match resolve_tab_action(key == gdk::Key::ISO_Left_Tab, ctrl, shift) {
                            TabAction::SwitchMode => {
                                let next = if mode == ViewMode::Clipboard {
                                    ViewMode::Emoji
                                } else {
                                    ViewMode::Clipboard
                                };
                                me.set_mode(next);
                            }
                            TabAction::NextPill => {
                                if mode == ViewMode::Clipboard {
                                    me.cycle_filter(1);
                                } else {
                                    me.cycle_emoji_category(1);
                                }
                            }
                            TabAction::PrevPill => {
                                if mode == ViewMode::Clipboard {
                                    me.cycle_filter(-1);
                                } else {
                                    me.cycle_emoji_category(-1);
                                }
                            }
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
                    gdk::Key::Left if mode == ViewMode::Emoji => {
                        me.move_emoji(-1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Right if mode == ViewMode::Emoji => {
                        me.move_emoji(1);
                        glib::Propagation::Stop
                    }
                    gdk::Key::Return | gdk::Key::KP_Enter => {
                        if mode == ViewMode::Emoji {
                            me.paste_selected_emoji();
                        } else if let Some(id) = me.selected_item_id() {
                            me.paste_by_id(id, shift);
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::e | gdk::Key::E if ctrl && mode == ViewMode::Clipboard => {
                        if let Some(id) = me.selected_item_id() {
                            me.set_mode(ViewMode::Editor(id));
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::p | gdk::Key::P if ctrl && mode == ViewMode::Clipboard => {
                        if let Some(id) = me.selected_item_id() {
                            me.toggle_pin(id);
                        }
                        glib::Propagation::Stop
                    }
                    gdk::Key::Delete if ctrl && mode == ViewMode::Clipboard => {
                        if let Some(id) = me.selected_item_id() {
                            me.delete_item(id);
                        }
                        glib::Propagation::Stop
                    }
                    k if ctrl && mode == ViewMode::Clipboard => {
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

        {
            let me = Rc::clone(self);
            self.chrome.scroller.vadjustment().connect_value_changed(move |adj| {
                if me.mode.get() != ViewMode::Clipboard {
                    return;
                }
                let total = me.items.borrow().len();
                if me.rendered_count.get() >= total {
                    return;
                }
                if adj.value() + adj.page_size() >= adj.upper() - 240.0 {
                    me.render_next_batch();
                }
            });
        }

        wire_footer_and_header_buttons(self);
    }

    fn register_background_callbacks(self: &Rc<Self>) {
        let me_live = Rc::clone(self);
        LIVE_RELOAD_CB.with(|cell| {
            *cell.borrow_mut() = Some(Rc::new(move || {
                if me_live.shown.get() && me_live.mode.get() == ViewMode::Clipboard {
                    me_live.reload_items();
                }
            }));
        });

        let me_thumb = Rc::clone(self);
        THUMB_DONE_CB.with(|cell| {
            *cell.borrow_mut() = Some(Rc::new(move |epoch, blob_id, tex_opt| {
                if epoch != me_thumb.cache_gen.get() {
                    return;
                }
                me_thumb.pending_thumbs.borrow_mut().remove(&blob_id);
                let pics = me_thumb.thumb_pics.borrow_mut().remove(&blob_id).unwrap_or_default();
                if let Some(tex) = tex_opt {
                    {
                        let mut cache = me_thumb.tex_cache.borrow_mut();
                        let mut order = me_thumb.tex_cache_order.borrow_mut();
                        if cache.insert(blob_id.clone(), tex.clone()).is_some() {
                            order.retain(|k| k != &blob_id);
                        }
                        order.push_back(blob_id);
                        while cache.len() > MAX_THUMB_CACHE {
                            if let Some(oldest) = order.pop_front() {
                                cache.remove(&oldest);
                            } else {
                                break;
                            }
                        }
                    }
                    for weak in pics {
                        if let Some(pic) = weak.upgrade() {
                            pic.set_paintable(Some(&tex));
                        }
                    }
                }
            }));
        });

        std::thread::spawn(|| {
            let mut last_ver = 0u64;
            loop {
                if let Ok(mut sub) = Client::subscribe() {
                    let mut initialized = false;
                    while let Ok(Some(version)) = sub.next_version() {
                        if !initialized {
                            initialized = true;
                            last_ver = version;
                        } else if version != last_ver {
                            last_ver = version;
                            glib::MainContext::default().invoke(|| {
                                LIVE_RELOAD_CB.with(|cell| {
                                    if let Some(cb) = cell.borrow().as_ref() {
                                        cb();
                                    }
                                });
                            });
                        }
                    }
                }
                std::thread::sleep(Duration::from_millis(1200));
            }
        });
    }

    fn cancel_subview_cleanup(&self) {
        if let Some(id) = self.subview_cleanup_timer.borrow_mut().take() {
            id.remove();
        }
    }

    fn invalidate_thumb_cache(&self, single_blob: Option<&str>) {
        let next = self.cache_gen.get().wrapping_add(1);
        self.cache_gen.set(next);
        self.thumb_epoch.store(next, Ordering::Relaxed);
        if let Some(bid) = single_blob {
            self.tex_cache.borrow_mut().remove(bid);
            self.tex_cache_order.borrow_mut().retain(|k| k != bid);
            self.pending_thumbs.borrow_mut().remove(bid);
            self.thumb_pics.borrow_mut().remove(bid);
        } else {
            self.tex_cache.borrow_mut().clear();
            self.tex_cache_order.borrow_mut().clear();
            self.pending_thumbs.borrow_mut().clear();
            self.thumb_pics.borrow_mut().clear();
        }
    }

    fn set_mode(self: &Rc<Self>, next: ViewMode) {
        self.cancel_subview_cleanup();
        let prev = self.mode.get();
        self.mode.set(next);
        self.chrome.confirm_bar.set_visible(false);

        let is_clip = next == ViewMode::Clipboard;
        let is_emoji = next == ViewMode::Emoji;
        let is_subview = matches!(next, ViewMode::Editor(_) | ViewMode::Settings);

        if is_clip {
            self.chrome.clip_mode_btn.add_css_class("active");
            self.chrome.emoji_mode_btn.remove_css_class("active");
            self.chrome.search_entry.set_placeholder_text(Some("Search text, links, code, colors…"));
        } else if is_emoji {
            self.chrome.emoji_mode_btn.add_css_class("active");
            self.chrome.clip_mode_btn.remove_css_class("active");
            self.chrome.search_entry.set_placeholder_text(Some("Search emoji & symbols…"));
        } else {
            self.chrome.clip_mode_btn.remove_css_class("active");
            self.chrome.emoji_mode_btn.remove_css_class("active");
        }
        if let Some(btn) = find_named(self.chrome.panel.upcast_ref(), "settings-btn") {
            if next == ViewMode::Settings {
                btn.add_css_class("active");
            } else {
                btn.remove_css_class("active");
            }
        }

        self.chrome.search_entry.set_visible(!is_subview);
        self.chrome.filter_scroll.set_visible(!is_subview);
        self.chrome.footer.set_visible(!is_subview);
        self.chrome.clear_btn.set_visible(is_clip);

        self.chrome
            .search_entry
            .set_key_capture_widget(if is_subview { None::<&gtk::ApplicationWindow> } else { Some(&self.win) });

        match next {
            ViewMode::Clipboard => {
                let trans = if matches!(prev, ViewMode::Editor(_) | ViewMode::Settings) {
                    gtk::StackTransitionType::SlideRight
                } else if prev != next {
                    gtk::StackTransitionType::Crossfade
                } else {
                    gtk::StackTransitionType::None
                };
                self.chrome.body_stack.set_transition_type(trans);
                self.chrome.body_stack.set_visible_child_name("list");
                self.update_footer_hint();
                self.reload_items();
                self.chrome.search_entry.grab_focus();
                self.schedule_subview_cleanup();
            }
            ViewMode::Emoji => {
                let trans = if matches!(prev, ViewMode::Editor(_) | ViewMode::Settings) {
                    gtk::StackTransitionType::SlideRight
                } else if prev != next {
                    gtk::StackTransitionType::Crossfade
                } else {
                    gtk::StackTransitionType::None
                };
                self.chrome.body_stack.set_transition_type(trans);
                self.chrome.body_stack.set_visible_child_name("list");
                self.update_footer_hint();
                if prev != ViewMode::Emoji {
                    self.chrome.scroller.vadjustment().set_value(0.0);
                }
                self.rebuild_emoji_pills();
                self.render_emoji_grid();
                self.chrome.search_entry.grab_focus();
                self.schedule_subview_cleanup();
            }
            ViewMode::Editor(id) => {
                if let Some(view) = self.build_editor_for(id) {
                    if let Some(old) = self.chrome.body_stack.child_by_name("subview") {
                        self.chrome.body_stack.remove(&old);
                    }
                    self.chrome.body_stack.add_named(&view, Some("subview"));
                    self.chrome.body_stack.set_transition_type(gtk::StackTransitionType::SlideLeft);
                    self.chrome.body_stack.set_visible_child_name("subview");
                } else {
                    self.set_mode(ViewMode::Clipboard);
                }
            }
            ViewMode::Settings => {
                let view = self.build_settings_inline();
                if let Some(old) = self.chrome.body_stack.child_by_name("subview") {
                    self.chrome.body_stack.remove(&old);
                }
                self.chrome.body_stack.add_named(&view, Some("subview"));
                self.chrome.body_stack.set_transition_type(gtk::StackTransitionType::SlideLeft);
                self.chrome.body_stack.set_visible_child_name("subview");
            }
        }
    }

    fn schedule_subview_cleanup(self: &Rc<Self>) {
        self.cancel_subview_cleanup();
        let me = Rc::clone(self);
        let id = glib::timeout_add_local_once(Duration::from_millis(180), move || {
            *me.subview_cleanup_timer.borrow_mut() = None;
            if matches!(me.mode.get(), ViewMode::Clipboard | ViewMode::Emoji) {
                if let Some(old) = me.chrome.body_stack.child_by_name("subview") {
                    me.chrome.body_stack.remove(&old);
                }
            }
        });
        *self.subview_cleanup_timer.borrow_mut() = Some(id);
    }

    fn build_settings_inline(self: &Rc<Self>) -> gtk::Box {
        let current = self.settings.borrow().clone();
        let me1 = Rc::clone(self);
        let me2 = Rc::clone(self);
        let me3 = Rc::clone(self);
        let me4 = Rc::clone(self);
        let me5 = Rc::clone(self);
        let me6 = Rc::clone(self);
        let me7 = Rc::clone(self);
        let me8 = Rc::clone(self);
        settings_win::build_settings_view(
            current,
            settings_win::SettingsCallbacks {
                on_back: Rc::new(move || me1.set_mode(ViewMode::Clipboard)),
                on_save: Rc::new(move |s| me2.save_settings(s)),
                on_clear_unpinned: Rc::new(move || {
                    if let Ok(mut c) = Client::connect() {
                        let _ = c.call(&Request::ClearUnpinned);
                    }
                    me3.invalidate_thumb_cache(None);
                    me3.reload_items();
                }),
                on_wipe_all: Rc::new(move || {
                    if let Ok(mut c) = Client::connect() {
                        let _ = c.call(&Request::WipeAll);
                    }
                    me4.invalidate_thumb_cache(None);
                    me4.reload_items();
                }),
                on_toast: Rc::new(move |msg| me5.show_toast(&msg)),
                on_get_sync_status: Rc::new(|| {
                    Client::connect()
                        .and_then(|mut c| c.call(&Request::GetSyncStatus))
                        .ok()
                        .and_then(|r| match r {
                            Reply::SyncStatus(st) => Some(st),
                            _ => None,
                        })
                }),
                on_copy_pairing_code: Rc::new(move || {
                    let mut c = Client::connect().map_err(|_| "ClipV service is not running".to_string())?;
                    match c.call(&Request::GetPairingCode).map_err(|e| e.to_string())? {
                        Reply::PairingCode { code } => {
                            me6.win.clipboard().set_text(&code);
                            WidgetExt::display(&me6.win).sync();
                            Ok("Pairing code copied — paste on your other PC".into())
                        }
                        Reply::Error { message } => Err(message),
                        _ => Err("Unexpected response".into()),
                    }
                }),
                on_apply_pairing_code: Rc::new(move |code| {
                    let mut c = Client::connect().map_err(|_| "ClipV service is not running".to_string())?;
                    match c
                        .call(&Request::ApplyPairingCode {
                            code: code.to_string(),
                        })
                        .map_err(|e| e.to_string())?
                    {
                        Reply::SyncStatus(st) => {
                            me7.reload_items();
                            Ok(st)
                        }
                        Reply::Error { message } => Err(message),
                        _ => Err("Unexpected response".into()),
                    }
                }),
                on_sync_now: Rc::new(move || {
                    let mut c = Client::connect().map_err(|_| "ClipV service is not running".to_string())?;
                    match c.call(&Request::SyncNow).map_err(|e| e.to_string())? {
                        Reply::SyncStatus(st) => {
                            me8.reload_items();
                            Ok(st)
                        }
                        Reply::Error { message } => Err(message),
                        _ => Err("Unexpected response".into()),
                    }
                }),
                on_reset_sync_key: Rc::new(|| {
                    let mut c = Client::connect().map_err(|_| "ClipV service is not running".to_string())?;
                    match c.call(&Request::ResetSyncKey).map_err(|e| e.to_string())? {
                        Reply::SyncStatus(st) => Ok(st),
                        Reply::Error { message } => Err(message),
                        _ => Err("Unexpected response".into()),
                    }
                }),
            },
        )
    }

    fn build_editor_for(self: &Rc<Self>, id: ClipId) -> Option<gtk::Box> {
        let Ok(mut c) = Client::connect() else { return None };
        let Ok(Reply::Item { item, image_file }) = c.call(&Request::GetItem { id }) else {
            return None;
        };
        let tex = image_file
            .as_deref()
            .filter(|p| image_is_safe_to_decode(p))
            .and_then(|p| gdk::Texture::from_filename(p).ok());
        let me1 = Rc::clone(self);
        let me2 = Rc::clone(self);
        let me3 = Rc::clone(self);
        let me4 = Rc::clone(self);
        let me5 = Rc::clone(self);
        let cb = EditorCallbacks {
            on_back: Rc::new(move || me1.set_mode(ViewMode::Clipboard)),
            on_paste_text: Rc::new(move |cid, txt, save_first| {
                if txt.trim().is_empty() {
                    me2.show_toast("Nothing to paste");
                    return;
                }
                if save_first {
                    if let Ok(mut c) = Client::connect() {
                        let _ = c.call(&Request::UpdateText { id: cid, text: txt.clone() });
                    }
                }
                me2.paste_raw_text(&txt);
            }),
            on_save_text: Rc::new(move |cid, txt| {
                match Client::connect().and_then(|mut c| c.call(&Request::UpdateText { id: cid, text: txt })) {
                    Ok(Reply::Ack) => {
                        me3.set_mode(ViewMode::Clipboard);
                        me3.show_toast("Saved changes");
                    }
                    Ok(Reply::Error { message }) => {
                        me3.show_toast(&format!("Could not save: {message}"));
                    }
                    Ok(_) | Err(_) => {
                        me3.show_toast("Could not save changes");
                    }
                }
            }),
            on_paste_image: Rc::new(move |cid| me4.paste_by_id(cid, false)),
            on_toast: Rc::new(move |msg| me5.show_toast(&msg)),
        };
        Some(build_editor_view(&item, image_file.as_deref(), tex.as_ref(), &cb))
    }

    fn refresh_theme(&self) {
        let s = self.settings.borrow().clone();
        let is_dark = resolve_is_dark(s.theme);
        apply_theme_classes(&self.win, is_dark);
        self.dyn_css.load_from_string(&dynamic_css(&s, is_dark));
    }

    fn save_settings(&self, s: AppSettings) {
        let glass_on = s.glass_enabled;
        if let Ok(mut c) = Client::connect() {
            if let Ok(Reply::Settings(saved)) = c.call(&Request::UpdateSettings { settings: s.clone() }) {
                *self.settings.borrow_mut() = saved;
            } else {
                *self.settings.borrow_mut() = s;
            }
        } else {
            *self.settings.borrow_mut() = s;
        }
        if self.shown.get() {
            if glass_on {
                self.glass.start(self.panel_rect());
            } else {
                self.glass.stop();
            }
        }
        self.refresh_theme();
    }

    fn toggle(self: &Rc<Self>) {
        if self.shown.get() {
            self.hide();
        } else {
            self.show();
        }
    }

    fn canvas_size(&self) -> (i32, i32) {
        let w = self.win.width();
        let h = self.win.height();
        if w > PANEL_W && h > PANEL_H {
            (w, h)
        } else {
            active_monitor_size(&self.win)
        }
    }

    fn panel_rect(&self) -> (f64, f64, f64, f64) {
        let (x, y) = self.panel_pos.get();
        (x.round(), y.round(), PANEL_W as f64, PANEL_H as f64)
    }

    fn move_panel(&self, x: f64, y: f64) {
        self.panel_pos.set((x, y));
        self.overlay.queue_allocate();
        // While dragging, the blur follows from the frame-paint hook so it
        // lands in the same frame as the panel instead of running ahead of it.
        if self.settings.borrow().glass_enabled && self.shown.get() && !self.dragging.get() {
            self.glass.refresh_at(self.panel_rect());
        }
    }

    /// Re-checks the opening position once the window's real size is known.
    /// The size can arrive a few frames after the window is shown, so this
    /// tries again shortly instead of giving up on the first look.
    fn settle_position(self: &Rc<Self>, anchor: AnchorPos, mode: AnchorMode, attempt: u32) {
        let me = Rc::clone(self);
        let run = move || {
            if !me.shown.get() || me.dragging.get() || me.just_dragged.get() || me.pending_pointer_snap.get() {
                return;
            }
            let rw = me.win.width();
            let rh = me.win.height();
            if rw <= PANEL_W || rh <= PANEL_H {
                if attempt < 4 {
                    me.settle_position(anchor, mode, attempt + 1);
                }
                return;
            }
            let adj = scale_anchor_to_window(anchor, rw, rh);
            let (nx, ny) = compute_popup_pos(adj, mode, PANEL_W, PANEL_H, MARGIN);
            let (cur_x, cur_y) = me.panel_pos.get();
            if (cur_x - nx as f64).abs() > 1.0 || (cur_y - ny as f64).abs() > 1.0 {
                me.move_panel(nx as f64, ny as f64);
            } else if me.settings.borrow().glass_enabled {
                me.glass.refresh();
            }
        };
        if attempt == 0 {
            glib::idle_add_local_once(run);
        } else {
            glib::timeout_add_local_once(Duration::from_millis(40), run);
        }
    }

    fn cancel_motion_fallback_timer(&self) {
        if let Some(id) = self.motion_fallback_timer.borrow_mut().take() {
            id.remove();
        }
    }

    fn apply_pointer_snap(self: &Rc<Self>, sx: f64, sy: f64) {
        self.pending_pointer_snap.set(false);
        self.cancel_motion_fallback_timer();
        let (ww, wh) = self.canvas_size();
        let ptr_anchor = AnchorPos {
            x: sx.round() as i32,
            y: sy.round() as i32,
            mon_x: 0,
            mon_y: 0,
            mon_w: ww,
            mon_h: wh,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Pointer,
        };
        let (nx, ny) = compute_popup_pos(ptr_anchor, AnchorMode::Pointer, PANEL_W, PANEL_H, MARGIN);
        // Visible first, so the blur is sent straight to the new spot.
        self.chrome.panel.set_opacity(1.0);
        self.move_panel(nx as f64, ny as f64);
        if std::env::var_os("CLIPV_DEBUG").is_some() {
            eprintln!("clipv-ui: motion pointer snap ({sx:.0},{sy:.0}) -> ({nx},{ny})");
        }
    }

    fn show(self: &Rc<Self>) {
        if let Ok(mut c) = Client::connect() {
            if let Ok(Reply::Settings(s)) = c.call(&Request::GetSettings) {
                *self.settings.borrow_mut() = s;
            }
        }
        self.refresh_theme();
        self.selected_idx.set(0);
        self.emoji_idx.set(0);
        self.dragging.set(false);
        self.just_dragged.set(false);
        self.pending_pointer_snap.set(false);
        self.cancel_motion_fallback_timer();
        self.chrome.search_entry.set_text("");
        if let Some(id) = self.search_timer.borrow_mut().take() {
            id.remove();
        }
        self.set_mode(ViewMode::Clipboard);

        let (mw, mh) = active_monitor_size(&self.win);
        self.win.set_default_size(mw, mh);

        let raw_anchor = self.shell.get_anchor();
        let mode = self.settings.borrow().anchor_mode;
        let usable_anchor = if mode == AnchorMode::Center {
            Some(AnchorPos {
                x: mw / 2,
                y: mh / 2,
                mon_x: 0,
                mon_y: 0,
                mon_w: mw,
                mon_h: mh,
                caret_h: 0,
            focus_x: 0,
            focus_w: 0,
                source: AnchorSource::Center,
            })
        } else if mode == AnchorMode::Pointer {
            raw_anchor.filter(|a| a.source == AnchorSource::Pointer && is_valid_anchor(*a))
        } else {
            raw_anchor.filter(|a| is_valid_anchor(*a))
        };

        let win_w = self.win.width();
        let win_h = self.win.height();
        let has_win_size = win_w > PANEL_W && win_h > PANEL_H;
        if let Some(anchor) = usable_anchor {
            let (target_w, target_h) = if has_win_size {
                (win_w, win_h)
            } else {
                first_canvas_estimate(anchor, mw, mh)
            };
            let scaled = scale_anchor_to_window(anchor, target_w, target_h);
            let (px, py) = compute_popup_pos(scaled, mode, PANEL_W, PANEL_H, MARGIN);
            // Closed and reopened straight away: come back in the same spot
            // rather than jumping because the anchor was re-read differently.
            let reopened = self
                .last_close
                .get()
                .filter(|(at, _)| has_win_size && at.elapsed() < REOPEN_SAME_SPOT);
            let (px, py) = match reopened {
                Some((_, (x, y))) => (x.round() as i32, y.round() as i32),
                None => (px, py),
            };
            if std::env::var_os("CLIPV_DEBUG").is_some() {
                eprintln!(
                    "clipv-ui: show anchor={anchor:?} target=({target_w}x{target_h}) -> pos=({px},{py})"
                );
            }
            self.panel_pos.set((px as f64, py as f64));
            self.overlay.queue_allocate();
            self.chrome.panel.set_opacity(1.0);
            self.pending_pointer_snap.set(false);

            self.shown.set(true);
            self.was_active.set(false);
            self.win.maximize();
            self.win.present();
            if self.settings.borrow().glass_enabled {
                self.glass.start(self.panel_rect());
            } else {
                self.glass.stop();
            }
            self.chrome.search_entry.grab_focus();

            if reopened.is_none() {
                self.settle_position(anchor, mode, 0);
            }
        } else {
            let (ww, wh) = self.canvas_size();
            let cx = ((ww - PANEL_W) / 2).max(MARGIN);
            let cy = ((wh - PANEL_H) / 2).max(MARGIN);
            if std::env::var_os("CLIPV_DEBUG").is_some() {
                eprintln!(
                    "clipv-ui: show invalid/missing anchor={raw_anchor:?} -> pending pointer snap (fallback {cx},{cy})"
                );
            }
            self.panel_pos.set((cx as f64, cy as f64));
            self.overlay.queue_allocate();
            self.chrome.panel.set_opacity(0.0);
            self.pending_pointer_snap.set(true);

            self.shown.set(true);
            self.was_active.set(false);
            self.win.maximize();
            self.win.present();
            if self.settings.borrow().glass_enabled {
                self.glass.start(self.panel_rect());
            } else {
                self.glass.stop();
            }
            self.chrome.search_entry.grab_focus();

            let me = Rc::clone(self);
            let id = glib::timeout_add_local_once(Duration::from_millis(150), move || {
                *me.motion_fallback_timer.borrow_mut() = None;
                if me.shown.get() && me.pending_pointer_snap.get() {
                    me.pending_pointer_snap.set(false);
                    me.chrome.panel.set_opacity(1.0);
                    if me.settings.borrow().glass_enabled {
                        me.glass.refresh_at(me.panel_rect());
                    }
                }
            });
            *self.motion_fallback_timer.borrow_mut() = Some(id);
        }
    }

    fn hide(&self) {
        if self.shown.get() && !self.pending_pointer_snap.get() {
            self.last_close.set(Some((Instant::now(), self.panel_pos.get())));
        }
        self.pending_pointer_snap.set(false);
        self.cancel_motion_fallback_timer();
        self.cancel_subview_cleanup();
        self.chrome.panel.set_opacity(1.0);
        self.shown.set(false);
        self.was_active.set(false);
        self.glass.stop();
        self.win.set_visible(false);
    }

    fn reload_items(self: &Rc<Self>) {
        let query = self.chrome.search_entry.text().to_string();
        let filter = self.filter.get();
        let mut fetched = Vec::new();
        let mut total = 0;
        let mut pinned_total = 0;
        if let Ok(mut c) = Client::connect() {
            if let Ok(Reply::Items { items, total: t, pinned_total: pt }) = c.call(&Request::List {
                query: query.clone(),
                filter,
                limit: 500,
            }) {
                fetched = items;
                total = t;
                pinned_total = pt;
            }
        }
        let subtitle = if self.settings.borrow().paused {
            format!("Capture paused · {total} saved")
        } else {
            format!("{total} saved · {pinned_total} pinned")
        };
        self.chrome.subtitle_lbl.set_text(&subtitle);

        let showing_clips = self.list_showing_clips.get();
        let same_query = *self.last_query_key.borrow() == (query.clone(), filter);
        let same_view = showing_clips && same_query;
        if should_skip_clip_reload(
            showing_clips,
            same_query,
            fetched == *self.items.borrow(),
            self.chrome.list_box.first_child().is_some(),
        ) {
            return;
        }

        let prev_scroll = if same_view {
            self.chrome.scroller.vadjustment().value()
        } else {
            0.0
        };
        let min_render = if same_view {
            self.rendered_count.get().max(BATCH_SIZE)
        } else {
            BATCH_SIZE
        };
        *self.last_query_key.borrow_mut() = (query, filter);

        let active_tags: Vec<TagColor> = TagColor::ALL
            .iter()
            .copied()
            .filter(|t| fetched.iter().any(|i| i.tag == Some(*t)) || filter == FilterKind::Tag(*t))
            .collect();
        self.rebuild_filter_pills(&active_tags);

        let len = fetched.len();
        if len == 0 {
            self.selected_idx.set(0);
        } else if self.selected_idx.get() >= len {
            self.selected_idx.set(len - 1);
        }
        *self.items.borrow_mut() = fetched;
        self.render_cards();
        let target_count = min_render.max(self.selected_idx.get() + 1).min(len);
        while self.rendered_count.get() < target_count {
            self.render_next_batch();
        }
        if prev_scroll > 0.0 {
            let vadj = self.chrome.scroller.vadjustment();
            glib::idle_add_local_once(move || {
                vadj.set_value(prev_scroll);
            });
        } else {
            self.chrome.scroller.vadjustment().set_value(0.0);
        }
    }

    fn render_cards(self: &Rc<Self>) {
        while let Some(ch) = self.chrome.list_box.first_child() {
            self.chrome.list_box.remove(&ch);
        }
        self.list_showing_clips.set(true);
        self.thumb_pics.borrow_mut().clear();
        self.rendered_count.set(0);

        if self.items.borrow().is_empty() {
            let searching = !self.chrome.search_entry.text().is_empty() || self.filter.get() != FilterKind::All;
            let empty = gtk::Label::builder()
                .label(if searching {
                    "No clips match.\nTry another search or filter."
                } else {
                    "Nothing copied yet.\nCopy text, links, code, colors, files or images."
                })
                .justify(gtk::Justification::Center)
                .margin_top(48)
                .build();
            empty.add_css_class("clip-meta");
            self.chrome.list_box.append(&empty);
            return;
        }

        self.render_next_batch();
    }

    fn render_next_batch(self: &Rc<Self>) {
        let items = self.items.borrow();
        let start = self.rendered_count.get();
        if start >= items.len() {
            return;
        }
        let end = (start + BATCH_SIZE).min(items.len());
        let cb = self.card_callbacks();
        let sel = self.selected_idx.get();
        let query = self.chrome.search_entry.text().to_string();
        let is_dark = resolve_is_dark(self.settings.borrow().theme);

        for idx in start..end {
            let item = &items[idx];
            let cached_tex = match &item.kind {
                ClipKind::Image { blob_id, .. } => self.tex_cache.borrow().get(blob_id).cloned(),
                _ => None,
            };
            let card = build_card(item, idx, idx == sel, &query, is_dark, cached_tex.as_ref(), &cb);

            if let ClipKind::Image { blob_id, .. } = &item.kind {
                if cached_tex.is_none() {
                    if let Some(pic) = find_named(card.upcast_ref(), &format!("img-pic-{blob_id}"))
                        .and_then(|w| w.downcast::<gtk::Picture>().ok())
                    {
                        self.thumb_pics
                            .borrow_mut()
                            .entry(blob_id.clone())
                            .or_default()
                            .push(pic.downgrade());
                    }
                    self.enqueue_thumb(item.id, blob_id);
                }
            }

            let click = gtk::GestureClick::new();
            let me = Rc::clone(self);
            let card_ref = card.clone();
            let item_id = item.id;
            click.connect_released(move |g, _, x, y| {
                if x < 0.0 || y < 0.0 || x > card_ref.width() as f64 || y > card_ref.height() as f64 {
                    return;
                }
                let card_w: gtk::Widget = card_ref.clone().upcast();
                let mut cur = card_ref.pick(x, y, gtk::PickFlags::DEFAULT);
                while let Some(w) = cur {
                    if w.is::<gtk::Button>() || w.is::<gtk::MenuButton>() || w.has_css_class("card-actions") {
                        return;
                    }
                    if w == card_w {
                        break;
                    }
                    cur = w.parent();
                }
                let shift = g
                    .current_event_state()
                    .contains(gdk::ModifierType::SHIFT_MASK);
                me.paste_by_id(item_id, shift);
            });
            card.add_controller(click);
            self.chrome.list_box.append(&card);
        }
        self.rendered_count.set(end);
    }

    fn thumb_target_size(&self) -> (i32, i32) {
        let scale = self
            .win
            .surface()
            .map(|s| s.scale())
            .unwrap_or_else(|| self.win.scale_factor() as f64)
            .clamp(1.0, 3.0);
        let eff = scale.max(2.0);
        (
            (THUMB_LOGICAL_W as f64 * eff).round() as i32,
            (THUMB_LOGICAL_H as f64 * eff).round() as i32,
        )
    }

    fn enqueue_thumb(&self, id: ClipId, blob_id: &str) {
        if !self.pending_thumbs.borrow_mut().insert(blob_id.to_string()) {
            return;
        }
        let (target_w, target_h) = self.thumb_target_size();
        let _ = self.thumb_tx.send(ThumbJob {
            epoch: self.cache_gen.get(),
            id,
            blob_id: blob_id.to_string(),
            target_w,
            target_h,
        });
    }

    fn render_emoji_grid(self: &Rc<Self>) {
        while let Some(ch) = self.chrome.list_box.first_child() {
            self.chrome.list_box.remove(&ch);
        }
        self.list_showing_clips.set(false);
        let query = self.chrome.search_entry.text().to_string();
        let entries = emoji::filter_entries(&query, self.emoji_cat.get());
        self.chrome
            .subtitle_lbl
            .set_text(&format!("{} emoji & symbols", entries.len()));

        if entries.is_empty() {
            let empty = gtk::Label::builder()
                .label("No matching emoji or symbols.")
                .margin_top(48)
                .build();
            empty.add_css_class("clip-meta");
            self.chrome.list_box.append(&empty);
            return;
        }

        let len = entries.len();
        if self.emoji_idx.get() >= len {
            self.emoji_idx.set(len - 1);
        }
        let sel = self.emoji_idx.get();

        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(7)
            .min_children_per_line(7)
            .row_spacing(5)
            .column_spacing(5)
            .homogeneous(true)
            .halign(gtk::Align::Fill)
            .hexpand(true)
            .build();
        flow.add_css_class("emoji-grid");
        for (idx, ent) in entries.iter().enumerate() {
            let btn = gtk::Button::with_label(ent.glyph);
            btn.add_css_class("emoji-tile");
            if idx == sel {
                btn.add_css_class("selected");
            }
            btn.set_tooltip_text(Some(ent.name));
            let me = Rc::clone(self);
            let g = ent.glyph.to_string();
            btn.connect_clicked(move |_| me.paste_raw_text(&g));
            flow.insert(&btn, -1);
        }
        self.chrome.list_box.append(&flow);
    }

    fn paste_selected_emoji(&self) {
        let query = self.chrome.search_entry.text().to_string();
        let entries = emoji::filter_entries(&query, self.emoji_cat.get());
        if let Some(ent) = entries.get(self.emoji_idx.get()) {
            self.paste_raw_text(ent.glyph);
        }
    }

    fn scroll_widget_into_view(&self, widget: &gtk::Widget) {
        if let Some(b) = widget.compute_bounds(&self.chrome.list_box) {
            let vadj = self.chrome.scroller.vadjustment();
            let top = b.y() as f64;
            let bot = top + b.height() as f64;
            let page = vadj.page_size();
            let val = vadj.value();
            if page <= 0.0 {
                return;
            }
            if top < val {
                vadj.set_value((top - 4.0).max(0.0));
            } else if bot > val + page {
                vadj.set_value((bot - page + 4.0).max(0.0));
            }
        }
    }

    fn move_emoji(self: &Rc<Self>, delta: isize) {
        let query = self.chrome.search_entry.text().to_string();
        let len = emoji::filter_entries(&query, self.emoji_cat.get()).len();
        if len == 0 {
            return;
        }
        let cur = self.emoji_idx.get();
        let next = (cur as isize + delta).clamp(0, len as isize - 1) as usize;
        if next != cur {
            self.emoji_idx.set(next);
            if let Some(flow) = self
                .chrome
                .list_box
                .first_child()
                .and_then(|w| w.downcast::<gtk::FlowBox>().ok())
            {
                if let Some(old_tile) = flow.child_at_index(cur as i32).and_then(|c| c.child()) {
                    old_tile.remove_css_class("selected");
                }
                if let Some(new_cell) = flow.child_at_index(next as i32) {
                    if let Some(new_tile) = new_cell.child() {
                        new_tile.add_css_class("selected");
                    }
                    self.scroll_widget_into_view(new_cell.upcast_ref());
                }
            } else {
                self.render_emoji_grid();
            }
        }
    }

    fn card_callbacks(self: &Rc<Self>) -> CardCallbacks {
        let me1 = Rc::clone(self);
        let me2 = Rc::clone(self);
        let me3 = Rc::clone(self);
        let me4 = Rc::clone(self);
        let me5 = Rc::clone(self);
        let me6 = Rc::clone(self);
        CardCallbacks {
            on_paste: Rc::new(move |id, plain| me1.paste_by_id(id, plain)),
            on_copy_raw: Rc::new(move |text| {
                me2.paste_raw_text(&text);
            }),
            on_edit: Rc::new(move |id| me3.set_mode(ViewMode::Editor(id))),
            on_toggle_pin: Rc::new(move |id| me4.toggle_pin(id)),
            on_set_tag: Rc::new(move |id, tag| me5.set_tag(id, tag)),
            on_delete: Rc::new(move |id| me6.delete_item(id)),
        }
    }

    fn move_selection(self: &Rc<Self>, delta: isize) {
        if self.mode.get() == ViewMode::Emoji {
            self.move_emoji(delta * 7);
            return;
        }
        let len = self.items.borrow().len();
        if len == 0 {
            return;
        }
        let cur = self.selected_idx.get();
        let next = (cur as isize + delta).clamp(0, len as isize - 1) as usize;
        if next != cur {
            self.selected_idx.set(next);
            if next + 2 >= self.rendered_count.get() && self.rendered_count.get() < len {
                self.render_next_batch();
            }
            let children = self.chrome.list_box.observe_children();
            if let Some(old_w) = children.item(cur as u32).and_then(|o| o.downcast::<gtk::Widget>().ok()) {
                old_w.remove_css_class("selected");
            }
            if let Some(new_w) = children.item(next as u32).and_then(|o| o.downcast::<gtk::Widget>().ok()) {
                new_w.add_css_class("selected");
                self.scroll_widget_into_view(&new_w);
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
        let paste_mode = self.settings.borrow().paste_mode;

        if let Some(img_path) = image_file {
            self.hide();
            // After a paste the text cursor has moved; open fresh next time.
            self.last_close.set(None);
            self.shell.paste_item(&item.mime, &img_path, true, paste_mode);
        } else if !force_plain {
            if let Some(html) = item.html.as_deref() {
                let html_prov = gdk::ContentProvider::for_bytes("text/html", &glib::Bytes::from(html.as_bytes()));
                let text_prov = gdk::ContentProvider::for_bytes(
                    "text/plain;charset=utf-8",
                    &glib::Bytes::from(item.text.as_bytes()),
                );
                let _ = self
                    .win
                    .clipboard()
                    .set_content(Some(&gdk::ContentProvider::new_union(&[html_prov, text_prov])));
                WidgetExt::display(&self.win).sync();
                self.hide();
                // After a paste the text cursor has moved; open fresh next time.
                self.last_close.set(None);
                if !self.shell.refocus_and_paste(paste_mode) {
                    self.shell.paste_item("text/plain", &item.text, false, paste_mode);
                }
                return;
            }
            self.hide();
            // After a paste the text cursor has moved; open fresh next time.
            self.last_close.set(None);
            self.shell.paste_item(item.mime.as_str(), &item.text, false, paste_mode);
        } else {
            self.hide();
            // After a paste the text cursor has moved; open fresh next time.
            self.last_close.set(None);
            self.shell.paste_item("text/plain", &item.text, false, paste_mode);
        }
    }

    fn paste_raw_text(&self, text: &str) {
        let paste_mode = self.settings.borrow().paste_mode;
        self.hide();
        // After a paste the text cursor has moved; open fresh next time.
        self.last_close.set(None);
        self.shell.paste_item("text/plain", text, false, paste_mode);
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
        let blob_id = self.items.borrow().iter().find(|i| i.id == id).and_then(|i| match &i.kind {
            ClipKind::Image { blob_id, .. } => Some(blob_id.clone()),
            _ => None,
        });
        if let Some(bid) = blob_id {
            self.invalidate_thumb_cache(Some(&bid));
        }
        if let Ok(mut c) = Client::connect() {
            let _ = c.call(&Request::Delete { id });
        }
        self.reload_items();
    }

    fn update_footer_hint(&self) {
        let txt = match self.mode.get() {
            ViewMode::Clipboard => "Enter paste · Tab filters · Ctrl+Tab emoji",
            ViewMode::Emoji => "Enter insert · Tab categories · Ctrl+Tab clips",
            ViewMode::Editor(_) | ViewMode::Settings => return,
        };
        self.chrome.hint_lbl.set_text(txt);
    }

    fn cycle_filter(self: &Rc<Self>, delta: isize) {
        let mut order = self.filter_order.borrow().clone();
        if order.is_empty() {
            order = vec![
                FilterKind::All,
                FilterKind::Pinned,
                FilterKind::Text,
                FilterKind::Images,
                FilterKind::Links,
                FilterKind::Code,
                FilterKind::Files,
                FilterKind::Colors,
            ];
        }
        let next = step_wrap(&order, self.filter.get(), delta);
        self.filter.set(next);
        self.selected_idx.set(0);
        self.reload_items();
    }

    fn cycle_emoji_category(self: &Rc<Self>, delta: isize) {
        let next = step_wrap(&EmojiCategory::ALL, self.emoji_cat.get(), delta);
        self.emoji_cat.set(next);
        self.emoji_idx.set(0);
        self.chrome.scroller.vadjustment().set_value(0.0);
        self.rebuild_emoji_pills();
        self.render_emoji_grid();
    }

    fn rebuild_filter_pills(self: &Rc<Self>, active_tags: &[TagColor]) {
        while let Some(ch) = self.chrome.filter_strip.first_child() {
            self.chrome.filter_strip.remove(&ch);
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
        let mut order: Vec<FilterKind> = Vec::with_capacity(specs.len() + active_tags.len());
        let active = self.filter.get();
        let mut active_btn: Option<gtk::Button> = None;
        for (label, fk) in specs {
            order.push(fk);
            let btn = gtk::Button::with_label(label);
            btn.add_css_class("filter-pill");
            if active == fk {
                btn.add_css_class("active");
                active_btn = Some(btn.clone());
            }
            let me = Rc::clone(self);
            btn.connect_clicked(move |_| {
                me.filter.set(fk);
                me.selected_idx.set(0);
                me.reload_items();
            });
            self.chrome.filter_strip.append(&btn);
        }

        for t in active_tags {
            let fk = FilterKind::Tag(*t);
            order.push(fk);
            let dot_btn = gtk::Button::new();
            dot_btn.add_css_class("tag-chip");
            dot_btn.add_css_class(&format!("tag-{}", t.label().to_ascii_lowercase()));
            if active == fk {
                dot_btn.add_css_class("active");
                active_btn = Some(dot_btn.clone());
            }
            dot_btn.set_valign(gtk::Align::Center);
            dot_btn.set_tooltip_text(Some(&format!("Filter: {}", t.label())));
            let me = Rc::clone(self);
            let tag = *t;
            dot_btn.connect_clicked(move |_| {
                let next = if me.filter.get() == FilterKind::Tag(tag) {
                    FilterKind::All
                } else {
                    FilterKind::Tag(tag)
                };
                me.filter.set(next);
                me.selected_idx.set(0);
                me.reload_items();
            });
            self.chrome.filter_strip.append(&dot_btn);
        }
        *self.filter_order.borrow_mut() = order;
        if let Some(btn) = active_btn {
            scroll_filter_pill_into_view(&self.chrome.filter_scroll, &self.chrome.filter_strip, &btn);
        }
    }

    fn rebuild_emoji_pills(self: &Rc<Self>) {
        while let Some(ch) = self.chrome.filter_strip.first_child() {
            self.chrome.filter_strip.remove(&ch);
        }
        let active = self.emoji_cat.get();
        let mut active_btn: Option<gtk::Button> = None;
        for cat in EmojiCategory::ALL {
            let btn = gtk::Button::with_label(cat.label());
            btn.add_css_class("filter-pill");
            if active == cat {
                btn.add_css_class("active");
                active_btn = Some(btn.clone());
            }
            let me = Rc::clone(self);
            btn.connect_clicked(move |_| {
                me.emoji_cat.set(cat);
                me.emoji_idx.set(0);
                me.chrome.scroller.vadjustment().set_value(0.0);
                me.rebuild_emoji_pills();
                me.render_emoji_grid();
            });
            self.chrome.filter_strip.append(&btn);
        }
        if let Some(btn) = active_btn {
            scroll_filter_pill_into_view(&self.chrome.filter_scroll, &self.chrome.filter_strip, &btn);
        }
    }

    fn open_settings(self: &Rc<Self>) {
        if !self.shown.get() {
            self.show();
        }
        if self.mode.get() == ViewMode::Settings {
            self.set_mode(ViewMode::Clipboard);
        } else {
            self.set_mode(ViewMode::Settings);
        }
    }

    fn show_toast(&self, msg: &str) {
        if let Some(id) = self.toast_timer.borrow_mut().take() {
            id.remove();
        }
        self.chrome.toast_lbl.set_text(msg);
        self.chrome.toast_lbl.set_visible(true);
        let lbl = self.chrome.toast_lbl.clone();
        let src = glib::timeout_add_local_once(Duration::from_millis(2200), move || {
            lbl.set_visible(false);
        });
        *self.toast_timer.borrow_mut() = Some(src);
    }
}

fn attach_drag_handlers(me: &Rc<ClipVApp>, widget: &impl IsA<gtk::Widget>) {
    widget.set_cursor(gdk::Cursor::from_name("grab", None).as_ref());
    let drag = gtk::GestureDrag::new();
    // The handle moves together with the panel, so the gesture's own offsets
    // (measured relative to the handle) shrink as the panel catches up and the
    // panel would jitter. Measure the pointer against the fixed overlay instead.
    let pointer_in_overlay = {
        let app = Rc::clone(me);
        let w: gtk::Widget = widget.clone().upcast();
        move |x: f64, y: f64| -> Option<(f64, f64)> {
            w.compute_point(&app.overlay, &gtk::graphene::Point::new(x as f32, y as f32))
                .map(|p| (p.x() as f64, p.y() as f64))
        }
    };
    let press_at: Rc<Cell<Option<(f64, f64)>>> = Rc::new(Cell::new(None));
    let moved = Rc::new(Cell::new(false));
    {
        let app = Rc::clone(me);
        let w: gtk::Widget = widget.clone().upcast();
        let to_overlay = pointer_in_overlay.clone();
        let press_at = Rc::clone(&press_at);
        let moved = Rc::clone(&moved);
        drag.connect_drag_begin(move |_, sx, sy| {
            app.dragging.set(true);
            app.just_dragged.set(false);
            moved.set(false);
            app.drag_origin.set(app.panel_pos.get());
            press_at.set(to_overlay(sx, sy));
            w.set_cursor(gdk::Cursor::from_name("grabbing", None).as_ref());
        });
    }
    {
        let app = Rc::clone(me);
        let to_overlay = pointer_in_overlay.clone();
        let press_at = Rc::clone(&press_at);
        let moved = Rc::clone(&moved);
        drag.connect_drag_update(move |g, dx, dy| {
            let (Some((sx, sy)), Some((px0, py0))) = (g.start_point(), press_at.get()) else {
                return;
            };
            let Some((px, py)) = to_overlay(sx + dx, sy + dy) else { return };
            let (mx, my) = (px - px0, py - py0);
            if mx.abs() > 2.0 || my.abs() > 2.0 {
                moved.set(true);
            }
            if !moved.get() {
                return; // a plain click on the header must not nudge the panel
            }
            let (ox, oy) = app.drag_origin.get();
            let (ww, wh) = app.canvas_size();
            let max_x = (ww - PANEL_W - 8).max(8) as f64;
            let max_y = (wh - PANEL_H - 8).max(8) as f64;
            let nx = (ox + mx).clamp(8.0, max_x).round();
            let ny = (oy + my).clamp(8.0, max_y).round();
            if (nx, ny) != app.panel_pos.get() {
                app.move_panel(nx, ny);
            }
        });
    }
    {
        let app = Rc::clone(me);
        let w: gtk::Widget = widget.clone().upcast();
        let press_at = Rc::clone(&press_at);
        let moved = Rc::clone(&moved);
        drag.connect_drag_end(move |_, _, _| {
            app.dragging.set(false);
            press_at.set(None);
            w.set_cursor(gdk::Cursor::from_name("grab", None).as_ref());
            if moved.get() {
                // Swallow the click that ends the drag (it may land outside the
                // panel), but never let the flag eat a later, real click.
                app.just_dragged.set(true);
                let app2 = Rc::clone(&app);
                glib::idle_add_local_once(move || app2.just_dragged.set(false));
            }
        });
    }
    widget.add_controller(drag);
}

fn build_panel_chrome() -> PanelChrome {
    let panel = gtk::Box::new(gtk::Orientation::Vertical, 7);
    panel.add_css_class("clipv-panel");
    panel.set_overflow(gtk::Overflow::Hidden);

    // Top drag handle bar
    let drag_bar = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    drag_bar.add_css_class("drag-bar");
    drag_bar.set_halign(gtk::Align::Fill);
    drag_bar.set_tooltip_text(Some("Drag to move · Double-click to center"));
    let grip = gtk::Box::new(gtk::Orientation::Horizontal, 0);
    grip.add_css_class("drag-grip");
    grip.set_halign(gtk::Align::Center);
    grip.set_hexpand(true);
    drag_bar.append(&grip);
    panel.append(&drag_bar);

    // Header bar
    let header = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    header.set_valign(gtk::Align::Center);
    let title_box = gtk::Box::new(gtk::Orientation::Vertical, 1);
    title_box.set_hexpand(true);
    let title = gtk::Label::builder().label("ClipV").xalign(0.0).build();
    title.add_css_class("clipv-title");
    let subtitle_lbl = gtk::Label::builder().label("Encrypted local history").xalign(0.0).build();
    subtitle_lbl.add_css_class("clipv-subtitle");
    title_box.append(&title);
    title_box.append(&subtitle_lbl);
    header.append(&title_box);

    // Mode switcher (Clips | Emoji)
    let switcher = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    switcher.add_css_class("mode-switcher");
    switcher.set_valign(gtk::Align::Center);

    let clip_mode_btn = gtk::Button::new();
    let clip_in = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    clip_in.append(&gtk::Image::from_icon_name("edit-copy-symbolic"));
    clip_in.append(&gtk::Label::new(Some("Clips")));
    clip_mode_btn.set_child(Some(&clip_in));
    clip_mode_btn.add_css_class("mode-btn");
    clip_mode_btn.add_css_class("active");
    clip_mode_btn.set_tooltip_text(Some("Clips (Ctrl+Tab)"));

    let emoji_mode_btn = gtk::Button::new();
    let emoji_in = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    emoji_in.append(&gtk::Image::from_icon_name("face-smile-symbolic"));
    emoji_in.append(&gtk::Label::new(Some("Emoji")));
    emoji_mode_btn.set_child(Some(&emoji_in));
    emoji_mode_btn.add_css_class("mode-btn");
    emoji_mode_btn.set_tooltip_text(Some("Emoji & symbols (Ctrl+Tab)"));

    switcher.append(&clip_mode_btn);
    switcher.append(&emoji_mode_btn);
    header.append(&switcher);

    let settings_btn = gtk::Button::from_icon_name("preferences-system-symbolic");
    settings_btn.set_widget_name("settings-btn");
    settings_btn.add_css_class("icon-btn");
    settings_btn.set_tooltip_text(Some("Settings (Ctrl+,)"));
    header.append(&settings_btn);
    panel.append(&header);

    let search_entry = gtk::SearchEntry::builder()
        .placeholder_text("Search text, links, code, colors…")
        .search_delay(0)
        .hexpand(true)
        .build();
    search_entry.add_css_class("clipv-search");
    panel.append(&search_entry);

    // Scrolls sideways with the wheel or touchpad; no bar drawn over the pills.
    let filter_scroll = gtk::ScrolledWindow::builder()
        .hscrollbar_policy(gtk::PolicyType::External)
        .vscrollbar_policy(gtk::PolicyType::Never)
        .build();
    let filter_strip = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    filter_strip.add_css_class("filter-strip");
    filter_scroll.set_child(Some(&filter_strip));
    panel.append(&filter_scroll);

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

    let body_stack = gtk::Stack::new();
    body_stack.set_vexpand(true);
    body_stack.set_hhomogeneous(false);
    body_stack.set_vhomogeneous(false);
    body_stack.set_transition_duration(150);

    let list_box = gtk::Box::new(gtk::Orientation::Vertical, 6);
    let scroller = gtk::ScrolledWindow::builder()
        .vexpand(true)
        .hscrollbar_policy(gtk::PolicyType::Never)
        .vscrollbar_policy(gtk::PolicyType::Automatic)
        .build();
    scroller.set_overflow(gtk::Overflow::Hidden);
    scroller.add_css_class("gutter-scroll");
    list_box.set_margin_end(10);
    scroller.set_child(Some(&list_box));
    body_stack.add_named(&scroller, Some("list"));
    body_stack.set_visible_child_name("list");
    panel.append(&body_stack);

    let toast_lbl = gtk::Label::new(None);
    toast_lbl.add_css_class("toast-pill");
    toast_lbl.set_halign(gtk::Align::Center);
    toast_lbl.set_visible(false);
    panel.append(&toast_lbl);

    let footer = gtk::Box::new(gtk::Orientation::Horizontal, 8);
    footer.add_css_class("footer-bar");
    let hint_lbl = gtk::Label::builder()
        .label("Enter paste · Tab filters · Ctrl+Tab emoji")
        .xalign(0.0)
        .hexpand(true)
        .ellipsize(gtk::pango::EllipsizeMode::End)
        .build();
    hint_lbl.add_css_class("footer-hint");
    let clear_btn = gtk::Button::with_label("Clear");
    clear_btn.set_widget_name("clear-btn");
    clear_btn.add_css_class("clear-btn");
    footer.append(&hint_lbl);
    footer.append(&clear_btn);
    panel.append(&footer);

    PanelChrome {
        panel,
        drag_bar,
        title_box,
        clip_mode_btn,
        emoji_mode_btn,
        search_entry,
        filter_scroll,
        filter_strip,
        confirm_bar,
        body_stack,
        list_box,
        scroller,
        subtitle_lbl,
        toast_lbl,
        footer,
        hint_lbl,
        clear_btn,
    }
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
    let root: gtk::Widget = me.chrome.panel.clone().upcast();
    if let Some(btn) = find_named(&root, "settings-btn").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let me_ref = Rc::clone(me);
        btn.connect_clicked(move |_| {
            me_ref.open_settings();
        });
    }
    if let Some(btn) = find_named(&root, "clear-btn").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let bar = me.chrome.confirm_bar.clone();
        btn.connect_clicked(move |_| bar.set_visible(!bar.is_visible()));
    }
    if let Some(btn) = find_named(&root, "confirm-no").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let bar = me.chrome.confirm_bar.clone();
        btn.connect_clicked(move |_| bar.set_visible(false));
    }
    if let Some(btn) = find_named(&root, "confirm-yes").and_then(|w| w.downcast::<gtk::Button>().ok()) {
        let me_ref = Rc::clone(me);
        btn.connect_clicked(move |_| {
            me_ref.chrome.confirm_bar.set_visible(false);
            if let Ok(mut c) = Client::connect() {
                let _ = c.call(&Request::ClearUnpinned);
            }
            me_ref.invalidate_thumb_cache(None);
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

/// Best guess at the window's size before it has ever been shown.
///
/// The shell may measure the screen in real pixels while this window is
/// measured in scaled ones (a 4K screen at 200% is 3840 wide to the shell and
/// 1920 wide here). Using the shell's numbers unscaled put the very first
/// opening in the wrong place.
fn first_canvas_estimate(anchor: AnchorPos, mon_w: i32, mon_h: i32) -> (i32, i32) {
    let min_w = PANEL_W + MARGIN * 2;
    let min_h = PANEL_H + MARGIN * 2;
    if mon_w <= 0 || mon_h <= 0 {
        return (anchor.mon_w.max(min_w), anchor.mon_h.max(min_h));
    }
    // A panel or dock shrinks the work area on one side only, so the larger
    // of the two ratios is the true scale between the two measurements.
    let f = (anchor.mon_w as f64 / mon_w as f64).max(anchor.mon_h as f64 / mon_h as f64);
    let f = if f < 1.02 { 1.0 } else { f };
    (
        ((anchor.mon_w as f64 / f).round() as i32).max(min_w),
        ((anchor.mon_h as f64 / f).round() as i32).max(min_h),
    )
}

#[cfg(test)]
mod canvas_tests {
    use super::*;

    fn work(w: i32, h: i32) -> AnchorPos {
        AnchorPos {
            x: 0,
            y: 0,
            mon_x: 0,
            mon_y: 0,
            mon_w: w,
            mon_h: h,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Pointer,
        }
    }

    #[test]
    fn first_estimate_matches_the_real_window() {
        // 4K at 200% with a 92px taskbar: shell says 3840x2068, window is 1920x1034.
        assert_eq!(first_canvas_estimate(work(3840, 2068), 1920, 1080), (1920, 1034));
        // Same units on both sides: the work area is the window.
        assert_eq!(first_canvas_estimate(work(1920, 1034), 1920, 1080), (1920, 1034));
        // 4K at 125% in real pixels.
        assert_eq!(first_canvas_estimate(work(3840, 2068), 3072, 1728), (3072, 1654));
    }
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

fn render_preview_png(out_path: &str, is_dark: bool, emoji_mode: bool, settings_mode: bool) -> glib::ExitCode {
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

    let chrome = build_panel_chrome();
    chrome.panel.add_css_class("glass");
    chrome.panel.set_size_request(PANEL_W, PANEL_H);
    chrome.panel.set_margin_top(32);
    chrome.panel.set_margin_bottom(32);
    chrome.panel.set_margin_start(32);
    chrome.panel.set_margin_end(32);

    chrome.body_stack.set_transition_duration(0);
    if settings_mode {
        chrome.search_entry.set_visible(false);
        chrome.filter_scroll.set_visible(false);
        chrome.footer.set_visible(false);
        let view = settings_win::build_settings_view(
            settings.clone(),
            settings_win::SettingsCallbacks {
                on_back: Rc::new(|| {}),
                on_save: Rc::new(|_| {}),
                on_clear_unpinned: Rc::new(|| {}),
                on_wipe_all: Rc::new(|| {}),
                on_toast: Rc::new(|_| {}),
                on_get_sync_status: Rc::new(|| None),
                on_copy_pairing_code: Rc::new(|| Err("preview".into())),
                on_apply_pairing_code: Rc::new(|_| Err("preview".into())),
                on_sync_now: Rc::new(|| Err("preview".into())),
                on_reset_sync_key: Rc::new(|| Err("preview".into())),
            },
        );
        chrome.body_stack.add_named(&view, Some("subview"));
        chrome.body_stack.set_visible_child_name("subview");
    } else if emoji_mode {
        chrome.clip_mode_btn.remove_css_class("active");
        chrome.emoji_mode_btn.add_css_class("active");
        chrome.search_entry.set_placeholder_text(Some("Search emoji & symbols…"));
        chrome.subtitle_lbl.set_text("96 emoji & symbols");
        chrome.hint_lbl.set_text("Enter insert · Tab categories · Ctrl+Tab clips");
        chrome.clear_btn.set_visible(false);

        for (idx, cat) in EmojiCategory::ALL.iter().enumerate() {
            let b = gtk::Button::with_label(cat.label());
            b.add_css_class("filter-pill");
            if idx == 0 {
                b.add_css_class("active");
            }
            chrome.filter_strip.append(&b);
        }

        let flow = gtk::FlowBox::builder()
            .selection_mode(gtk::SelectionMode::None)
            .max_children_per_line(7)
            .min_children_per_line(7)
            .row_spacing(5)
            .column_spacing(5)
            .homogeneous(true)
            .halign(gtk::Align::Fill)
            .hexpand(true)
            .build();
        flow.add_css_class("emoji-grid");
        for (idx, ent) in emoji::ENTRIES.iter().take(64).enumerate() {
            let btn = gtk::Button::with_label(ent.glyph);
            btn.add_css_class("emoji-tile");
            if idx == 0 {
                btn.add_css_class("selected");
            }
            flow.insert(&btn, -1);
        }
        chrome.list_box.append(&flow);
    } else {
        chrome.subtitle_lbl.set_text("6 saved · 1 pinned");
        for (lbl, active) in [
            ("All", true),
            ("Pinned", false),
            ("Text", false),
            ("Images", false),
            ("Links", false),
            ("Code", false),
            ("Files", false),
            ("Colors", false),
        ] {
            let b = gtk::Button::with_label(lbl);
            b.add_css_class("filter-pill");
            if active {
                b.add_css_class("active");
            }
            chrome.filter_strip.append(&b);
        }

        let noop_cb = CardCallbacks {
            on_paste: Rc::new(|_, _| {}),
            on_copy_raw: Rc::new(|_| {}),
            on_edit: Rc::new(|_| {}),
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
            let card = build_card(item, idx, idx == 0, "", is_dark, tex, &noop_cb);
            chrome.list_box.append(&card);
        }
    }

    backdrop.append(&chrome.panel);
    win.set_child(Some(&backdrop));
    win.present();

    let ctx = glib::MainContext::default();
    let max_wait = std::time::Instant::now() + Duration::from_millis(1200);
    while std::time::Instant::now() < max_wait {
        while ctx.pending() {
            ctx.iteration(false);
        }
        if backdrop.width() > 0 && backdrop.height() > 0 {
            break;
        }
        std::thread::sleep(Duration::from_millis(12));
    }
    let settle = std::time::Instant::now() + Duration::from_millis(80);
    while std::time::Instant::now() < settle {
        while ctx.pending() {
            ctx.iteration(false);
        }
        std::thread::sleep(Duration::from_millis(10));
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

fn compute_cover_crop_and_size(
    src_w: i32,
    src_h: i32,
    target_w: i32,
    target_h: i32,
) -> Option<(i32, i32, i32, i32, i32, i32)> {
    if src_w <= 0 || src_h <= 0 || target_w <= 0 || target_h <= 0 {
        return None;
    }
    let src_ar = src_w as f64 / src_h as f64;
    let target_ar = target_w as f64 / target_h as f64;
    let (crop_x, crop_y, crop_w, crop_h) = if src_ar < target_ar {
        let ch = ((src_w as f64) / target_ar).round().clamp(1.0, src_h as f64) as i32;
        let cy = ((src_h - ch) / 2).max(0);
        (0, cy, src_w, ch)
    } else {
        let cw = ((src_h as f64) * target_ar).round().clamp(1.0, src_w as f64) as i32;
        let cx = ((src_w - cw) / 2).max(0);
        (cx, 0, cw, src_h)
    };

    let (out_w, out_h) = if crop_w > target_w || crop_h > target_h {
        (target_w.min(crop_w).max(1), target_h.min(crop_h).max(1))
    } else {
        (crop_w, crop_h)
    };
    Some((crop_x, crop_y, crop_w, crop_h, out_w, out_h))
}

/// A few bytes can declare a picture that needs gigabytes of memory to
/// draw, so the declared size is checked before anything is decoded.
fn image_is_safe_to_decode(path: &str) -> bool {
    const MAX_PIXELS: i64 = 64_000_000;
    match gdk_pixbuf::Pixbuf::file_info(path) {
        Some((_, w, h)) => w > 0 && h > 0 && i64::from(w) * i64::from(h) <= MAX_PIXELS,
        None => false,
    }
}

fn decode_crisp_thumbnail(path: &str, target_w: i32, target_h: i32) -> Option<(Vec<u8>, i32, i32, i32, bool)> {
    if !image_is_safe_to_decode(path) {
        return None;
    }
    let pb = gdk_pixbuf::Pixbuf::from_file(path).ok()?;
    let (cx, cy, cw, ch, ow, oh) =
        compute_cover_crop_and_size(pb.width(), pb.height(), target_w, target_h)?;
    let cropped_diff = cx != 0 || cy != 0 || cw != pb.width() || ch != pb.height();
    let final_pb = if ow < cw || oh < ch {
        let sub = pb.new_subpixbuf(cx, cy, cw, ch);
        sub.scale_simple(ow, oh, gdk_pixbuf::InterpType::Hyper)?
    } else if cropped_diff {
        let sub = pb.new_subpixbuf(cx, cy, cw, ch);
        sub.copy()?
    } else {
        pb
    };
    let w = final_pb.width();
    let h = final_pb.height();
    let stride = final_pb.rowstride();
    let has_alpha = final_pb.has_alpha();
    let pixels = final_pb.read_pixel_bytes().to_vec();
    Some((pixels, w, h, stride, has_alpha))
}

fn spawn_thumb_worker(thumb_epoch: Arc<AtomicU64>) -> mpsc::Sender<ThumbJob> {
    let (tx, rx) = mpsc::channel::<ThumbJob>();
    std::thread::spawn(move || {
        while let Ok(job) = rx.recv() {
            if job.epoch != thumb_epoch.load(Ordering::Relaxed) {
                continue;
            }
            let decoded = (|| -> Option<(Vec<u8>, i32, i32, i32, bool)> {
                let mut c = Client::connect().ok()?;
                let Reply::Item { image_file: Some(path), .. } = c.call(&Request::GetItem { id: job.id }).ok()? else {
                    return None;
                };
                if job.epoch != thumb_epoch.load(Ordering::Relaxed) {
                    return None;
                }
                decode_crisp_thumbnail(&path, job.target_w, job.target_h)
            })();

            let epoch = job.epoch;
            let bid = job.blob_id;
            glib::MainContext::default().invoke(move || {
                let tex = decoded.map(|(pixels, w, h, stride, has_alpha)| {
                    let fmt = if has_alpha {
                        gdk::MemoryFormat::R8g8b8a8
                    } else {
                        gdk::MemoryFormat::R8g8b8
                    };
                    let bytes = glib::Bytes::from_owned(pixels);
                    gdk::MemoryTexture::new(w, h, fmt, &bytes, stride as usize).upcast::<gdk::Texture>()
                });
                THUMB_DONE_CB.with(|cell| {
                    if let Some(cb) = cell.borrow().as_ref() {
                        cb(epoch, bid, tex);
                    }
                });
            });
        }
    });
    tx
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum TabAction {
    SwitchMode,
    NextPill,
    PrevPill,
}

fn resolve_tab_action(is_iso_left_tab: bool, ctrl: bool, shift: bool) -> TabAction {
    if ctrl {
        TabAction::SwitchMode
    } else if is_iso_left_tab || shift {
        TabAction::PrevPill
    } else {
        TabAction::NextPill
    }
}

fn step_wrap<T: Copy + PartialEq>(items: &[T], current: T, delta: isize) -> T {
    if items.is_empty() {
        return current;
    }
    let idx = items.iter().position(|&x| x == current).unwrap_or(0) as isize;
    let next = (idx + delta).rem_euclid(items.len() as isize) as usize;
    items[next]
}

fn scroll_filter_pill_into_view(scroll: &gtk::ScrolledWindow, strip: &gtk::Box, btn: &gtk::Button) {
    let scroll = scroll.clone();
    let strip = strip.clone();
    let btn = btn.clone();
    glib::idle_add_local_once(move || {
        let Some(bounds) = btn.compute_bounds(&strip) else { return };
        let adj = scroll.hadjustment();
        let page = adj.page_size();
        if page <= 0.0 {
            return;
        }
        let cur = adj.value();
        let left = bounds.x() as f64;
        let right = (bounds.x() + bounds.width()) as f64;
        let pad = 8.0;
        let target = if left - pad < cur {
            (left - pad).max(adj.lower())
        } else if right + pad > cur + page {
            (right + pad - page).min((adj.upper() - page).max(adj.lower()))
        } else {
            return;
        };
        adj.set_value(target);
    });
}

fn should_skip_clip_reload(
    showing_clips: bool,
    same_query: bool,
    items_equal: bool,
    has_children: bool,
) -> bool {
    showing_clips && same_query && items_equal && has_children
}

#[cfg(test)]
mod tests {
    use super::{
        TabAction, compute_cover_crop_and_size, resolve_tab_action, should_skip_clip_reload,
        step_wrap,
    };
    use clipv_proto::FilterKind;

    #[test]
    fn resolve_tab_action_handles_tab_shift_tab_and_ctrl_tab() {
        assert_eq!(resolve_tab_action(false, false, false), TabAction::NextPill);
        assert_eq!(resolve_tab_action(false, false, true), TabAction::PrevPill);
        assert_eq!(resolve_tab_action(true, false, true), TabAction::PrevPill);
        assert_eq!(resolve_tab_action(true, false, false), TabAction::PrevPill);
        assert_eq!(resolve_tab_action(false, true, false), TabAction::SwitchMode);
        assert_eq!(resolve_tab_action(false, true, true), TabAction::SwitchMode);
        assert_eq!(resolve_tab_action(true, true, true), TabAction::SwitchMode);
    }

    #[test]
    fn step_wrap_cycles_filters_forward_and_backward() {
        let items = [FilterKind::All, FilterKind::Pinned, FilterKind::Text, FilterKind::Images];
        assert_eq!(step_wrap(&items, FilterKind::All, 1), FilterKind::Pinned);
        assert_eq!(step_wrap(&items, FilterKind::Images, 1), FilterKind::All);
        assert_eq!(step_wrap(&items, FilterKind::All, -1), FilterKind::Images);
        assert_eq!(step_wrap(&items, FilterKind::Pinned, -1), FilterKind::All);
        assert_eq!(step_wrap(&items, FilterKind::Code, 1), FilterKind::Pinned);
    }

    #[test]
    fn never_skips_reload_when_returning_from_emoji_grid() {
        assert!(!should_skip_clip_reload(false, true, true, true));
        assert!(!should_skip_clip_reload(true, false, true, true));
        assert!(!should_skip_clip_reload(true, true, false, true));
        assert!(!should_skip_clip_reload(true, true, true, false));
        assert!(should_skip_clip_reload(true, true, true, true));
    }

    #[test]
    fn cover_crop_fills_hidpi_card_and_never_upscales_small_images() {
        // 4K 16:9 screenshot -> full width center strip, exact 808x148 crisp output
        let (cx, cy, cw, ch, ow, oh) = compute_cover_crop_and_size(3840, 2160, 808, 148).unwrap();
        assert_eq!((cx, cw, ow, oh), (0, 3840, 808, 148));
        assert!(cy > 0 && ch < 2160);

        // Portrait screenshot -> full 1080 width center strip, crisp 808x148 output
        let (cx, cy, cw, ch, ow, oh) = compute_cover_crop_and_size(1080, 1920, 808, 148).unwrap();
        assert_eq!((cx, cw, ow, oh), (0, 1080, 808, 148));
        assert!(cy > 0 && ch < 1920);

        // Square screenshot -> crisp 808x148 output
        let (_, _, cw, _, ow, oh) = compute_cover_crop_and_size(1000, 1000, 808, 148).unwrap();
        assert_eq!((cw, ow, oh), (1000, 808, 148));

        // Ultra-wide -> horizontal center crop at full height
        let (cx, cy, cw, ch, ow, oh) = compute_cover_crop_and_size(2400, 200, 808, 148).unwrap();
        assert_eq!((cy, ch, ow, oh), (0, 200, 808, 148));
        assert!(cx > 0 && cw < 2400);

        // Tiny image -> center-cropped without upscaling
        let (_, _, cw, ch, ow, oh) = compute_cover_crop_and_size(300, 100, 808, 148).unwrap();
        assert_eq!((ow, oh), (cw, ch));
        assert!(ow <= 300 && oh <= 100);
    }
}
