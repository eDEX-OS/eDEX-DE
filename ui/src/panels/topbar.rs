//! Top bar: logo, hostname, workspaces, active window, keyboard layout, clock.

use crate::{
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

pub fn draw(ctx: &mut Ctx, rect: Rect, state: &ShellState) {
    let t = ctx.theme;
    ctx.scene.fill(rect, t.panel_bg);
    ctx.scene.hline(
        rect.x,
        rect.bottom() - 1.0,
        rect.w,
        with_alpha(t.border, 0.6),
    );
    let line = ctx.line();
    let ty = rect.y + (rect.h - line) / 2.0;
    let mut x = rect.x + 12.0;

    // Logo block
    let logo_w = 96.0;
    let logo = Rect::new(x, rect.y + 4.0, logo_w, rect.h - 8.0);
    ctx.scene.fill(logo, with_alpha(t.border, 0.15));
    ctx.scene.stroke(logo, t.border, 1.0);
    let size = ctx.font();
    ctx.scene.text_bold(
        Rect::new(logo.x, ty, logo.w, line),
        size,
        t.border,
        Align::Center,
        "eDEX-DE",
    );
    ctx.hits.push(logo, HitTarget::Launcher);
    x += logo_w + 14.0;

    // Host
    let host = format!("{}@{}", state.username, state.hostname);
    let host_w = ctx.text_w(&host, ctx.font()).round() + 8.0;
    ctx.label(Rect::new(x, ty, host_w, line), &host, t.text_secondary);
    x += host_w + 16.0;

    // Workspaces
    if state.hypr_connected && !state.workspaces.is_empty() {
        let ws_h = rect.h - 10.0;
        for ws in &state.workspaces {
            let w = if ws.name.chars().count() > 2 {
                40.0
            } else {
                ws_h
            };
            let r = Rect::new(x, rect.y + 5.0, w, ws_h);
            let (fill, fg) = if ws.active {
                (t.border, t.background)
            } else if ws.windows > 0 {
                (with_alpha(t.border, 0.25), t.text_primary)
            } else {
                (with_alpha(t.border, 0.08), t.text_dim)
            };
            ctx.scene.fill(r, fill);
            let s = ctx.small();
            ctx.scene.text_aligned(
                Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w, line),
                s,
                fg,
                Align::Center,
                ws.name.clone(),
            );
            ctx.hits.push(r, HitTarget::Workspace(ws.id.max(0) as u32));
            x += w + 4.0;
        }
        x += 12.0;
    }

    // Live ISO install button
    let mut right = rect.right() - 12.0;
    if state.live_iso {
        let w = 150.0;
        let r = Rect::new(right - w, rect.y + 5.0, w, rect.h - 10.0);
        ctx.scene
            .panel(r, with_alpha(t.accent, 0.2), t.accent, 1.0, 0.8 * ctx.pulse);
        let s = ctx.small();
        ctx.scene.text_bold(
            Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w, line),
            s,
            t.accent,
            Align::Center,
            "▶ INSTALL eDEX-OS",
        );
        ctx.hits.push(r, HitTarget::Install);
        right -= w + 12.0;
    }

    // Clock / date
    let clock = format!("{}  {}", state.date, state.clock);
    // Measured from the UI font (bold runs a little wider), so it never clips at the edge.
    let clock_w = (ctx.text_w(&clock, ctx.metrics.ui_font) * 1.08).round() + 12.0;
    let cr = Rect::new(right - clock_w, ty, clock_w, line);
    ctx.scene
        .text_bold(cr, ctx.metrics.ui_font, t.text_primary, Align::Right, clock);
    ctx.hits.push(cr, HitTarget::Clock);
    right -= clock_w + 16.0;

    // Over a fullscreen app (edge reveal): hand it the whole screen.
    if state.fullscreen_app {
        let s = ctx.small();
        let label = "⛶ EXCLUSIVE";
        let w = ctx.text_w(label, s) + 16.0;
        let r = Rect::new(right - w, rect.y + 6.0, w, rect.h - 12.0);
        ctx.chip_sized(
            r,
            label,
            true,
            HitTarget::Bar(crate::hit::BarItem::Exclusive),
            s,
        );
        right -= w + 12.0;
    }

    // Keyboard layout
    let kb = state.kb_layout.to_ascii_uppercase();
    let kb_w = ctx.text_w(&kb, ctx.font()).round() + 8.0;
    ctx.label_right(
        Rect::new(right - kb_w, ty, kb_w, line),
        &kb,
        t.text_secondary,
    );
    right -= kb_w + 16.0;

    // eDEX Link: the phone mark (hidden while Link is off); opens the PHONE panel.
    if let Some(m) = state.link.mark() {
        let c = crate::panels::bar::link_color(ctx, m.tone);
        let s = ctx.small();
        let text = format!("{} {}", crate::panels::bar::glyph::PHONE, m.label);
        let tw = ctx.text_w(&text, s).ceil() + 4.0;
        let pw = if m.progress.is_some() { 30.0 } else { 0.0 };
        let r = Rect::new(right - tw - pw, rect.y, tw + pw, rect.h);
        ctx.scene.text_aligned(
            Rect::new(r.x, ty, tw, line),
            s,
            c,
            Align::Left,
            text,
        );
        if let Some(p) = m.progress {
            let bh = 4.0;
            ctx.scene.bar(
                Rect::new(r.x + tw + 2.0, rect.y + (rect.h - bh) / 2.0, pw - 4.0, bh),
                p,
                with_alpha(c, 0.18),
                c,
            );
        }
        ctx.hits
            .push(r, HitTarget::Bar(crate::hit::BarItem::Link));
        right -= r.w + 16.0;
    }

    // System tray (StatusNotifierItem): icons right-aligned before the keyboard layout; when
    // they don't fit in a third of the free space, the rest go behind a "+N" chip.
    if !state.tray.is_empty() {
        let d = (rect.h - 12.0).clamp(14.0, 22.0);
        let slot = d + 8.0;
        let budget = ((right - x) / 3.0).max(slot);
        let fit = (budget / slot).floor().max(1.0) as usize;
        // Active items come first in the list; passive ones only show in the overflow.
        let active = state.tray.iter().filter(|i| !i.passive).count();
        let n = state.tray.len();
        let shown = if active <= fit && active == n {
            active
        } else {
            active.min(fit.saturating_sub(1))
        };
        let s = ctx.small();
        if shown < n {
            let label = format!("+{}", n - shown);
            let w = ctx.text_w(&label, s) + 14.0;
            let r = Rect::new(right - w, rect.y + 6.0, w, rect.h - 12.0);
            ctx.chip_sized(
                r,
                &label,
                false,
                HitTarget::Tray(crate::hit::TRAY_OVERFLOW),
                s,
            );
            right -= w + 8.0;
        }
        for i in (0..shown).rev() {
            let item = &state.tray[i];
            let slot_r = Rect::new(right - slot, rect.y, slot, rect.h);
            let r = Rect::new(slot_r.x + 4.0, rect.y + (rect.h - d) / 2.0, d, d);
            match item.icon.as_ref().and_then(|k| state.icons.get(k)) {
                Some(img) => ctx.scene.image(r, img, crate::scene::ImageOptions::icon()),
                None => {
                    let initial = item
                        .title
                        .chars()
                        .chain(item.id.chars())
                        .find(|c| c.is_alphanumeric())
                        .unwrap_or('•')
                        .to_ascii_uppercase();
                    ctx.scene.text_aligned(
                        Rect::new(slot_r.x, ty, slot_r.w, line),
                        s,
                        t.text_secondary,
                        Align::Center,
                        initial.to_string(),
                    );
                }
            }
            if item.needs_attention {
                ctx.scene
                    .fill(Rect::new(r.x, rect.bottom() - 4.0, r.w, 2.0), t.warning);
            }
            ctx.hits.push(slot_r, HitTarget::Tray(i));
            right -= slot;
        }
        right -= 10.0;
    }

    // Active window title (center, remaining space)
    if right > x + 40.0 {
        let title = state
            .active_window
            .clone()
            .unwrap_or_else(|| "// no active window".to_string());
        ctx.scene.text_aligned(
            Rect::new(x, ty, right - x, line),
            ctx.metrics.ui_font,
            t.text_secondary,
            Align::Center,
            title,
        );
    }
}
