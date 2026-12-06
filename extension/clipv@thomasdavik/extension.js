import Clutter from 'gi://Clutter';
import Gio from 'gi://Gio';
import GLib from 'gi://GLib';
import Meta from 'gi://Meta';
import Shell from 'gi://Shell';
import St from 'gi://St';

import {Extension} from 'resource:///org/gnome/shell/extensions/extension.js';
import * as IBusManager from 'resource:///org/gnome/shell/misc/ibusManager.js';
import * as Main from 'resource:///org/gnome/shell/ui/main.js';

import {Glass} from './glass.js';

const BUS_NAME = 'local.ClipV.Shell';
const OBJECT_PATH = '/local/ClipV/Shell';
const UI_APP_ID = 'local.clipv.ui';
const UI_APP_PATH = '/local/clipv/ui';
const SCHEMA = 'org.gnome.shell.extensions.clipv';
const PREWARM_DELAY_S = 2;
const CARET_STALE_US = 8_000_000;

const MAX_TEXT_CHARS = 4_000_000;
const MAX_IMAGE_BYTES = 100 * 1024 * 1024;

const IMAGE_MIMES = ['image/png', 'image/jpeg', 'image/webp', 'image/gif', 'image/bmp'];
const TERMINAL_MARKERS = [
    'ptyxis', 'gnome-terminal', 'kgx', 'console', 'alacritty',
    'kitty', 'wezterm', 'foot', 'konsole', 'terminator', 'tilix', 'ghostty',
    'xfce4-terminal', 'urxvt', 'xterm',
];

const IFACE = `
<node>
  <interface name="local.ClipV.Shell">
    <method name="GetAnchor">
      <arg type="i" direction="out" name="x"/>
      <arg type="i" direction="out" name="y"/>
      <arg type="i" direction="out" name="mon_x"/>
      <arg type="i" direction="out" name="mon_y"/>
      <arg type="i" direction="out" name="mon_w"/>
      <arg type="i" direction="out" name="mon_h"/>
      <arg type="i" direction="out" name="scale"/>
      <arg type="s" direction="out" name="source"/>
    </method>
    <method name="GetAnchorRect">
      <arg type="i" direction="out" name="x"/>
      <arg type="i" direction="out" name="y"/>
      <arg type="i" direction="out" name="caret_h"/>
      <arg type="i" direction="out" name="focus_x"/>
      <arg type="i" direction="out" name="focus_w"/>
      <arg type="i" direction="out" name="mon_x"/>
      <arg type="i" direction="out" name="mon_y"/>
      <arg type="i" direction="out" name="mon_w"/>
      <arg type="i" direction="out" name="mon_h"/>
      <arg type="i" direction="out" name="scale"/>
      <arg type="s" direction="out" name="source"/>
    </method>
    <method name="SetGlass">
      <arg type="a(dddddd)" direction="in" name="panes"/>
    </method>
    <method name="PasteItem">
      <arg type="s" direction="in" name="mime"/>
      <arg type="s" direction="in" name="content_or_path"/>
      <arg type="b" direction="in" name="is_file_path"/>
      <arg type="b" direction="in" name="auto_paste"/>
    </method>
    <method name="PasteItemMode">
      <arg type="s" direction="in" name="mime"/>
      <arg type="s" direction="in" name="content_or_path"/>
      <arg type="b" direction="in" name="is_file_path"/>
      <arg type="s" direction="in" name="paste_mode"/>
    </method>
    <method name="RefocusAndPaste">
      <arg type="b" direction="in" name="auto_paste"/>
    </method>
    <method name="RefocusAndPasteMode">
      <arg type="s" direction="in" name="paste_mode"/>
    </method>
  </interface>
</node>`;

