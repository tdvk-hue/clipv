use clipv_proto::{AnchorPos, AnchorSource, PasteMode};
use gtk::prelude::*;
use gtk::{gio, glib};
use std::cell::RefCell;
use std::process::Command;
use std::rc::Rc;

const BUS: &str = "local.ClipV.Shell";
const PATH: &str = "/local/ClipV/Shell";

#[derive(Clone)]
pub struct ShellBridge {
    bus: Option<gio::DBusConnection>,
}

impl ShellBridge {
    pub fn new(app: &gtk::Application) -> Self {
        Self {
            bus: app.dbus_connection(),
        }
    }

    pub fn get_anchor(&self) -> Option<AnchorPos> {
        if crate::hypr::active() {
            return crate::hypr::get_anchor();
        }
        let Some(bus) = self.bus.as_ref() else {
            if std::env::var_os("CLIPV_DEBUG").is_some() {
                eprintln!("clipv-ui: get_anchor: no dbus connection");
            }
            return None;
        };
        let call = |method: &str, ty: &str| {
            bus.call_sync(
                Some(BUS),
                PATH,
                BUS,
                method,
                None,
                Some(glib::VariantTy::new(ty).unwrap()),
                gio::DBusCallFlags::NO_AUTO_START,
                800,
                gio::Cancellable::NONE,
            )
        };
        // Newer shell helper also reports how tall the text line is. A helper
        // loaded before an update only knows the older call.
        let (x, y, caret_h, focus_x, focus_w, mon_x, mon_y, mon_w, mon_h, scale, src) = match call("GetAnchorRect", "(iiiiiiiiiis)") {
            Ok(r) => match r.get::<(i32, i32, i32, i32, i32, i32, i32, i32, i32, i32, String)>() {
                Some(t) => t,
                None => return None,
            },
            Err(e) if e.matches(gio::IOErrorEnum::TimedOut) => return None,
            Err(_) => match call("GetAnchor", "(iiiiiiis)") {
                Ok(r) => match r.get::<(i32, i32, i32, i32, i32, i32, i32, String)>() {
                    Some((x, y, mx, my, mw, mh, sc, src)) => (x, y, 0, 0, 0, mx, my, mw, mh, sc, src),
                    None => return None,
                },
                Err(e) => {
                    if std::env::var_os("CLIPV_DEBUG").is_some() {
                        eprintln!("clipv-ui: GetAnchor D-Bus failed: {e}");
                    }
                    return None;
                }
            },
        };
        if std::env::var_os("CLIPV_DEBUG").is_some() {
            eprintln!("clipv-ui: GetAnchor => x={x} y={y} caret_h={caret_h} mon=({mon_x},{mon_y} {mon_w}x{mon_h}) scale={scale} src={src}");
        }
        let source = match src.as_str() {
            "caret" => AnchorSource::Caret,
            "pointer" => AnchorSource::Pointer,
            _ => AnchorSource::Center,
        };
        Some(AnchorPos {
            x,
            y,
            mon_x,
            mon_y,
            mon_w,
            mon_h,
            caret_h: caret_h.max(0),
            focus_x,
            focus_w: focus_w.max(0),
            source,
        })
    }

    pub fn set_glass(&self, panes: &[(f64, f64, f64, f64, f64, f64)], done: impl FnOnce(bool) + 'static) {
        if crate::hypr::active() {
            // Hyprland blurs behind the pane itself (see `hypr::HYPR_CSS`); nothing to place.
            done(!panes.is_empty());
            return;
        }
        let Some(bus) = &self.bus else {
            done(false);
            return;
        };
        bus.call(
            Some(BUS),
            PATH,
            BUS,
            "SetGlass",
            Some(&(panes.to_vec(),).to_variant()),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            600,
            gio::Cancellable::NONE,
            move |r| done(r.is_ok()),
        );
    }

    pub fn paste_item(
        &self,
        mime: &str,
        content_or_path: &str,
        is_file_path: bool,
        paste_mode: PasteMode,
    ) {
        if crate::hypr::active() {
            crate::hypr::paste_item(mime, content_or_path, is_file_path, paste_mode);
            return;
        }
        if let Some(bus) = &self.bus {
            let args_mode = (
                mime.to_string(),
                content_or_path.to_string(),
                is_file_path,
                paste_mode.as_str().to_string(),
            )
                .to_variant();
            if bus
                .call_sync(
                    Some(BUS),
                    PATH,
                    BUS,
                    "PasteItemMode",
                    Some(&args_mode),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    600,
                    gio::Cancellable::NONE,
                )
                .is_ok()
            {
                return;
            }
            let args_legacy = (
                mime.to_string(),
                content_or_path.to_string(),
                is_file_path,
                paste_mode != PasteMode::CopyOnly,
            )
                .to_variant();
            if bus
                .call_sync(
                    Some(BUS),
                    PATH,
                    BUS,
                    "PasteItem",
                    Some(&args_legacy),
                    None,
                    gio::DBusCallFlags::NO_AUTO_START,
                    600,
                    gio::Cancellable::NONE,
                )
                .is_ok()
            {
                return;
            }
        }
        // Fallback when GNOME extension is not yet reloaded in the current session.
        fallback_wl_copy(mime, content_or_path, is_file_path);
    }

