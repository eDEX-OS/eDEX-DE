//! Column geometry of the wide Aetheris window, matching the web app's workspace
//! (`apps/web/lib/workspace.ts` `PANEL`/`clampPanel`, `components/desktop/Splitter.tsx`):
//! the rail and the inspector have their own limits and can be dragged wider or narrower, and
//! neither may squeeze the transcript below `CENTER_MIN`.

use crate::geometry::Rect;

/// `AeHit::Splitter` ids: the handle on the rail's right edge, and on the inspector's left edge.
pub const SPLIT_RAIL: u8 = 0;
pub const SPLIT_INSPECTOR: u8 = 1;

/// The web app's limits (px).
pub const RAIL_MIN: f32 = 200.0;
pub const RAIL_MAX: f32 = 480.0;
pub const RAIL_DEF: f32 = 256.0;
pub const INSP_MIN: f32 = 280.0;
pub const INSP_MAX: f32 = 720.0;
pub const CENTER_MIN: f32 = 480.0;
/// The folded rail (icons only).
pub const RAIL_CLOSED: f32 = 44.0;
/// The drag handle's hit width, centred on the column edge (the web's `.dk-split`).
pub const SPLIT_HIT: f32 = 7.0;

/// Clamps a dragged width of `which` panel: its own limits, and never squeezing the centre below
/// `CENTER_MIN` given the window width `total` and the other side panel's width `other`. Like the
/// web, the panel's minimum wins over the centre's when the window is too small for both.
pub fn clamp_panel(which: u8, px: f32, total: f32, other: f32) -> f32 {
    let (min, max) = if which == SPLIT_RAIL {
        (RAIL_MIN, RAIL_MAX)
    } else {
        (INSP_MIN, INSP_MAX)
    };
    let room = total - other - CENTER_MIN;
    let px = if px.is_finite() { px } else { min };
    px.min(max).min(room).max(min).round()
}

/// The inspector's default width: a quarter of the window, within its limits.
pub fn inspector_default(total: f32) -> f32 {
    (total * 0.24).round().clamp(INSP_MIN, INSP_MAX)
}

/// The rail and inspector widths for a window `total` wide: the dragged widths (or the defaults)
/// re-clamped to the window. A folded rail is `RAIL_CLOSED`, a hidden inspector 0.
pub fn columns(
    total: f32,
    rail_open: bool,
    insp_open: bool,
    rail_w: Option<f32>,
    insp_w: Option<f32>,
) -> (f32, f32) {
    let insp_raw = insp_w.unwrap_or_else(|| inspector_default(total));
    let rail = if rail_open {
        let other = if insp_open { insp_raw } else { 0.0 };
        clamp_panel(SPLIT_RAIL, rail_w.unwrap_or(RAIL_DEF), total, other)
    } else {
        RAIL_CLOSED
    };
    let insp = if insp_open {
        clamp_panel(SPLIT_INSPECTOR, insp_raw, total, rail)
    } else {
        0.0
    };
    (rail, insp)
}

/// The drag handles of a main area `main` laid out with `rail` and `insp` widths, as
/// (id, hit rectangle). Only open panels have one.
pub fn splitters(main: Rect, rail_open: bool, rail: f32, insp: f32) -> Vec<(u8, Rect)> {
    let mut out = Vec::new();
    let half = (SPLIT_HIT / 2.0).floor();
    if rail_open {
        out.push((
            SPLIT_RAIL,
            Rect::new(main.x + rail - half, main.y, SPLIT_HIT, main.h),
        ));
    }
    if insp > 0.0 {
        out.push((
            SPLIT_INSPECTOR,
            Rect::new(main.right() - insp - half, main.y, SPLIT_HIT, main.h),
        ));
    }
    out
}

/// The handle under (`x`, `y`), if any.
pub fn splitter_at(handles: &[(u8, Rect)], x: f32, y: f32) -> Option<u8> {
    handles
        .iter()
        .rev()
        .find(|(_, r)| r.contains(x, y))
        .map(|(id, _)| *id)
}

