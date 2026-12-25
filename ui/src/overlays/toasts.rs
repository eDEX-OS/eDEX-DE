//! Toast notifications and the volume/brightness OSD, drawn on the toast surface.

use std::time::Duration;

use crate::{
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

pub const TOAST_W: f32 = 380.0;
pub const OSD_DURATION: Duration = Duration::from_millis(1600);

/// Height needed for the toast surface given the current toasts and OSD.
pub fn required_height(state: &ShellState, line: f32) -> f32 {
    let mut h = 0.0;
    for toast in &state.toasts {
        h += toast_height(toast, &state.metrics, line) + 8.0;
    }
    // Toasts that are leaving still take their (shrinking) space until they are gone.
    for (_, toast, _) in &state.motion.toasts_out {
        h += toast_height(toast, &state.metrics, line) + 8.0;
    }
    if state.osd.is_some() {
        h += line * 3.0 + 8.0;
    }
    if let Some(w) = &state.wispr {
        h += wispr_height(w, line) + 8.0;
    }
    h + 8.0
}

/// Body layout: (wrapped line count, line height) for the toast body in the small font.
fn body_layout(body: &str, metrics: &crate::layout::Metrics) -> (usize, f32) {
    if body.trim().is_empty() {
        return (0, 0.0);
    }
    let small = (metrics.ui_font * 0.85).round();
    let cw = crate::widgets::char_w(metrics) * small / metrics.ui_font.max(1.0);
    let cols = ((TOAST_W - 24.0) / cw.max(1.0)).floor().max(10.0) as usize;
    let mut lines = 0;
    for para in body.lines() {
        let mut col = 0;
        lines += 1;
        for word in para.split_whitespace() {
            let n = word.chars().count();
            if col > 0 && col + 1 + n > cols {
                lines += 1;
                col = n;
            } else {
                col += if col > 0 { 1 + n } else { n };
            }
        }
    }
    (lines.min(6), (small * 1.4).round())
}

fn toast_height(
    toast: &crate::state::ToastView,
    metrics: &crate::layout::Metrics,
    line: f32,
) -> f32 {
    let (n, lh) = body_layout(&toast.body, metrics);
    let actions = if toast.actions.is_empty() {
        0.0
    } else {
        line * 1.4 + 10.0
    };
    let reply = if toast.reply.is_some() {
        line * 1.5 + 8.0
    } else {
        0.0
    };
    // app name + summary, body, reply box, actions, padding
    6.0 + line * 2.0 + 4.0 + n as f32 * lh + reply + actions + 10.0
}

pub fn draw(ctx: &mut Ctx, area: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let mut y = area.y + 8.0;
    let x = area.right() - TOAST_W - 8.0;

    if let Some(w) = &state.wispr {
        let h = wispr_height(w, line);
        draw_wispr(ctx, Rect::new(x, y, TOAST_W, h), w, state.now);
        y += h + 8.0;
    }

    if let Some(osd) = &state.osd {
        // A negative value is a plain message (preset switched, recording, …): no meter.
        let meter = osd.value >= 0.0;
        let r = Rect::new(x, y, TOAST_W, if meter { line * 3.0 } else { line + 16.0 });
        ctx.scene
            .panel(r, with_alpha(t.panel_bg, 0.95), t.border, 1.0, 0.5);
        let label = if osd.muted {
            format!("{}  MUTED", osd.label)
        } else if meter {
            format!("{}  {:.0}%", osd.label, osd.value * 100.0)
        } else {
            osd.label.clone()
        };
        ctx.scene.text_bold(
            Rect::new(r.x + 12.0, r.y + 8.0, r.w - 24.0, line),
            ctx.metrics.ui_font,
            t.text_primary,
            Align::Left,
            label,
        );
        if meter {
            let bar = Rect::new(r.x + 12.0, r.y + line + 14.0, r.w - 24.0, 8.0);
            ctx.scene.bar(
                bar,
                osd.value,
                with_alpha(t.text_secondary, 0.2),
                if osd.muted { t.text_dim } else { t.border },
            );
        }
        y += r.h + 8.0;
    }

    // Current toasts plus the ones leaving, at the index they had; arriving toasts slide in
    // from the right, leaving ones slide out and collapse so the rest move up smoothly.
    let now = state.now;
    let mut list: Vec<(&crate::state::ToastView, f32, bool)> = state
        .toasts
        .iter()
        .map(|toast| {
            let p = if state.animations {
                crate::motion::presence(state.motion.toasts_in.get(&toast.id).copied(), now)
            } else {
                1.0
            };
            (toast, p, false)
        })
        .collect();
    for (idx, toast, anim) in &state.motion.toasts_out {
        let at = (*idx).min(list.len());
        list.insert(at, (toast, anim.presence(now), true));
    }
    for (toast, p, leaving) in list {
        let mark = ctx.scene.mark();
        let hits_before = ctx.hits.len();
        let icon = toast.icon.as_ref().and_then(|k| state.icons.get(k));
        let h = draw_toast(ctx, toast, icon, x, y);
        if leaving {
            ctx.hits.truncate(hits_before);
        }
        ctx.scene.fade_since(mark, p, (1.0 - p) * 48.0, 0.0);
        y += (h + 8.0) * if leaving { p } else { 1.0 };
    }
}

/// Draw one toast with its top-left at (`x`, `y`); returns its height.
fn draw_toast(
    ctx: &mut Ctx,
    toast: &crate::state::ToastView,
    icon: Option<&std::sync::Arc<crate::scene::ImageData>>,
    x: f32,
    y: f32,
) -> f32 {
    let t = ctx.theme;
    let line = ctx.line();
    let h = toast_height(toast, ctx.metrics, line);
    let r = Rect::new(x, y, TOAST_W, h);
    let accent = match toast.urgency {
        2 => t.error,
        0 => t.text_secondary,
        _ => t.border,
    };
    ctx.scene.panel(r, t.panel_bg, accent, 1.0, 0.4);
    ctx.scene.fill(Rect::new(r.x, r.y, 3.0, r.h), accent);
    ctx.hits.push(r, HitTarget::Toast(toast.id));
    let s = ctx.small();
    // The app icon (phone notifications carry theirs) before the app name.
    let name_x = match icon {
        Some(img) => {
            let side = (line - 2.0).max(8.0);
            ctx.scene.image(
                Rect::new(r.x + 12.0, r.y + 6.0 + (line - side) / 2.0, side, side),
                img,
                crate::scene::ImageOptions::icon(),
            );
            r.x + 12.0 + side + 6.0
        }
        None => r.x + 12.0,
    };
    ctx.scene.text_bold(
        Rect::new(name_x, r.y + 6.0, r.right() - 28.0 - name_x, line),
        s,
        accent,
        Align::Left,
        toast.app.to_ascii_uppercase(),
    );
    let close = Rect::new(r.right() - 26.0, r.y + 4.0, 22.0, line);
    ctx.scene
        .text_aligned(close, ctx.metrics.ui_font, t.text_dim, Align::Center, "×");
    ctx.hits.push(close, HitTarget::Toast(toast.id));
    ctx.scene.text_bold(
        Rect::new(r.x + 12.0, r.y + 6.0 + line, r.w - 24.0, line),
        ctx.metrics.ui_font,
        t.text_primary,
        Align::Left,
        toast.summary.clone(),
    );
    let mut by = r.y + 6.0 + line * 2.0 + 4.0;
    let (n, lh) = body_layout(&toast.body, ctx.metrics);
    if n > 0 {
        let body_h = n as f32 * lh;
        ctx.scene.paragraph(
            Rect::new(r.x + 12.0, by, r.w - 24.0, body_h),
            s,
            t.text_secondary,
            toast.body.clone(),
        );
        by += body_h;
    }
    if let Some((text, caret)) = &toast.reply {
        // The inline reply box (keys go to the toast while it is open).
        let br = Rect::new(r.x + 12.0, by + 6.0, r.w - 24.0, line * 1.5);
        ctx.scene
            .panel(br, with_alpha(t.border, 0.08), t.border, 1.0, 0.3);
        let shown = if text.is_empty() {
            "type a reply, Enter sends".to_string()
        } else {
            let mut v = text.clone();
            let at = (*caret).min(v.len());
            let at = if v.is_char_boundary(at) { at } else { v.len() };
            v.insert(at, '\u{258f}');
            v
        };
        ctx.scene.text_aligned(
            Rect::new(br.x + 8.0, br.y + line * 0.25, br.w - 16.0, line),
            s,
            if text.is_empty() {
                t.text_dim
            } else {
                t.text_primary
            },
            Align::Left,
            shown,
        );
        by += line * 1.5 + 8.0;
    }
    if !toast.actions.is_empty() {
        let mut ax = r.x + 12.0;
        for (i, (_key, label)) in toast.actions.iter().enumerate().take(3) {
            let w = (label.chars().count() as f32 * ctx.metrics.cell_w * 0.9).round() + 20.0;
            let ar = Rect::new(ax, by + 6.0, w, line * 1.4);
            ctx.button(
                ar,
                label,
                HitTarget::ToastAction(toast.id, i as u8),
                false,
                true,
            );
            ax += w + 8.0;
        }
    }
    if toast.progress > 0.0 {
        ctx.scene.fill(
            Rect::new(
                r.x + 3.0,
                r.bottom() - 2.0,
                (r.w - 3.0) * toast.progress.clamp(0.0, 1.0),
                2.0,
            ),
            with_alpha(accent, 0.6),
        );
    }
    h
}

fn wispr_height(w: &crate::state::WisprView, line: f32) -> f32 {
    use crate::state::WisprPhase;
    match w.phase {
        WisprPhase::Typed | WisprPhase::Sent | WisprPhase::Error if !w.text.is_empty() => {
            line * 3.4 + 12.0
        }
        _ => line + 20.0,
    }
}

/// The Wispr Flow bubble: a quiet pill that follows Wispr's real state: a breathing dot while
/// it listens, "transcribing" until its transcript exists, then the outcome.
fn draw_wispr(ctx: &mut Ctx, r: Rect, w: &crate::state::WisprView, now: std::time::Instant) {
    use crate::state::WisprPhase;
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let fill = ctx.tint(t.border, 0.06);
    ctx.scene.fill_rounded(r, fill, r.h.min(line + 20.0) / 2.0);
    ctx.scene.stroke(r, with_alpha(t.border, 0.35), 1.0);
    let secs = now.saturating_duration_since(w.since).as_secs_f32();
    let (dot, title, color) = match w.phase {
        WisprPhase::Listening => {
            let on = ((secs * 2.0) as u32).is_multiple_of(2);
            (
                if on { "●" } else { "○" },
                format!("LISTENING  {:.0}s", secs),
                t.error,
            )
        }
        WisprPhase::Transcribing => ("◐", "WISPR · transcribing…".to_string(), t.border),
        WisprPhase::Typed => ("✓", "WISPR · typed".to_string(), t.border),
        WisprPhase::Sent => (
            "✓",
            if w.detail.is_empty() {
                "WISPR · pasted".to_string()
            } else if w.detail == "the clipboard" {
                "WISPR · copied to the clipboard".to_string()
            } else {
                format!("WISPR · pasted into {}", w.detail)
            },
            t.border,
        ),
        WisprPhase::Nothing => ("–", format!("WISPR · {}", w.text), t.text_secondary),
        WisprPhase::Error => ("!", "WISPR".to_string(), t.warning),
    };
    let row = Rect::new(r.x + 14.0, r.y + 10.0, r.w - 28.0, line);
    ctx.scene.text_bold(
        Rect::new(row.x, row.y, 18.0, line),
        ctx.font(),
        color,
        Align::Left,
        dot,
    );
    ctx.scene.text_bold(
        Rect::new(row.x + 22.0, row.y, row.w - 22.0, line),
        small,
        t.text_primary,
        Align::Left,
        title,
    );
    if matches!(
        w.phase,
        WisprPhase::Typed | WisprPhase::Sent | WisprPhase::Error
    ) && !w.text.is_empty()
    {
        let body = Rect::new(r.x + 14.0, r.y + line + 14.0, r.w - 28.0, line * 2.2);
        ctx.scene
            .paragraph(body, small, t.text_secondary, w.text.clone());
    }
}
