//! Drop-down popovers from the bar: a compact panel under the clicked item with the quick
//! controls of one Settings or Privacy page (the same form, so every toggle, slider and list
//! works the same), or the calendar, and a "more settings" link to the full page.

use crate::{
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    overlays::form_view::{draw_form, form_height},
    scene::Align,
    state::{PopoverSource, ShellState},
    widgets::Ctx,
};

/// "More settings" link at the bottom of a popover.
pub const HIT_MORE: u32 = 0xffff_ff00;
/// Popover width in logical pixels.
pub const WIDTH: f32 = 440.0;
/// Hit id of action row `i` in list popovers (capture, clipboard).
pub const HIT_ROW: u32 = 0xfffe_0000;

/// Where the popover panel goes on `screen` (shared with input handling for scroll limits).
pub fn panel_rect(screen: Rect, state: &ShellState, content_h: f32) -> Rect {
    let line = state.metrics.line;
    let Some(p) = &state.popover else {
        return Rect::new(0.0, 0.0, 0.0, 0.0);
    };
    let w = WIDTH.min(screen.w - 16.0);
    let x = (p.anchor_x - w / 2.0).clamp(screen.x + 8.0, screen.right() - w - 8.0);
    let more_h = if p.more.is_some() { line * 1.9 } else { 0.0 };
    let chrome = line * 1.4 + more_h + 16.0;
    if p.top >= 0.0 {
        let top = screen.y + p.top + 6.0;
        let h = (content_h + chrome)
            .min(screen.bottom() - top - 12.0)
            .max(line * 6.0);
        Rect::new(x, top, w, h).round()
    } else {
        // Bar at the bottom: grow upwards from just above it.
        let bottom = screen.bottom() + p.top - 6.0;
        let h = (content_h + chrome)
            .min(bottom - screen.y - 12.0)
            .max(line * 6.0);
        Rect::new(x, bottom - h, w, h).round()
    }
}

pub fn draw(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let Some(p) = &state.popover else { return };
    let t = ctx.theme;
    let line = ctx.line();
    // Clicks outside close it; no dimming, it is a drop-down.
    ctx.hits.push(screen, HitTarget::OverlayClose);
    let forms = match p.source {
        PopoverSource::Settings => Some(&state.settings),
        PopoverSource::Privacy => Some(&state.privacy),
        _ => None,
    };
    let row_h = (line * 1.5).round();
    let content_h = match (forms, p.source) {
        (Some(f), _) => {
            let w = WIDTH - 24.0;
            let label_w = (w * 0.42).round();
            form_height(
                f,
                line,
                w - label_w - 16.0,
                crate::overlays::form_view::chip_unit(ctx.metrics),
            )
        }
        (None, PopoverSource::System) => line * 44.0,
        (None, PopoverSource::Media) => line * 4.2,
        (None, PopoverSource::Notifications) => {
            line * 4.6 + line * 3.4 * state.notifications.rows.len().clamp(1, 7) as f32
        }
        (None, PopoverSource::Capture | PopoverSource::Clipboard) => {
            row_h * p.rows.len().max(1) as f32 + 4.0
        }
        (None, _) => line * 8.4,
    };
    let panel = panel_rect(screen, state, content_h);
    ctx.scene
        .panel(panel, with_alpha(t.panel_bg, 0.97), t.border, 1.0, 0.5);
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    // A small notch pointing at the item it belongs to.
    let nx = p.anchor_x.clamp(panel.x + 12.0, panel.right() - 12.0);
    let ny = if p.top >= 0.0 {
        panel.y - 2.0
    } else {
        panel.bottom()
    };
    ctx.scene.fill(Rect::new(nx - 6.0, ny, 12.0, 2.0), t.border);
    let head = Rect::new(panel.x + 12.0, panel.y + 6.0, panel.w - 24.0, line * 1.2);
    ctx.scene
        .text_bold(head, ctx.small(), t.border, Align::Left, p.title.clone());
    let body = Rect::new(
        panel.x + 12.0,
        head.bottom() + 4.0,
        panel.w - 24.0,
        panel.h
            - (head.h + 10.0)
            - if p.more.is_some() {
                line * 1.9 + 8.0
            } else {
                4.0
            },
    );
    match (forms, p.source) {
        (Some(f), _) => draw_form(ctx, body, f),
        (None, PopoverSource::System) => crate::panels::sysinfo::draw_body(ctx, body, state, false),
        (None, PopoverSource::Notifications) => {
            crate::overlays::notifications::draw_list(ctx, body, state)
        }
        (None, PopoverSource::Media) => {
            if state.media.is_some() {
                crate::overlays::sidebar::media(ctx, body, state);
            } else {
                ctx.label_small(body, "nothing is playing", t.text_dim);
            }
        }
        (None, PopoverSource::Capture | PopoverSource::Clipboard) => {
            if p.rows.is_empty() {
                ctx.label_small(body, "nothing here yet", t.text_dim);
            }
            for (i, row) in p.rows.iter().enumerate() {
                let r = Rect::new(body.x, body.y + i as f32 * row_h, body.w, row_h - 2.0);
                if r.bottom() > body.bottom() {
                    break;
                }
                ctx.scene.fill_rounded(r, with_alpha(t.border, 0.06), 3.0);
                let label = ctx.fit_text(row, r.w - 16.0, ctx.font());
                ctx.label(
                    Rect::new(r.x + 8.0, r.y + (r.h - line) / 2.0, r.w - 16.0, line),
                    &label,
                    t.text_primary,
                );
                ctx.hits.push(r, HitTarget::OverlayItem(HIT_ROW + i as u32));
            }
        }
        (None, _) => {
            let h = body.h.min(line * 8.4);
            crate::overlays::sidebar::calendar(ctx, Rect::new(body.x, body.y, body.w, h), state);
        }
    }
    if let Some(more) = &p.more {
        let r = Rect::new(
            panel.x + 12.0,
            panel.bottom() - line * 1.9 - 4.0,
            panel.w - 24.0,
            line * 1.6,
        );
        ctx.scene
            .hline(r.x, r.y - 4.0, r.w, with_alpha(t.border, 0.3));
        let label = ctx.fit_text(&format!("{more}  ›"), r.w, ctx.small());
        ctx.scene
            .text_aligned(r, ctx.small(), t.accent, Align::Right, label);
        ctx.hits.push(r, HitTarget::OverlayItem(HIT_MORE));
    }
}
