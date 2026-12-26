//! Notification history overlay.

use crate::{
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

pub const HIT_CLEAR_ALL: u32 = 0xffff_0001;
pub const HIT_TOGGLE_DND: u32 = 0xffff_0002;
/// Do not disturb for an hour.
pub const HIT_DND_HOUR: u32 = 0xffff_0003;
/// Do not disturb until 08:00.
pub const HIT_DND_MORNING: u32 = 0xffff_0004;
/// Hit id of notification row 0; row `i` is `HIT_ROW + i`. Rows are hit by position, not by
/// notification id: ids repeat (a sender replacing its notification, ids restarting after a
/// restart while the saved history keeps the old ones).
pub const HIT_ROW: u32 = 0xfff0_0000;

/// The notification row a hit id stands for, if it is one of the `rows` rows.
pub fn row_of_hit(id: u32, rows: usize) -> Option<usize> {
    id.checked_sub(HIT_ROW)
        .map(|i| i as usize)
        .filter(|&i| i < rows && i < 0x1_0000)
}

pub fn draw(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let w = (screen.w * 0.42).clamp(380.0, 640.0);
    let h = (screen.h * 0.7).round();
    let panel = Rect::new(screen.right() - w - 16.0, (screen.h - h) / 2.0, w, h).round();
    ctx.backdrop(screen);
    let inner = ctx.frame(panel, Some("NOTIFICATIONS"));
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    draw_list(ctx, inner, state);
}

/// DND / clear buttons and the notification list inside `inner` (also used by the sidebar).
pub fn draw_list(ctx: &mut Ctx, inner: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let n = &state.notifications;

    let btn_h = line * 1.5;
    let until;
    let dnd_label = match (&n.dnd_until, n.dnd) {
        (Some(u), true) => {
            until = format!("DND UNTIL {u}");
            until.as_str()
        }
        (_, true) => "DO NOT DISTURB: ON",
        _ => "DO NOT DISTURB: OFF",
    };
    ctx.button(
        Rect::new(inner.x, inner.y, inner.w * 0.55 - 4.0, btn_h),
        dnd_label,
        HitTarget::OverlayItem(HIT_TOGGLE_DND),
        false,
        true,
    );
    ctx.button(
        Rect::new(
            inner.x + inner.w * 0.55 + 4.0,
            inner.y,
            inner.w * 0.45 - 4.0,
            btn_h,
        ),
        "CLEAR ALL",
        HitTarget::OverlayItem(HIT_CLEAR_ALL),
        false,
        !n.rows.is_empty(),
    );

    // Timed quiet: an hour, or until the morning.
    let chip_h = (line * 1.2).round();
    let cy = inner.y + btn_h + 6.0;
    let half = (inner.w - 6.0) / 2.0;
    ctx.chip_sized(
        Rect::new(inner.x, cy, half, chip_h),
        "quiet for 1 hour",
        false,
        HitTarget::OverlayItem(HIT_DND_HOUR),
        ctx.small(),
    );
    ctx.chip_sized(
        Rect::new(inner.x + half + 6.0, cy, half, chip_h),
        "quiet until 08:00",
        false,
        HitTarget::OverlayItem(HIT_DND_MORNING),
        ctx.small(),
    );
    let top = cy + chip_h + 10.0;
    let list = Rect::new(inner.x, top, inner.w, (inner.bottom() - top).max(0.0));
    if n.rows.is_empty() {
        ctx.label(
            Rect::new(list.x + 6.0, list.y, list.w, line),
            "no notifications",
            t.text_dim,
        );
        return;
    }
    let row_h = line * 3.2;
    let visible = (list.h / row_h).floor().max(1.0) as usize;
    let start = n
        .selected
        .saturating_sub(visible - 1)
        .min(n.rows.len().saturating_sub(visible));
    for (vi, (i, row)) in n
        .rows
        .iter()
        .enumerate()
        .skip(start)
        .take(visible)
        .enumerate()
    {
        let r = Rect::new(list.x, list.y + vi as f32 * row_h, list.w, row_h - 4.0);
        let urgent = row.urgency >= 2;
        ctx.scene.fill(
            r,
            with_alpha(
                if urgent { t.error } else { t.border },
                if i == n.selected { 0.18 } else { 0.06 },
            ),
        );
        ctx.scene.fill(
            Rect::new(r.x, r.y, 2.0, r.h),
            if urgent { t.error } else { t.border },
        );
        ctx.hits.push(r, HitTarget::OverlayItem(HIT_ROW + i as u32));
        // The notification image on the left; the text moves over when there is one.
        let tx = match row.image.as_ref().and_then(|k| state.icons.get(k)) {
            Some(img) => {
                let d = (r.h - 8.0).clamp(16.0, 40.0);
                ctx.scene.image(
                    Rect::new(r.x + 10.0, r.y + (r.h - d) / 2.0, d, d),
                    img,
                    crate::scene::ImageOptions::icon(),
                );
                r.x + 10.0 + d + 10.0
            }
            None => r.x + 10.0,
        };
        let tw = r.right() - 10.0 - tx;
        let s = ctx.small();
        ctx.scene.text_bold(
            Rect::new(tx, r.y + 4.0, tw * 0.6, line),
            s,
            t.border,
            Align::Left,
            row.app.to_ascii_uppercase(),
        );
        ctx.scene.text_aligned(
            Rect::new(r.x, r.y + 4.0, r.w - 10.0, line),
            s,
            t.text_dim,
            Align::Right,
            row.time.clone(),
        );
        ctx.label(
            Rect::new(tx, r.y + 4.0 + line, tw, line),
            &row.summary,
            t.text_primary,
        );
        ctx.label_small(
            Rect::new(tx, r.y + 4.0 + line * 2.0, tw, line),
            &row.body,
            t.text_secondary,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        layout::Metrics,
        state::{NotificationRow, OverlayKind},
        theme::builtin_tron,
    };

    #[test]
    fn rows_with_the_same_id_get_their_own_hit() {
        let mut state = ShellState::new(builtin_tron(), Metrics::default());
        state.overlay = Some(OverlayKind::Notifications);
        let row = |id, summary: &str| NotificationRow {
            id,
            app: "a".into(),
            summary: summary.into(),
            body: String::new(),
            time: String::new(),
            urgency: 1,
            image: None,
        };
        // Id 3 today and an older id 3 from before a restart.
        state.notifications.rows = vec![row(3, "new"), row(5, "other"), row(3, "old")];
        let r = crate::shell::render_overlay(&state, 1920.0, 1080.0).unwrap();
        let old = r.hits.rect_of(HitTarget::OverlayItem(HIT_ROW + 2)).unwrap();
        let HitTarget::OverlayItem(id) = r.hits.resolve(old.x + 20.0, old.y + 10.0) else {
            panic!("no row hit");
        };
        assert_eq!(row_of_hit(id, 3), Some(2));
        assert_eq!(row_of_hit(HIT_ROW + 3, 3), None);
        assert_eq!(row_of_hit(HIT_CLEAR_ALL, 3), None);
        assert_eq!(row_of_hit(7, 3), None);
    }

    #[test]
    fn history_row_image_is_drawn_before_the_text() {
        let mut state = ShellState::new(builtin_tron(), Metrics::default());
        state.overlay = Some(OverlayKind::Notifications);
        let img = std::sync::Arc::new(crate::scene::ImageData::new(1, 1, vec![255u8; 4]));
        state.icons.insert("notif:9".into(), img);
        state.notifications.rows = vec![NotificationRow {
            id: 9,
            app: "mail".into(),
            summary: "hello there".into(),
            body: String::new(),
            time: String::new(),
            urgency: 1,
            image: Some("notif:9".into()),
        }];
        let r = crate::shell::render_overlay(&state, 1920.0, 1080.0).unwrap();
        assert_eq!(r.scene.images.len(), 1);
        let pic = r.scene.images[0].rect;
        let summary = r
            .scene
            .texts
            .iter()
            .find(|t| t.spans.iter().any(|s| s.text.contains("hello")))
            .unwrap();
        assert!(summary.bounds.x >= pic.right());
        // An image key that is not loaded draws nothing and keeps the plain layout.
        state.icons.clear();
        let r = crate::shell::render_overlay(&state, 1920.0, 1080.0).unwrap();
        assert!(r.scene.images.is_empty());
    }
}