export default class ClipVBridge extends Extension {
    enable() {
        this._settings = this.getSettings(SCHEMA);
        this._glass = new Glass(this._settings);
        this._uiOwner = null;
        this._lastFocusWin = null;
        this._lastCaret = null;
        this._lastCaretUs = 0;
        this._caretWin = null;
        this._textInputActive = false;
        this._ibusTextActive = false;
        this._textInputWin = null;
        this._targetWritable = false;
        this._virtualKeyboard = null;
        this._suppressUntilUs = 0;
        this._pasteTimerId = 0;
        this._pasteTimeoutId = 0;
        this._pasteFocusSignalId = 0;
        this._pasteReleaseTimerId = 0;
        this._heldKeys = [];
        this._prewarmId = 0;
        this._seq = 0;

        this._runtimeDir = GLib.build_filenamev([GLib.get_user_runtime_dir(), 'clipv']);
        this._incomingDir = GLib.build_filenamev([this._runtimeDir, 'incoming']);
        this._sockPath = GLib.build_filenamev([this._runtimeDir, 'daemon.sock']);
        GLib.mkdir_with_parents(this._incomingDir, 0o700);

        this._dbus = Gio.DBusExportedObject.wrapJSObject(IFACE, this);
        this._dbus.export(Gio.DBus.session, OBJECT_PATH);
        this._nameId = Gio.bus_own_name(
            Gio.BusType.SESSION,
            BUS_NAME,
            Gio.BusNameOwnerFlags.NONE,
            null, null, null,
        );

        this._watchId = Gio.bus_watch_name(
            Gio.BusType.SESSION,
            UI_APP_ID,
            Gio.BusNameWatcherFlags.NONE,
            (_c, _name, owner) => {
                this._uiOwner = owner;
            },
            () => {
                this._uiOwner = null;
                this._glass?.setRects([]);
            },
        );

        // Track UI popup window to hide from taskbar/Alt+Tab and attach glass,
        // and clear stale caret coordinates whenever focus switches windows.
        global.display.connectObject(
            'window-created', (_d, win) => this._trackWindow(win),
            'notify::focus-window', () => {
                const w = global.display.focus_window;
                const id = w?.get_gtk_application_id?.() ?? w?.get_wm_class?.() ?? '';
                if (w && id !== UI_APP_ID) {
                    this._lastFocusWin = w;
                    if (this._textInputWin && this._textInputWin !== w) {
                        this._ibusTextActive = false;
                        this._textInputWin = null;
                    }
                    if (this._caretWin !== w) {
                        this._lastCaret = null;
                        this._caretWin = null;
                        this._textInputActive = false;
                        this._caretSticky = false;
                    } else if (this._lastCaret && this._caretUsedForPopup) {
                        // Back from the popup to the same text: the caret is
                        // where it was, so the next opening uses it again.
                        this._lastCaretUs = GLib.get_monotonic_time();
                        this._caretSticky = true;
                    }
                    this._caretUsedForPopup = false;
                }
            },
            this,
        );
        global.get_window_actors().forEach(a => this._trackWindow(a.meta_window));

        // Dual GNOME 51 caret tracker: Wayland text-input (Main.inputMethod) +
        // XWayland / IBus fallback (IBusManager.getIBusManager()).
        Main.inputMethod.connectObject('cursor-location-changed', (_im, rect) => {
            // The popup's own search box has a caret too. Taking that for the
            // user's typing position made the next opening land somewhere else.
            if (this._uiHasFocus()) {
                this._imRectIsOurs = true;
                return;
            }
            this._imRectIsOurs = false;
            this._caretSticky = false;
            const r = this._extractRect(rect);
            if (r) {
                this._lastCaret = r;
                this._lastCaretUs = GLib.get_monotonic_time();
                this._caretWin = global.display.focus_window;
                this._textInputActive = true;
            }
        }, this);

        this._ibusManager = IBusManager.getIBusManager();
        this._ibusManager.connectObject(
            'set-cursor-location', (_mgr, rect) => {
                if (Main.inputMethod.currentFocus || this._uiHasFocus())
                    return;
                this._caretSticky = false;
                const r = this._extractRect(rect);
                if (r) {
                    this._lastCaret = r;
                    this._lastCaretUs = GLib.get_monotonic_time();
                    this._caretWin = global.display.focus_window;
                    this._textInputActive = true;
                    this._ibusTextActive = true;
                    this._textInputWin = this._caretWin;
                }
            },
            'focus-in', () => {
                if (this._uiHasFocus())
                    return;
                this._textInputActive = true;
                this._ibusTextActive = true;
                this._textInputWin = global.display.focus_window;
            },
            'focus-out', () => {
                // Losing focus to our own popup is not the user leaving the text.
                if (this._uiHasFocus())
                    return;
                this._caretSticky = false;
                this._textInputActive = false;
                this._ibusTextActive = false;
                this._textInputWin = null;
                this._lastCaret = null;
                this._caretWin = null;
            },
            this,
        );

        // Event-driven Wayland clipboard capture.
        const selection = global.display.get_selection();
        selection.connectObject('owner-changed', (_sel, type, _source) => {
            if (type === Meta.SelectionType.SELECTION_CLIPBOARD)
                this._onClipboardChanged();
        }, this);

        // Global Super+V shortcut (unique name avoids colliding with ai-launcher's toggle-shortcut).
        Main.wm.addKeybinding(
            'clipv-toggle-shortcut',
            this._settings,
            Meta.KeyBindingFlags.IGNORE_AUTOREPEAT,
            Shell.ActionMode.NORMAL | Shell.ActionMode.OVERVIEW,
            () => this._toggleUi(),
        );
        this._clearFallbackCustomShortcut();

        if (!this._prewarmed) {
            this._prewarmId = GLib.timeout_add_seconds(GLib.PRIORITY_LOW, PREWARM_DELAY_S, () => {
                this._prewarmed = true;
                this._prewarmId = 0;
                if (this._settings?.get_boolean('keep-resident'))
                    this._startUi(['--background']);
                return GLib.SOURCE_REMOVE;
            });
        }
    }

