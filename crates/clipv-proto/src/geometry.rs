use crate::types::{AnchorMode, AnchorPos, AnchorSource};

/// Returns `false` for bogus `(0, 0)` caret coordinates or anchors outside the active work area.
pub fn is_valid_anchor(anchor: AnchorPos) -> bool {
    if anchor.source == AnchorSource::Center {
        return true;
    }
    if anchor.mon_w <= 0 || anchor.mon_h <= 0 {
        return false;
    }
    let mon_w = anchor.mon_w;
    let mon_h = anchor.mon_h;
    let pad = 32;
    let in_bounds = anchor.x >= anchor.mon_x - pad
        && anchor.y >= anchor.mon_y - pad
        && anchor.x <= anchor.mon_x + mon_w + pad
        && anchor.y <= anchor.mon_y + mon_h + pad;
    if !in_bounds {
        return false;
    }
    if anchor.source == AnchorSource::Caret
        && anchor.x >= 0
        && anchor.x <= 2
        && anchor.y >= 0
        && anchor.y <= 2
    {
        return false;
    }
    true
}

/// Scales `anchor` into the actual GTK4 window `(win_w, win_h)` when the
/// shell work-area dimensions differ (e.g., fractional scale difference).
pub fn scale_anchor_to_window(anchor: AnchorPos, win_w: i32, win_h: i32) -> AnchorPos {
    if win_w <= 0 || win_h <= 0 || anchor.mon_w <= 0 || anchor.mon_h <= 0 {
        return anchor;
    }
    let sx = win_w as f64 / anchor.mon_w as f64;
    let sy = win_h as f64 / anchor.mon_h as f64;
    if (sx - 1.0).abs() < 0.02 && (sy - 1.0).abs() < 0.02 {
        return AnchorPos {
            mon_w: win_w,
            mon_h: win_h,
            ..anchor
        };
    }
    AnchorPos {
        x: anchor.mon_x + ((anchor.x - anchor.mon_x) as f64 * sx).round() as i32,
        y: anchor.mon_y + ((anchor.y - anchor.mon_y) as f64 * sy).round() as i32,
        mon_x: anchor.mon_x,
        mon_y: anchor.mon_y,
        mon_w: win_w,
        mon_h: win_h,
        caret_h: (anchor.caret_h as f64 * sy).round() as i32,
        focus_x: anchor.mon_x + ((anchor.focus_x - anchor.mon_x) as f64 * sx).round() as i32,
        focus_w: (anchor.focus_w as f64 * sx).round() as i32,
        source: anchor.source,
    }
}

/// Line height assumed when the shell could not tell us how tall the caret is.
const FALLBACK_CARET_H: i32 = 28;
/// Breathing room between the text line (or pointer) and the panel.
const CARET_GAP: i32 = 14;
const POINTER_GAP_X: i32 = 16;
const POINTER_GAP_ABOVE: i32 = 42;
/// Height of the strip at the bottom of the screen where chat and message
/// boxes usually live; the panel never opens on top of it for a pointer.
const BOTTOM_INPUT_ZONE: i32 = 300;