/// The width `which` panel gets when its handle is dragged from `start_x` (where the panel was
/// `start_w` wide) to `x`: the rail widens to the right, the inspector to the left; clamped.
pub fn dragged_width(which: u8, start_w: f32, start_x: f32, x: f32, total: f32, other: f32) -> f32 {
    let sign = if which == SPLIT_RAIL { 1.0 } else { -1.0 };
    clamp_panel(which, start_w + sign * (x - start_x), total, other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_match_the_web() {
        let (r, i) = columns(1920.0, true, true, None, None);
        assert_eq!(r, RAIL_DEF);
        assert_eq!(i, (1920.0f32 * 0.24).round());
        // Folded rail, hidden inspector.
        assert_eq!(
            columns(1920.0, false, false, None, None),
            (RAIL_CLOSED, 0.0)
        );
    }

    #[test]
    fn widths_are_clamped_to_their_limits() {
        assert_eq!(clamp_panel(SPLIT_RAIL, 50.0, 2000.0, 300.0), RAIL_MIN);
        assert_eq!(clamp_panel(SPLIT_RAIL, 900.0, 3000.0, 300.0), RAIL_MAX);
        assert_eq!(clamp_panel(SPLIT_INSPECTOR, 10.0, 2000.0, 256.0), INSP_MIN);
        assert_eq!(
            clamp_panel(SPLIT_INSPECTOR, 5000.0, 3000.0, 256.0),
            INSP_MAX
        );
        assert_eq!(clamp_panel(SPLIT_RAIL, f32::NAN, 2000.0, 300.0), RAIL_MIN);
    }

    #[test]
    fn the_centre_never_collapses() {
        // Both panels dragged to their maximum in a modest window: the centre keeps CENTER_MIN.
        for total in [1100.0f32, 1280.0, 1440.0, 1920.0] {
            let (r, i) = columns(total, true, true, Some(RAIL_MAX), Some(INSP_MAX));
            assert!(
                total - r - i >= CENTER_MIN - 1.0,
                "{total}: rail {r} insp {i}"
            );
        }
        // At the narrowest wide window the centre still has room (the minimums win over it).
        let (r, i) = columns(980.0, true, true, Some(RAIL_MAX), Some(INSP_MAX));
        assert!(980.0 - r - i >= 400.0);
    }

    #[test]
    fn dragging_moves_the_edge_with_the_pointer() {
        // Rail: right is wider.
        assert_eq!(
            dragged_width(SPLIT_RAIL, 256.0, 256.0, 300.0, 1920.0, 400.0),
            300.0
        );
        // Inspector: left is wider.
        assert_eq!(
            dragged_width(SPLIT_INSPECTOR, 400.0, 1500.0, 1450.0, 1920.0, 256.0),
            450.0
        );
        // Past the limits it stops.
        assert_eq!(
            dragged_width(SPLIT_RAIL, 256.0, 256.0, -500.0, 1920.0, 400.0),
            RAIL_MIN
        );
    }

    #[test]
    fn splitter_hit_test() {
        let main = Rect::new(10.0, 20.0, 1600.0, 900.0);
        let hs = splitters(main, true, 256.0, 400.0);
        assert_eq!(hs.len(), 2);
        let rail_edge = main.x + 256.0;
        let insp_edge = main.right() - 400.0;
        assert_eq!(splitter_at(&hs, rail_edge, 300.0), Some(SPLIT_RAIL));
        assert_eq!(splitter_at(&hs, rail_edge + 3.0, 300.0), Some(SPLIT_RAIL));
        assert_eq!(splitter_at(&hs, rail_edge - 3.0, 300.0), Some(SPLIT_RAIL));
        assert_eq!(splitter_at(&hs, rail_edge + 6.0, 300.0), None);
        assert_eq!(splitter_at(&hs, insp_edge, 300.0), Some(SPLIT_INSPECTOR));
        assert_eq!(splitter_at(&hs, 800.0, 300.0), None);
        // Not over the status bar below the main area.
        assert_eq!(splitter_at(&hs, rail_edge, 20.0 + 900.0 + 5.0), None);
        // A folded rail and a hidden inspector have no handles.
        assert!(splitters(main, false, RAIL_CLOSED, 0.0).is_empty());
    }
}