    disable() {
        Main.wm.removeKeybinding('clipv-toggle-shortcut');
        if (this._prewarmId) {
            GLib.source_remove(this._prewarmId);
            this._prewarmId = 0;
        }
        this._cancelPendingPaste();
        this._flushPendingKeyRelease();
        this._virtualKeyboard = null;
        Main.inputMethod.disconnectObject(this);
        this._ibusManager?.disconnectObject(this);
        this._ibusManager = null;
        global.display.get_selection().disconnectObject(this);
        global.display.disconnectObject(this);
        global.get_window_actors().forEach(a => a.meta_window.disconnectObject(this));
        this._glass?.destroy();
        this._glass = null;
        this._settings = null;
        this._lastFocusWin = null;
        this._caretWin = null;
        this._textInputWin = null;
        this._lastCaret = null;
        this._uiOwner = null;
        if (this._nameId) {
            Gio.bus_unown_name(this._nameId);
            this._nameId = 0;
        }
        if (this._watchId) {
            Gio.bus_unwatch_name(this._watchId);
            this._watchId = 0;
        }
        this._dbus?.unexport();
        this._dbus = null;
    }

    _clearFallbackCustomShortcut() {
        try {
            const kbPath = '/org/gnome/settings-daemon/plugins/media-keys/custom-keybindings/clipv/';
            const mediaKeys = new Gio.Settings({schema_id: 'org.gnome.settings-daemon.plugins.media-keys'});
            const list = mediaKeys.get_strv('custom-keybindings');
            if (list.includes(kbPath))
                mediaKeys.set_strv('custom-keybindings', list.filter(p => p !== kbPath));
        } catch { /* ignore */ }
    }

    _uiProgram() {
        const candidates = [
            GLib.find_program_in_path('clipv-ui'),
            GLib.build_filenamev([GLib.get_home_dir(), '.local', 'bin', 'clipv-ui']),
        ];
        return candidates.find(p => p && GLib.file_test(p, GLib.FileTest.IS_EXECUTABLE)) ?? null;
    }

    _startUi(args = []) {
        const program = this._uiProgram();
        if (!program) {
            console.warn('ClipV: clipv-ui binary not found');
            return;
        }
        try {
            Gio.Subprocess.new([program, ...args], Gio.SubprocessFlags.NONE);
        } catch (e) {
            console.warn(`ClipV: failed to launch clipv-ui: ${e.message}`);
        }
    }

    _toggleUi() {
        const focusWin = global.display.focus_window;
        const focusId = focusWin?.get_gtk_application_id?.() ?? focusWin?.get_wm_class() ?? '';
        if (focusWin && focusId !== UI_APP_ID)
            this._captureTargetContext(focusWin);

        Gio.DBus.session.call(
            UI_APP_ID,
            UI_APP_PATH,
            'org.freedesktop.Application',
            'Activate',
            new GLib.Variant('(a{sv})', [{}]),
            null,
            Gio.DBusCallFlags.NO_AUTO_START,
            1000,
            null,
            (conn, res) => {
                try {
                    conn.call_finish(res);
                } catch (e) {
                    if (e.matches(Gio.DBusError, Gio.DBusError.SERVICE_UNKNOWN) ||
                        e.matches(Gio.DBusError, Gio.DBusError.NAME_HAS_NO_OWNER))
                        this._startUi([]);
                }
            },
        );
    }

