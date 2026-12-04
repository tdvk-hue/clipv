use crate::types::{AnchorMode, AnchorPos, AnchorSource};

/// Computes `(x, y)` coordinates *relative to the active monitor's top-left*
/// so the floating panel stays cleanly inside `[margin, mon_w - panel_w - margin]`.
/// When anchored to a caret or pointer, prefers opening 10px below; flips above
/// if the bottom edge would overflow.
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
    let gap = 10;

    let x = local_x.clamp(margin, max_x);
    let below_y = local_y + gap;
    let y = if below_y + panel_h + margin <= mon_h {
        below_y
    } else {
        let above_y = local_y - panel_h - gap;
        if above_y >= margin {
            above_y
        } else {
            below_y.clamp(margin, max_y)
        }
    };

    (x.clamp(margin, max_x), y.clamp(margin, max_y))
}

#[cfg(test)]
mod tests {
    use super::compute_popup_pos;
    use crate::types::{AnchorMode, AnchorPos, AnchorSource};

    fn anchor(x: i32, y: i32, mon_x: i32, mon_y: i32) -> AnchorPos {
        AnchorPos {
            x,
            y,
            mon_x,
            mon_y,
            mon_w: 1920,
            mon_h: 1080,
            source: AnchorSource::Pointer,
        }
    }

    #[test]
    fn clamps_all_four_edges_and_multi_monitor() {
        let (pw, ph, m) = (428, 548, 14);
        // Top-left normal
        assert_eq!(compute_popup_pos(anchor(100, 100, 0, 0), AnchorMode::Smart, pw, ph, m), (100, 110));
        // Near left edge
        assert_eq!(compute_popup_pos(anchor(2, 100, 0, 0), AnchorMode::Smart, pw, ph, m), (14, 110));
        // Near right edge
        assert_eq!(compute_popup_pos(anchor(1900, 100, 0, 0), AnchorMode::Smart, pw, ph, m), (1920 - 428 - 14, 110));
        // Near bottom edge -> flips above
        assert_eq!(compute_popup_pos(anchor(500, 1000, 0, 0), AnchorMode::Smart, pw, ph, m), (500, 1000 - 548 - 10));
        // Second monitor offset (e.g. mon_x = 1920)
        assert_eq!(compute_popup_pos(anchor(2020, 100, 1920, 0), AnchorMode::Smart, pw, ph, m), (100, 110));
        // Center mode
        assert_eq!(
            compute_popup_pos(anchor(50, 50, 0, 0), AnchorMode::Center, pw, ph, m),
            ((1920 - 428) / 2, (1080 - 548) / 2)
        );
    }
}