    pub fn refocus_and_paste(&self, paste_mode: PasteMode) -> bool {
        if crate::hypr::active() {
            return crate::hypr::refocus_and_paste(paste_mode);
        }
        let Some(bus) = &self.bus else {
            return false;
        };
        let args_mode = (paste_mode.as_str().to_string(),).to_variant();
        if bus
            .call_sync(
                Some(BUS),
                PATH,
                BUS,
                "RefocusAndPasteMode",
                Some(&args_mode),
                None,
                gio::DBusCallFlags::NO_AUTO_START,
                600,
                gio::Cancellable::NONE,
            )
            .is_ok()
        {
            return true;
        }
        let args_legacy = (paste_mode != PasteMode::CopyOnly,).to_variant();
        bus.call_sync(
            Some(BUS),
            PATH,
            BUS,
            "RefocusAndPaste",
            Some(&args_legacy),
            None,
            gio::DBusCallFlags::NO_AUTO_START,
            600,
            gio::Cancellable::NONE,
        )
        .is_ok()
    }
}

fn fallback_wl_copy(mime: &str, content_or_path: &str, is_file_path: bool) {
    if is_file_path {
        if let Ok(bytes) = std::fs::read(content_or_path) {
            if let Ok(mut child) = Command::new("wl-copy")
                .args(["--type", mime])
                .stdin(std::process::Stdio::piped())
                .spawn()
            {
                if let Some(mut stdin) = child.stdin.take() {
                    use std::io::Write;
                    let _ = stdin.write_all(&bytes);
                }
            }
        }
    } else if let Ok(mut child) = Command::new("wl-copy")
        .args(["--type", mime])
        .stdin(std::process::Stdio::piped())
        .spawn()
    {
        if let Some(mut stdin) = child.stdin.take() {
            use std::io::Write;
            let _ = stdin.write_all(content_or_path.as_bytes());
        }
    }
}

pub struct GlassTracker {
    shell: ShellBridge,
    window: gtk::Window,
    pane: gtk::Widget,
    radius: f64,
    sent: Rc<RefCell<Vec<(f64, f64, f64, f64, f64, f64)>>>,
    painted: RefCell<Option<(gtk::gdk::FrameClock, glib::SignalHandlerId)>>,
}

impl GlassTracker {
    pub fn new(shell: ShellBridge, window: &impl IsA<gtk::Window>, pane: &impl IsA<gtk::Widget>, radius: f64) -> Rc<Self> {
        Rc::new(Self {
            shell,
            window: window.clone().upcast(),
            pane: pane.clone().upcast(),
            radius,
            sent: Rc::default(),
            painted: RefCell::default(),
        })
    }

    fn current_rects(&self) -> Vec<(f64, f64, f64, f64, f64, f64)> {
        if !self.pane.is_visible() || self.pane.opacity() < 0.5 {
            return Vec::new();
        }
        let Some(b) = self.pane.compute_bounds(&self.window) else {
            return Vec::new();
        };
        let (ox, oy) = self.window.surface_transform();
        vec![(
            b.x() as f64 + ox,
            b.y() as f64 + oy,
            b.width() as f64,
            b.height() as f64,
            self.radius,
            1.0,
        )]
    }

    fn send(self: &Rc<Self>, rects: Vec<(f64, f64, f64, f64, f64, f64)>) {
        let same = {
            let prev = self.sent.borrow();
            prev.len() == rects.len()
                && prev.iter().zip(&rects).all(|(a, b)| {
                    (a.0 - b.0).abs() < 0.5
                        && (a.1 - b.1).abs() < 0.5
                        && (a.2 - b.2).abs() < 0.5
                        && (a.3 - b.3).abs() < 0.5
                        && (a.4 - b.4).abs() < 0.5
                        && (a.5 - b.5).abs() < 0.015
                })
        };
        if same {
            return;
        }
        *self.sent.borrow_mut() = rects.clone();
        let pane = self.pane.clone();
        self.shell.set_glass(&rects, move |ok| {
            if ok {
                pane.add_css_class("glass");
            } else {
                pane.remove_css_class("glass");
            }
        });
    }

    /// Where the pane is about to be drawn (`x, y, w, h` in window
    /// coordinates). Its measured bounds still describe the previous frame, so
    /// using them would put the blur in the old spot for a moment.
    fn rects_at(&self, (x, y, w, h): (f64, f64, f64, f64)) -> Vec<(f64, f64, f64, f64, f64, f64)> {
        if !self.pane.is_visible() || self.pane.opacity() < 0.5 {
            return Vec::new();
        }
        let (ox, oy) = self.window.surface_transform();
        vec![(x + ox, y + oy, w, h, self.radius, 1.0)]
    }

    pub fn start(self: &Rc<Self>, upcoming: (f64, f64, f64, f64)) {
        self.sent.borrow_mut().clear();
        let r = self.rects_at(upcoming);
        if !r.is_empty() {
            self.send(r);
        }
        if self.painted.borrow().is_some() {
            return;
        }
        if let Some(clock) = self.window.frame_clock() {
            let weak = Rc::downgrade(self);
            let id = clock.connect_after_paint(move |_| {
                if let Some(me) = weak.upgrade() {
                    let r = me.current_rects();
                    me.send(r);
                }
            });
            *self.painted.borrow_mut() = Some((clock, id));
        }
    }

    pub fn refresh(self: &Rc<Self>) {
        let r = self.current_rects();
        if !r.is_empty() {
            self.send(r);
        }
    }

    /// Sends the blur to where the pane is moving, in step with the move.
    pub fn refresh_at(self: &Rc<Self>, upcoming: (f64, f64, f64, f64)) {
        let r = self.rects_at(upcoming);
        if !r.is_empty() {
            self.send(r);
        }
    }

    pub fn stop(&self) {
        if let Some((clock, id)) = self.painted.borrow_mut().take() {
            clock.disconnect(id);
        }
        self.sent.borrow_mut().clear();
        self.shell.set_glass(&[], |_| {});
    }
}
