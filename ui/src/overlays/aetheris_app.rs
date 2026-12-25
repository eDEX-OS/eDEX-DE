//! The Aetheris app window: the web app's desktop workspace (rail, transcript, inspector, status
//! bar) when there is room, its phone layout otherwise. See `ae.rs`.

use crate::{
    geometry::Rect,
    hit::HitTarget,
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

pub fn draw(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.backdrop(screen);
    // Nearly the whole screen, like a full web page; a little margin keeps it reading as eDEX.
    let w = (screen.w - 32.0).min(2400.0);
    let h = screen.h - 28.0;
    let panel = screen.centered(w, h).round();
    let inner = ctx.frame(panel, Some("AETHERIS"));
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    let close = Rect::new(panel.right() - 30.0, panel.y + 2.0, 26.0, line);
    ctx.scene.text_aligned(
        close,
        ctx.metrics.ui_font,
        t.text_secondary,
        Align::Center,
        "×",
    );
    ctx.hits.push(close, HitTarget::OverlayClose);
    if inner.w >= super::ae::WIDE_MIN {
        super::ae::draw_wide(ctx, inner, state, state.ae.editing);
    } else {
        super::ae::draw_narrow(ctx, inner, state, state.ae.editing);
    }
    super::ae::usage_panel(ctx, inner, &state.ae);
}