/// Computes `(x, y)` coordinates *relative to the active work area's top-left*
/// so the floating panel opens right beside the cursor or caret while staying
/// strictly inside `[margin, mon_w - panel_w - margin]`.
///
/// Rules, in order:
/// - **Caret** (`anchor.y` is the bottom of the text line, `caret_h` its height):
///   just below the line, else just above it, else beside it (right first,
///   because what was just typed sits to the left). The line being typed is
///   only ever covered when the screen is too small for all four.
/// - **Pointer:** beside the pointer with the panel top at eye level. If that
///   would press the panel against the bottom edge, or the pointer is in the
///   bottom input-box zone, it opens straight above the pointer, centred on it.
/// - A panel above or below its anchor is kept over the window being typed in.
pub fn compute_popup_pos(
    anchor: AnchorPos,
    mode: AnchorMode,
    panel_w: i32,
    panel_h: i32,
    margin: i32,
) -> (i32, i32) {
    let mon_w = anchor.mon_w.max(panel_w + margin * 2);
    let mon_h = anchor.mon_h.max(panel_h + margin * 2);
    let max_x = (mon_w - panel_w - margin).max(margin);
    let max_y = (mon_h - panel_h - margin).max(margin);

    if mode == AnchorMode::Center || anchor.source == AnchorSource::Center {
        let x = ((mon_w - panel_w) / 2).clamp(margin, max_x);
        let y = ((mon_h - panel_h) / 2).clamp(margin, max_y);
        return (x, y);
    }

    let local_x = anchor.x - anchor.mon_x;
    let local_y = anchor.y - anchor.mon_y;

    // Keeps a panel that sits above or below the anchor over the window being
    // typed in, instead of hanging out over its neighbour.
    let within_focus = |x: i32| {
        let left = anchor.focus_x - anchor.mon_x;
        let right = left + anchor.focus_w;
        if anchor.focus_w >= panel_w + 16 && local_x >= left && local_x <= right {
            x.clamp(left + 8, right - panel_w - 8)
        } else {
            x
        }
    };

    let (x, y) = if anchor.source == AnchorSource::Pointer {
        let beside_x = if local_x + POINTER_GAP_X + panel_w + margin <= mon_w {
            local_x + POINTER_GAP_X
        } else {
            local_x - panel_w - POINTER_GAP_X
        };
        let eye_y = local_y - 24;
        let above_y = local_y - panel_h - POINTER_GAP_ABOVE;
        let in_bottom_zone = local_y > mon_h - BOTTOM_INPUT_ZONE;
        if !in_bottom_zone && eye_y <= max_y {
            (beside_x, eye_y)
        } else if above_y >= margin {
            // Straight above the pointer, centred on it.
            (within_focus(local_x - panel_w / 2), above_y)
        } else {
            (beside_x, eye_y)
        }
    } else {
        let caret_h = if anchor.caret_h > 0 {
            anchor.caret_h.min(panel_h)
        } else {
            FALLBACK_CARET_H
        };
        let line_top = local_y - caret_h;
        let below_y = local_y + CARET_GAP;
        let above_y = line_top - CARET_GAP - panel_h;
        let right_x = local_x + 20;
        let left_x = local_x - panel_w - 20;
        if below_y <= max_y {
            (within_focus(local_x), below_y)
        } else if above_y >= margin {
            (within_focus(local_x), above_y)
        } else if right_x <= max_x {
            (right_x, local_y - panel_h / 3)
        } else if left_x >= margin {
            (left_x, local_y - panel_h / 3)
        } else if mon_h - local_y >= line_top {
            // Nothing fits cleanly: take the roomier side of the line.
            (local_x, below_y)
        } else {
            (local_x, above_y)
        }
    };

    (x.clamp(margin, max_x), y.clamp(margin, max_y))
}

#[cfg(test)]
mod tests {
    use super::{compute_popup_pos, is_valid_anchor, scale_anchor_to_window};
    use crate::types::{AnchorMode, AnchorPos, AnchorSource};

    fn anchor(x: i32, y: i32, mon_x: i32, mon_y: i32, source: AnchorSource) -> AnchorPos {
        AnchorPos {
            x,
            y,
            mon_x,
            mon_y,
            mon_w: 1920,
            mon_h: 1080,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source,
        }
    }

    #[test]
    fn clamps_all_four_edges_and_multi_monitor() {
        let (pw, ph, m) = (448, 626, 14);
        // Pointer normal: opens 16px beside cursor at eye-level (local_y - 24)
        assert_eq!(
            compute_popup_pos(anchor(100, 100, 0, 0, AnchorSource::Pointer), AnchorMode::Smart, pw, ph, m),
            (116, 76)
        );
        // Pointer near right edge: flips left of cursor
        assert_eq!(
            compute_popup_pos(anchor(1850, 100, 0, 0, AnchorSource::Pointer), AnchorMode::Smart, pw, ph, m),
            (1850 - 448 - 16, 76)
        );
        // Pointer in bottom input-box zone (1080 height): opens cleanly above cursor/textbox
        assert_eq!(
            compute_popup_pos(anchor(500, 1000, 0, 0, AnchorSource::Pointer), AnchorMode::Smart, pw, ph, m),
            (500 - 224, 1000 - 626 - 42)
        );
        // Pointer in bottom input-box zone (1662-tall work area, e.g. Antigravity composer at y=1520)
        let mut tall = anchor(1300, 1520, 0, 32, AnchorSource::Pointer);
        tall.mon_w = 3072;
        tall.mon_h = 1662;
        assert_eq!(
            compute_popup_pos(tall, AnchorMode::Smart, pw, ph, m),
            (1300 - 224, (1520 - 32) - 626 - 42)
        );
        // Mid-lower pointer (outside bottom 300px zone): stays smoothly at eye-level (994)
        tall.x = 500;
        tall.y = 1050;
        assert_eq!(compute_popup_pos(tall, AnchorMode::Smart, pw, ph, m), (516, 994));
        // Caret near bottom: flips 42px above caret line
        assert_eq!(
            compute_popup_pos(anchor(500, 1000, 0, 0, AnchorSource::Caret), AnchorMode::Smart, pw, ph, m),
            (500, 1000 - 626 - 42)
        );
        // Caret in vertical middle of 900px-tall screen: places beside caret rather than covering line
        let mut short = anchor(300, 450, 0, 0, AnchorSource::Caret);
        short.mon_h = 900;
        assert_eq!(
            compute_popup_pos(short, AnchorMode::Smart, pw, ph, m),
            (320, 450 - 626 / 3)
        );
        // Second monitor offset (mon_x = 1920)
        assert_eq!(
            compute_popup_pos(anchor(2020, 100, 1920, 0, AnchorSource::Pointer), AnchorMode::Smart, pw, ph, m),
            (116, 76)
        );
        // Center mode
        assert_eq!(
            compute_popup_pos(anchor(50, 50, 0, 0, AnchorSource::Pointer), AnchorMode::Center, pw, ph, m),
            ((1920 - 448) / 2, (1080 - 626) / 2)
        );
    }

