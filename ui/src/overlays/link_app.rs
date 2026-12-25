//! The eDEX Link app (PLAN §5): conversations on the left, the open thread in the middle, and on
//! the right the phone (status, pairing, actions, device details), transfers in progress and the
//! notifications mirrored from the phone.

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
    let list_w = (body.w * 0.24).clamp(220.0, 340.0);
    let side_w = (body.w * 0.26).clamp(250.0, 380.0);
    let list = Rect::new(body.x, body.y, list_w, body.h);
    let side = Rect::new(body.right() - side_w, body.y, side_w, body.h);
    let thread = Rect::new(
        list.right() + gap,
        body.y,
        side.x - gap - list.right() - gap,
        body.h,
    );
    for sep in [list.right() + gap / 2.0, side.x - gap / 2.0] {
        ctx.scene.fill(
            Rect::new(sep, body.y, 1.0, body.h),
            crate::geometry::with_alpha(t.border, 0.3),
        );
    }
    let l = &state.link;
    // Pairing a phone: the QR code and the check get the wide middle column.
    if l.pairing_uri.is_some() {
        ctx.heading(
            Rect::new(thread.x, thread.y, thread.w, line),
            "PAIR A PHONE",
        );
        let area = Rect::new(
            thread.x,
            thread.y + line + 8.0,
            thread.w.min(460.0),
            thread.h - line - 8.0,
        );
        crate::panels::link::draw_device(ctx, area, state);
        return;
    }
    // Right: the phone, its details, transfers, notifications.
    ctx.heading(Rect::new(side.x, side.y, side.w, line), "PHONE");
    let (mut y, _) = crate::panels::link::draw_device(
        ctx,
        Rect::new(side.x, side.y + line + 6.0, side.w, side.h - line - 6.0),
        state,
    );
    y = crate::panels::link::draw_details(
        ctx,
        Rect::new(side.x, y, side.w, side.bottom() - y),
        state,
    );
    y = crate::panels::link::draw_transfers(
        ctx,
        Rect::new(side.x, y, side.w, side.bottom() - y),
        state,
    );
    crate::panels::link::draw_notifications(
        ctx,
        Rect::new(side.x, y, side.w, side.bottom() - y),
        state,
    );
    let editing = state.shell_focused || state.overlay.is_some();
    // Left: conversations.
    if crate::panels::link::texts_prompt(l) {
        crate::panels::link::draw_texts_unpaired(ctx, list, state);
        crate::panels::link::draw_thread(ctx, thread, state, editing, false);
        return;
    }
    ctx.heading(Rect::new(list.x, list.y, list.w, line), "TEXTS");
    let rest = crate::panels::link::draw_google_offer(
        ctx,
        Rect::new(list.x, list.y + line + 6.0, list.w, list.h - line - 6.0),
        state,
    );
    crate::panels::link::draw_list(ctx, rest, state);
    // Middle: the thread.
    crate::panels::link::draw_thread(ctx, thread, state, editing, false);
}