    _trackWindow(win) {
        const check = () => {
            const id = win.get_gtk_application_id?.() ?? win.get_wm_class();
            if (!id)
                return;
            win.disconnectObject(this);
            if (id !== UI_APP_ID)
                return;
            if (!win.is_skip_taskbar())
                win.hide_from_window_list();
            // GNOME grows every new window out of the bottom centre of the
            // screen. On this full-screen see-through window that made the
            // panel fly in from there before settling where it belongs.
            const actor = win.get_compositor_private();
            if (actor)
                Main.wm.skipNextEffect(actor);
            this._moveToAnchorMonitor(win);
            this._glass?.setWindow(win);
            Main.activateWindow(win, global.display.get_current_time_roundtrip());
        };
        win.connectObject('notify::wm-class', check, 'notify::gtk-application-id', check, this);
        check();
    }

    // With two screens, the popup must open on the screen its anchor is on,
    // or the position worked out for that screen lands on the wrong one.
    _moveToAnchorMonitor(win) {
        const idx = this._anchorMonIdx;
        if (!Number.isInteger(idx) || idx < 0 || idx >= Main.layoutManager.monitors.length)
            return;
        if (GLib.get_monotonic_time() - (this._anchorUs ?? 0) > 2_000_000)
            return;
        try {
            if (win.get_monitor() !== idx)
                win.move_to_monitor(idx);
        } catch { /* window went away */ }
    }

    _getNameOwner(name) {
        return new Promise(resolve => {
            Gio.DBus.session.call(
                'org.freedesktop.DBus',
                '/org/freedesktop/DBus',
                'org.freedesktop.DBus',
                'GetNameOwner',
                new GLib.Variant('(s)', [name]),
                new GLib.VariantType('(s)'),
                Gio.DBusCallFlags.NONE,
                500,
                null,
                (conn, res) => {
                    try {
                        const [owner] = conn.call_finish(res).deepUnpack();
                        resolve(owner || null);
                    } catch {
                        resolve(null);
                    }
                },
            );
        });
    }

    async _ensureAllowed(invocation) {
        const sender = invocation.get_sender();
        if (this._uiOwner && sender === this._uiOwner)
            return true;
        const owner = await this._getNameOwner(UI_APP_ID);
        if (owner)
            this._uiOwner = owner;
        if (this._uiOwner && sender === this._uiOwner)
            return true;
        invocation.return_dbus_error('org.freedesktop.DBus.Error.AccessDenied', 'Only ClipV UI may call this');
        return false;
    }

    _extractRect(rect) {
        if (!rect)
            return null;
        const x = typeof rect.get_x === 'function' ? rect.get_x() : (rect.origin?.x ?? rect.x);
        const y = typeof rect.get_y === 'function' ? rect.get_y() : (rect.origin?.y ?? rect.y);
        const w = typeof rect.get_width === 'function' ? rect.get_width() : (rect.size?.width ?? rect.width ?? 0);
        const h = typeof rect.get_height === 'function' ? rect.get_height() : (rect.size?.height ?? rect.height ?? 0);
        if (!Number.isFinite(x) || !Number.isFinite(y))
            return null;
        if (x >= 0 && x <= 2 && y >= 0 && y <= 2)
            return null;
        return {x, y, w: Number.isFinite(w) ? w : 0, h: Number.isFinite(h) ? h : 0};
    }

    _uiHasFocus() {
        const w = global.display.focus_window;
        return (w?.get_gtk_application_id?.() ?? w?.get_wm_class?.() ?? '') === UI_APP_ID;
    }