    #[test]
    fn pointer_never_buries_the_bottom_of_the_screen_when_it_can_open_above() {
        let (pw, ph, m) = (448, 626, 14);
        // 1080 tall: eye level fits down to y = 464.
        assert_eq!(
            compute_popup_pos(anchor(500, 464, 0, 0, AnchorSource::Pointer), AnchorMode::Smart, pw, ph, m),
            (516, 440)
        );
        // 465..681: neither eye level nor above fits; stays beside the pointer.
        assert_eq!(
            compute_popup_pos(anchor(500, 600, 0, 0, AnchorSource::Pointer), AnchorMode::Smart, pw, ph, m),
            (516, 440)
        );
        // From 682 on, above fits: use it instead of pressing against the bottom edge.
        assert_eq!(
            compute_popup_pos(anchor(500, 700, 0, 0, AnchorSource::Pointer), AnchorMode::Smart, pw, ph, m),
            (500 - 224, 700 - 626 - 42)
        );
        // Tall work area, pointer just above a chat composer: opens above, composer stays clear.
        let mut tall = anchor(1300, 1332, 0, 32, AnchorSource::Pointer);
        tall.mon_w = 3072;
        tall.mon_h = 1662;
        let (_, y) = compute_popup_pos(tall, AnchorMode::Smart, pw, ph, m);
        assert_eq!(y, 1300 - 626 - 42);
        assert!(y + ph < 1300);
    }

    #[test]
    fn caret_line_is_never_covered_whatever_the_text_size() {
        let (pw, ph, m) = (448, 626, 14);
        for caret_h in [0, 18, 24, 40, 64, 120] {
            for y in (40..=1080).step_by(7) {
                for x in [0, 300, 960, 1500, 1919] {
                    let mut a = anchor(x, y, 0, 0, AnchorSource::Caret);
                    a.caret_h = caret_h;
                    let (px, py) = compute_popup_pos(a, AnchorMode::Smart, pw, ph, m);
                    assert!(px >= m && px + pw <= 1920 - m, "x off screen at {x},{y}");
                    assert!(py >= m && py + ph <= 1080 - m, "y off screen at {x},{y}");
                    let h = if caret_h > 0 { caret_h } else { 28 };
                    let (top, bottom) = (y - h, y);
                    let clear_vertically = py >= bottom || py + ph <= top;
                    let clear_sideways = px > x || px + pw < x;
                    assert!(
                        clear_vertically || clear_sideways,
                        "panel ({px},{py}) covers caret at ({x},{y}) h={caret_h}"
                    );
                }
            }
        }
        // Big text: the gap above matches the gap below.
        let mut big = anchor(500, 1000, 0, 0, AnchorSource::Caret);
        big.caret_h = 60;
        assert_eq!(compute_popup_pos(big, AnchorMode::Smart, pw, ph, m), (500, 1000 - 60 - 14 - 626));
    }

