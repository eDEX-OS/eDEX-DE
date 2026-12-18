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
        PopoverSource::Calendar => None,
    };
    let content_h = match forms {
        Some(f) => {
            let w = WIDTH - 24.0;
            let label_w = (w * 0.42).round();
            form_height(f, line, w - label_w - 16.0, ctx.metrics.cell_w)
        }
        None => line * 8.4,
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
    match forms {
        Some(f) => draw_form(ctx, body, f),
        None => {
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