    _resolveCaret(focusWin) {
        const nowUs = GLib.get_monotonic_time();
        const sticky = this._caretSticky && this._lastCaret &&
            (nowUs - this._lastCaretUs) < CARET_STALE_US;
        const hasActiveInput = Boolean(Main.inputMethod.currentFocus) || this._textInputActive;
        if (!hasActiveInput && !sticky)
            return null;

        let rect = null;
        if (this._lastCaret && (nowUs - this._lastCaretUs) < CARET_STALE_US &&
            (!this._caretWin || !focusWin || this._caretWin === focusWin)) {
            rect = this._lastCaret;
        } else if (Main.inputMethod.currentFocus && Main.inputMethod._cursorRect && !this._imRectIsOurs) {
            rect = this._extractRect(Main.inputMethod._cursorRect);
        } else {
            rect = this._extractRect(this._ibusManager?._candidatePopup?._dummyCursor);
        }

        if (!rect)
            return null;
        const {x, y, h} = rect;
        if (!Number.isFinite(x) || !Number.isFinite(y) || (x >= 0 && x <= 2 && y >= 0 && y <= 2))
            return null;

        if (focusWin && (focusWin.get_gtk_application_id?.() ?? focusWin.get_wm_class() ?? '') !== UI_APP_ID) {
            const frame = focusWin.get_frame_rect();
            const pad = 24;
            if (x < frame.x - pad || x > frame.x + frame.width + pad ||
                y < frame.y - pad || y > frame.y + frame.height + pad)
                return null;
        }

        const lineH = Math.max(h || 0, 18);
        return {x: Math.round(x), y: Math.round(y + lineH), h: Math.round(lineH)};
    }

    // Where the popup should open: the text caret if the focused app reports
    // one, otherwise the pointer. `y` is the bottom of the text line and `h`
    // its height (0 for a pointer), in the same coordinates as the work area.
    _resolveAnchor() {
        const curFocus = global.display.focus_window;
        const curFocusId = curFocus?.get_gtk_application_id?.() ?? curFocus?.get_wm_class?.() ?? '';
        if (curFocus && curFocusId !== UI_APP_ID)
            this._captureTargetContext(curFocus);

        const focusWin = this._lastFocusWin ?? curFocus;
        const caret = this._resolveCaret(focusWin);
        let x, y, h = 0, source;
        if (caret) {
            x = caret.x;
            y = caret.y;
            h = caret.h;
            source = 'caret';
            this._caretUsedForPopup = true;
        } else {
            const [px, py] = global.get_pointer();
            x = Math.round(px);
            y = Math.round(py);
            source = 'pointer';
        }

        let monIdx = global.display.get_current_monitor();
        const nMon = Main.layoutManager.monitors.length;
        for (let i = 0; i < nMon; i++) {
            const g = Main.layoutManager.monitors[i];
            if (x >= g.x && x < g.x + g.width && y >= g.y && y < g.y + g.height) {
                monIdx = i;
                break;
            }
        }
        // Remembered so the popup window is put on the same screen as the anchor.
        this._anchorMonIdx = monIdx;
        this._anchorUs = GLib.get_monotonic_time();

        const work = Main.layoutManager.getWorkAreaForMonitor(monIdx);
        const scale = Math.round(global.display.get_monitor_scale(monIdx) * 100);
        // The window being typed in, so the popup can stay over it.
        let fx = 0, fw = 0;
        try {
            const frame = focusWin?.get_frame_rect?.();
            if (frame && frame.width > 0) {
                fx = frame.x;
                fw = frame.width;
            }
        } catch { /* window went away */ }
        return {x, y, h, fx, fw, work, scale, source};
    }

    async GetAnchorAsync(_params, invocation) {
        if (!await this._ensureAllowed(invocation))
            return;
        const {x, y, work, scale, source} = this._resolveAnchor();
        invocation.return_value(new GLib.Variant('(iiiiiiis)', [
            x, y, work.x, work.y, work.width, work.height, scale, source,
        ]));
    }

    async GetAnchorRectAsync(_params, invocation) {
        if (!await this._ensureAllowed(invocation))
            return;
        const {x, y, h, fx, fw, work, scale, source} = this._resolveAnchor();
        invocation.return_value(new GLib.Variant('(iiiiiiiiiis)', [
            x, y, h, fx, fw, work.x, work.y, work.width, work.height, scale, source,
        ]));
    }

    async SetGlassAsync([panes], invocation) {
        if (!await this._ensureAllowed(invocation))
            return;
        this._glass?.setRects(panes);
        invocation.return_value(null);
    }

    _isTerminalWindow(win) {
        if (!win)
            return false;
        const tracker = Shell.WindowTracker.get_default();
        const appId = (
            (tracker.get_window_app(win)?.get_id?.() ?? '') + ' ' +
            (win.get_gtk_application_id?.() ?? '') + ' ' +
            (win.get_wm_class?.() ?? '')
        ).toLowerCase();
        return TERMINAL_MARKERS.some(m => appId.includes(m));
    }

