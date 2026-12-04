use crate::types::{AnchorMode, AnchorPos, AnchorSource};

/// Returns `false` for bogus `(0, 0)` caret coordinates or anchors outside the active work area.
pub fn is_valid_anchor(anchor: AnchorPos) -> bool {
    if anchor.source == AnchorSource::Center {
        return true;
    }
    let mon_w = anchor.mon_w.max(1);
    let mon_h = anchor.mon_h.max(1);
    let pad = 32;
    let in_bounds = anchor.x >= anchor.mon_x - pad
        && anchor.y >= anchor.mon_y - pad
        && anchor.x <= anchor.mon_x + mon_w + pad
        && anchor.y <= anchor.mon_y + mon_h + pad;
    if !in_bounds {
        return false;
    }
    if anchor.source == AnchorSource::Caret && anchor.x <= 2 && anchor.y <= 2 {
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
        source: anchor.source,
    }
}

/// Computes `(x, y)` coordinates *relative to the active work area's top-left*
/// so the floating panel opens right beside the cursor or caret while staying
/// strictly inside `[margin, mon_w - panel_w - margin]`.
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

    let (x, y) = if anchor.source == AnchorSource::Pointer && mode != AnchorMode::Center {
        let gap = 16;
        let x = if local_x + gap + panel_w + margin <= mon_w {
            local_x + gap
        } else {
            local_x - panel_w - gap
        };
        // When pointer is in the bottom input-box zone, open cleanly above the box
        // instead of burying it; otherwise align eye-level beside cursor.
        let above_y = local_y - panel_h - 42;
        let y = if local_y > mon_h - 300 && above_y >= margin {
            above_y
        } else {
            local_y - 24
        };
        (x, y)
    } else {
        // Caret: prefer just below typed line, then cleanly above, then beside if mid-screen.
        let below_y = local_y + 14;
        let above_y = local_y - panel_h - 42;
        if below_y + panel_h + margin <= mon_h {
            (local_x, below_y)
        } else if above_y >= margin {
            (local_x, above_y)
        } else {
            let side_gap = 20;
            let x = if local_x + side_gap + panel_w + margin <= mon_w {
                local_x + side_gap
            } else {
                local_x - panel_w - side_gap
            };
            (x, local_y - panel_h / 3)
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
            (516, 1000 - 626 - 42)
        );
        // Pointer in bottom input-box zone (1662-tall work area, e.g. Antigravity composer at y=1520)
        let mut tall = anchor(1300, 1520, 0, 32, AnchorSource::Pointer);
        tall.mon_w = 3072;
        tall.mon_h = 1662;
        assert_eq!(
            compute_popup_pos(tall, AnchorMode::Smart, pw, ph, m),
            (1316, (1520 - 32) - 626 - 42)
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
    fn scales_anchor_when_window_size_differs() {
        let a = AnchorPos {
            x: 1920,
            y: 1080,
            mon_x: 0,
            mon_y: 0,
            mon_w: 3840,
            mon_h: 2160,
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
            source: AnchorSource::Pointer,
        }));
    }
}