    #[test]
    fn pointer_panel_stays_on_screen_everywhere() {
        let (pw, ph, m) = (448, 626, 14);
        for (w, h) in [(1920, 1080), (3072, 1662), (1536, 864), (1280, 720)] {
            for y in (0..=h).step_by(9) {
                for x in (0..=w).step_by(61) {
                    let mut a = anchor(x, y, 0, 0, AnchorSource::Pointer);
                    a.mon_w = w;
                    a.mon_h = h;
                    let (px, py) = compute_popup_pos(a, AnchorMode::Smart, pw, ph, m);
                    assert!(px >= m && px + pw <= w - m, "x off screen at {x},{y} on {w}x{h}");
                    assert!(py >= m && py + ph <= h - m, "y off screen at {x},{y} on {w}x{h}");
                    // The pointer itself is never under the panel.
                    assert!(
                        x < px || x >= px + pw || y < py || y >= py + ph,
                        "panel ({px},{py}) covers pointer at ({x},{y}) on {w}x{h}"
                    );
                }
            }
        }
    }

    #[test]
    fn stays_over_the_window_being_typed_in() {
        let (pw, ph, m) = (448, 626, 14);
        // Window fills the left half (0..960). Pointer in its message box near the right edge.
        let mut a = anchor(900, 1000, 0, 0, AnchorSource::Pointer);
        a.focus_x = 0;
        a.focus_w = 960;
        assert_eq!(compute_popup_pos(a, AnchorMode::Smart, pw, ph, m), (960 - 448 - 8, 1000 - 626 - 42));
        // Same for a caret: panel is pulled back over the window, still above the line.
        let mut c = anchor(900, 1000, 0, 0, AnchorSource::Caret);
        c.caret_h = 20;
        c.focus_x = 0;
        c.focus_w = 960;
        assert_eq!(compute_popup_pos(c, AnchorMode::Smart, pw, ph, m), (960 - 448 - 8, 1000 - 20 - 14 - 626));
        // A window too narrow to hold the panel is ignored.
        c.focus_w = 300;
        c.x = 200;
        assert_eq!(compute_popup_pos(c, AnchorMode::Smart, pw, ph, m).0, 200);
    }

    #[test]
    fn scales_anchor_when_window_size_differs() {
        let a = AnchorPos {
            x: 1920,
            y: 1080,
            mon_x: 0,
            mon_y: 0,
            mon_w: 3840,
            mon_h: 2160,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Pointer,
        };
        let s = scale_anchor_to_window(a, 3072, 1728);
        assert_eq!(s.x, 1536);
        assert_eq!(s.y, 864);
        assert_eq!(s.mon_w, 3072);
        assert_eq!(s.mon_h, 1728);
    }

    #[test]
    fn validates_caret_and_pointer_anchors() {
        // (0, 0) bogus caret with top panel offset mon_y = 32
        assert!(!is_valid_anchor(AnchorPos {
            x: 0,
            y: 0,
            mon_x: 0,
            mon_y: 32,
            mon_w: 3072,
            mon_h: 1662,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Caret,
        }));
        // (0, 0) bogus caret with mon_y = 0
        assert!(!is_valid_anchor(AnchorPos {
            x: 0,
            y: 0,
            mon_x: 0,
            mon_y: 0,
            mon_w: 1920,
            mon_h: 1080,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Caret,
        }));
        // Valid caret inside work area
        assert!(is_valid_anchor(AnchorPos {
            x: 640,
            y: 820,
            mon_x: 0,
            mon_y: 32,
            mon_w: 3072,
            mon_h: 1662,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Caret,
        }));
        // Caret outside monitor bounds
        assert!(!is_valid_anchor(AnchorPos {
            x: 5000,
            y: 5000,
            mon_x: 0,
            mon_y: 32,
            mon_w: 3072,
            mon_h: 1662,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Caret,
        }));
        // Valid pointer
        assert!(is_valid_anchor(AnchorPos {
            x: 1200,
            y: 900,
            mon_x: 0,
            mon_y: 32,
            mon_w: 3072,
            mon_h: 1662,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Pointer,
        }));
    }

    #[test]
    fn qa_is_valid_anchor_negative_monitor_and_zero_size() {
        let neg_mon = AnchorPos {
            x: -900,
            y: -500,
            mon_x: -1920,
            mon_y: -1080,
            mon_w: 1920,
            mon_h: 1080,
            caret_h: 20,
            focus_x: -1920,
            focus_w: 1920,
            source: AnchorSource::Caret,
        };
        assert!(is_valid_anchor(neg_mon), "valid caret on negative-offset monitor rejected");

        let zero_mon = AnchorPos {
            x: 10,
            y: 10,
            mon_x: 0,
            mon_y: 0,
            mon_w: 0,
            mon_h: 0,
            caret_h: 0,
            focus_x: 0,
            focus_w: 0,
            source: AnchorSource::Pointer,
        };
        assert!(!is_valid_anchor(zero_mon), "zero-size monitor anchor accepted");
    }
}