    _captureTargetContext(win) {
        if (!win) {
            this._targetWritable = false;
            return;
        }
        this._lastFocusWin = win;
        const nowUs = GLib.get_monotonic_time();
        const hasWaylandText = Boolean(Main.inputMethod.currentFocus);
        const hasIbusText = this._ibusTextActive &&
            (!this._textInputWin || this._textInputWin === win);
        const hasCaret = Boolean(
            this._lastCaret &&
            this._caretWin === win &&
            (nowUs - this._lastCaretUs) < CARET_STALE_US &&
            (this._textInputActive || this._caretSticky)
        );
        this._targetWritable = hasWaylandText || hasIbusText || hasCaret || this._isTerminalWindow(win);
    }

    _normalizePasteMode(mode) {
        if (mode === 'always' || mode === 'copy' || mode === 'smart')
            return mode;
        return mode ? 'smart' : 'copy';
    }

    _cancelPendingPaste() {
        if (this._pasteFocusSignalId) {
            global.display.disconnect(this._pasteFocusSignalId);
            this._pasteFocusSignalId = 0;
        }
        if (this._pasteTimeoutId) {
            GLib.source_remove(this._pasteTimeoutId);
            this._pasteTimeoutId = 0;
        }
        if (this._pasteTimerId) {
            GLib.source_remove(this._pasteTimerId);
            this._pasteTimerId = 0;
        }
    }

    _flushPendingKeyRelease() {
        if (this._pasteReleaseTimerId) {
            GLib.source_remove(this._pasteReleaseTimerId);
            this._pasteReleaseTimerId = 0;
        }
        if (!this._virtualKeyboard || !this._heldKeys || this._heldKeys.length === 0)
            return;
        const t = GLib.get_monotonic_time();
        for (const keyval of this._heldKeys) {
            try {
                this._virtualKeyboard.notify_keyval(t, keyval, Clutter.KeyState.RELEASED);
            } catch { /* ignore */ }
        }
        this._heldKeys = [];
    }

    _ensureVirtualKeyboard() {
        if (this._virtualKeyboard)
            return this._virtualKeyboard;
        const seat = global.stage?.context?.get_backend?.()?.get_default_seat?.();
        if (!seat)
            throw new Error('ClipV: Clutter default seat unavailable');
        this._virtualKeyboard = seat.create_virtual_device(Clutter.InputDeviceType.KEYBOARD_DEVICE);
        return this._virtualKeyboard;
    }

    _scheduleRefocusAndPaste(pasteMode) {
        this._cancelPendingPaste();
        const mode = this._normalizePasteMode(pasteMode);
        const targetWin = this._lastFocusWin;
        if (targetWin && targetWin.get_compositor_private?.()) {
            try {
                Main.activateWindow(targetWin, global.display.get_current_time_roundtrip());
            } catch { /* window closed */ }
        }

        const shouldPaste = mode === 'always' || (mode === 'smart' && this._targetWritable);
        if (!shouldPaste || !targetWin)
            return;

        const scheduleInject = () => {
            if (this._pasteTimerId)
                return;
            this._pasteTimerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 55, () => {
                this._pasteTimerId = 0;
                if (global.display.focus_window === targetWin)
                    this._injectPaste(targetWin);
                return GLib.SOURCE_REMOVE;
            });
        };

        if (global.display.focus_window === targetWin) {
            scheduleInject();
            return;
        }

        this._pasteFocusSignalId = global.display.connect('notify::focus-window', () => {
            if (global.display.focus_window !== targetWin)
                return;
            if (this._pasteFocusSignalId) {
                global.display.disconnect(this._pasteFocusSignalId);
                this._pasteFocusSignalId = 0;
            }
            if (this._pasteTimeoutId) {
                GLib.source_remove(this._pasteTimeoutId);
                this._pasteTimeoutId = 0;
            }
            scheduleInject();
        });

