//! The eDEX Link app: a full window with the phone (status, pairing, actions) on the left, the
//! conversations in the middle and the open thread on the right.

use crate::{
    geometry::Rect,
    hit::{HitTarget, LinkAction, PanelItem},
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

pub fn draw(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.backdrop(screen);
    let w = (screen.w * 0.86).min(1500.0);
    let h = (screen.h * 0.86).min(screen.h - 24.0);
    let panel = screen.centered(w, h).round();
    let inner = ctx.frame(panel, Some("eDEX LINK"));
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    // Files dropped anywhere on the window go to the phone.
    ctx.hits
        .push(inner, HitTarget::Panel(PanelItem::Link(LinkAction::Area)));
    let close = Rect::new(panel.right() - 30.0, panel.y + 2.0, 26.0, line);
    ctx.scene.text_aligned(
        close,
        ctx.metrics.ui_font,
        t.text_secondary,
        Align::Center,
        "×",
    );
    ctx.hits.push(close, HitTarget::OverlayClose);

    let gap = 14.0;
    let pad = 10.0;
    let body = Rect::new(
        inner.x + pad,
        inner.y + pad,
        inner.w - pad * 2.0,
        inner.h - pad * 2.0,
    );
    let left_w = (body.w * 0.26).clamp(240.0, 360.0);
    let list_w = (body.w * 0.26).clamp(220.0, 340.0);
    let left = Rect::new(body.x, body.y, left_w, body.h);
    let list = Rect::new(left.right() + gap, body.y, list_w, body.h);
    let thread = Rect::new(
        list.right() + gap,
        body.y,
        body.right() - list.right() - gap,
        body.h,
    );
    for sep in [left.right() + gap / 2.0, list.right() + gap / 2.0] {
        ctx.scene.fill(
            Rect::new(sep, body.y, 1.0, body.h),
            crate::geometry::with_alpha(t.border, 0.3),
        );
    }
    let (_, pairing) = crate::panels::link::draw_device(ctx, left, state);
    let l = &state.link;
    if pairing || !l.texts_paired {
        if !pairing {
            ctx.label_small(
                Rect::new(list.x, list.y, list.w, line),
                if l.daemon {
                    "texts: Google Messages not paired"
                } else {
                    "eDEX Link is not running"
                },
                t.text_dim,
            );
        }
        return;
    }
    ctx.heading(Rect::new(list.x, list.y, list.w, line), "TEXTS");
    crate::panels::link::draw_list(
        ctx,
        Rect::new(list.x, list.y + line + 6.0, list.w, list.h - line - 6.0),
        state,
    );
    let editing = state.shell_focused || state.overlay.is_some();
    crate::panels::link::draw_thread(ctx, thread, state, editing, false);
}