        this._pasteTimeoutId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 350, () => {
            this._pasteTimeoutId = 0;
            if (this._pasteFocusSignalId) {
                global.display.disconnect(this._pasteFocusSignalId);
                this._pasteFocusSignalId = 0;
            }
            if (global.display.focus_window === targetWin)
                scheduleInject();
            return GLib.SOURCE_REMOVE;
        });
    }

    async RefocusAndPasteAsync([autoPaste], invocation) {
        return this.RefocusAndPasteModeAsync([autoPaste ? 'smart' : 'copy'], invocation);
    }

    async RefocusAndPasteModeAsync([pasteMode], invocation) {
        if (!await this._ensureAllowed(invocation))
            return;

        this._suppressUntilUs = GLib.get_monotonic_time() + 700_000;
        invocation.return_value(null);
        this._scheduleRefocusAndPaste(pasteMode);
    }

    async PasteItemAsync([mime, contentOrPath, isFilePath, autoPaste], invocation) {
        return this.PasteItemModeAsync(
            [mime, contentOrPath, isFilePath, autoPaste ? 'smart' : 'copy'],
            invocation,
        );
    }

    async PasteItemModeAsync([mime, contentOrPath, isFilePath, pasteMode], invocation) {
        if (!await this._ensureAllowed(invocation))
            return;

        this._suppressUntilUs = GLib.get_monotonic_time() + 700_000;
        const clipboard = St.Clipboard.get_default();
        try {
            if (isFilePath) {
                const file = Gio.File.new_for_path(contentOrPath);
                const [ok, contents] = file.load_contents(null);
                if (ok && contents)
                    clipboard.set_content(St.ClipboardType.CLIPBOARD, mime, GLib.Bytes.new(contents));
            } else if (mime && mime !== 'text/plain' && !mime.startsWith('text/plain;')) {
                const bytes = new TextEncoder().encode(contentOrPath);
                clipboard.set_content(St.ClipboardType.CLIPBOARD, mime, GLib.Bytes.new(bytes));
            } else {
                clipboard.set_text(St.ClipboardType.CLIPBOARD, contentOrPath);
            }
        } catch (e) {
            console.warn(`ClipV: clipboard set failed: ${e.message}`);
        }

        invocation.return_value(null);
        this._scheduleRefocusAndPaste(pasteMode);
    }

    _injectPaste(targetWin) {
        try {
            this._flushPendingKeyRelease();
            const isTerminal = this._isTerminalWindow(targetWin);
            const vk = this._ensureVirtualKeyboard();
            const t = GLib.get_monotonic_time();

            vk.notify_keyval(t, Clutter.KEY_Control_L, Clutter.KeyState.PRESSED);
            if (isTerminal) {
                vk.notify_keyval(t, Clutter.KEY_Shift_L, Clutter.KeyState.PRESSED);
                vk.notify_keyval(t, Clutter.KEY_V, Clutter.KeyState.PRESSED);
                this._heldKeys = [Clutter.KEY_V, Clutter.KEY_Shift_L, Clutter.KEY_Control_L];
            } else {
                vk.notify_keyval(t, Clutter.KEY_v, Clutter.KeyState.PRESSED);
                this._heldKeys = [Clutter.KEY_v, Clutter.KEY_Control_L];
            }

            this._pasteReleaseTimerId = GLib.timeout_add(GLib.PRIORITY_DEFAULT, 15, () => {
                this._pasteReleaseTimerId = 0;
                this._flushPendingKeyRelease();
                return GLib.SOURCE_REMOVE;
            });
        } catch (e) {
            console.warn(`ClipV: virtual paste failed: ${e.message}`);
        }
    }

    _onClipboardChanged() {
        if (GLib.get_monotonic_time() < this._suppressUntilUs)
            return;

        const clipboard = St.Clipboard.get_default();
        const mimes = clipboard.get_mimetypes(St.ClipboardType.CLIPBOARD) ?? [];
        if (mimes.length === 0)
            return;

        const sensitive = mimes.some(m => {
            const lm = m.toLowerCase();
            return lm.includes('password') || lm.includes('secret');
        });
        if (sensitive)
            return;
        const sourceApp = Shell.WindowTracker.get_default().focus_app?.get_id() ?? '';

        const imgMime = IMAGE_MIMES.find(m => mimes.includes(m));
        const hasPlainText = mimes.some(m => m.startsWith('text/plain') || m === 'UTF8_STRING' || m === 'STRING');

        // Spreadsheets and some editors offer a picture *and* the text of what
        // was copied. The text is what people expect back, so a real image is
        // only captured when no plain text is offered.
        if (imgMime && !hasPlainText) {
            this._captureImage(clipboard, imgMime, sourceApp);
            return;
        }

        const uriMime = ['text/uri-list', 'x-special/gnome-copied-files'].find(m => mimes.includes(m));
        if (uriMime) {
            clipboard.get_content(St.ClipboardType.CLIPBOARD, uriMime, (_cb, bytes) => {
                if (!bytes)
                    return;
                const text = new TextDecoder().decode(bytes.get_data());
                this._pushToDaemon({
                    op: 'push_clip',
                    mime: uriMime,
                    text,
                    source_app: sourceApp,
                    sensitive: false,
                });
            });
            return;
        }

        if (hasPlainText) {
            const hasHtml = mimes.includes('text/html');
            clipboard.get_text(St.ClipboardType.CLIPBOARD, (_cb, text) => {
                if (!text || text.trim().length === 0) {
                    if (imgMime)
                        this._captureImage(clipboard, imgMime, sourceApp);
                    return;
                }
                if (text.length > MAX_TEXT_CHARS)
                    return;
                if (!hasHtml) {
                    this._pushToDaemon({
                        op: 'push_clip',
                        mime: 'text/plain',
                        text,
                        source_app: sourceApp,
                        sensitive: false,
                    });
                    return;
                }
                clipboard.get_content(St.ClipboardType.CLIPBOARD, 'text/html', (_cb2, bytes) => {
                    const html = bytes ? this._decodeHtml(bytes.get_data()) : null;
                    this._pushToDaemon({
                        op: 'push_clip',
                        mime: 'text/plain',
                        text,
                        html,
                        source_app: sourceApp,
                        sensitive: false,
                    });
                });
            });
        }
    }

    _captureImage(clipboard, imgMime, sourceApp) {
        clipboard.get_content(St.ClipboardType.CLIPBOARD, imgMime, (_cb, bytes) => {
            if (!bytes)
                return;
            const data = bytes.get_data();
            if (!data || data.length === 0)
                return;
            // Bigger than the largest size the app can be set to keep: do not
            // even write it to the memory-backed folder.
            if (data.length > MAX_IMAGE_BYTES)
                return;
            const tmpPath = GLib.build_filenamev([
                this._incomingDir,
                `${Date.now()}-${++this._seq}.bin`,
            ]);
            try {
                GLib.mkdir_with_parents(this._incomingDir, 0o700);
                GLib.file_set_contents(tmpPath, data);
                this._pushToDaemon({
                    op: 'push_clip',
                    mime: imgMime,
                    image_path: tmpPath,
                    source_app: sourceApp,
                    sensitive: false,
                }, tmpPath);
            } catch (e) {
                console.warn(`ClipV: write incoming image failed: ${e.message}`);
            }
        });
    }

    _decodeHtml(data) {
        if (!data || data.length === 0 || data.length > 512 * 1024)
            return null;
        let encoding = 'utf-8';
        let view = data;
        if (data.length >= 2 && data[0] === 0xFF && data[1] === 0xFE) {
            encoding = 'utf-16le';
            view = data.subarray(2);
        } else if (data.length >= 2 && data[0] === 0xFE && data[1] === 0xFF) {
            encoding = 'utf-16be';
            view = data.subarray(2);
        }
        try {
            const decoded = new TextDecoder(encoding).decode(view).replace(/\0/g, '');
            return decoded.trim().length > 0 ? decoded : null;
        } catch {
            return null;
        }
    }

    // `tmpPath` is the temporary image file to remove when the daemon cannot
    // be reached, so captures never pile up in the RAM-backed runtime dir.
    _pushToDaemon(payload, tmpPath = null) {
        const dropTmp = () => {
            if (tmpPath)
                GLib.unlink(tmpPath);
        };
        try {
            const client = new Gio.SocketClient();
            const addr = Gio.UnixSocketAddress.new(this._sockPath);
            client.connect_async(addr, null, (c, res) => {
                try {
                    const conn = c.connect_finish(res);
                    const out = conn.get_output_stream();
                    const bytes = new TextEncoder().encode(`${JSON.stringify(payload)}\n`);
                    out.write_all(bytes, null);
                    out.flush(null);
                    conn.close(null);
                } catch {
                    dropTmp(); // daemon not running yet
                }
            });
        } catch {
            dropTmp();
        }
    }
}
