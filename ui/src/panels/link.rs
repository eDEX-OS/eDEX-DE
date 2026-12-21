//! The PHONE panel (eDEX Link): connection status, pairing with a QR code, quick actions, and
//! texts (Google Messages through `edex-linkd`) with a reply box.

use crate::geometry::Rect;
use crate::hit::{HitTarget, LinkAction, PanelItem};
use crate::state::{LinkView, ShellState};
use crate::widgets::Ctx;

fn target(a: LinkAction) -> HitTarget {
    HitTarget::Panel(PanelItem::Link(a))
}

/// The dark modules of a QR code for `data` (size × size, row-major).
pub fn qr_modules(data: &str) -> Option<(usize, Vec<bool>)> {
    let code = qrcode::QrCode::with_error_correction_level(data, qrcode::EcLevel::M).ok()?;
    let w = code.width();
    let colors = code.to_colors();
    Some((
        w,
        colors.iter().map(|c| *c == qrcode::Color::Dark).collect(),
    ))
}

/// Draw a QR code filling `r` (square, with a light quiet zone so phones read it on a dark theme).
pub fn draw_qr(ctx: &mut Ctx, r: Rect, data: &str) {
    let Some((w, dark)) = qr_modules(data) else {
        return;
    };
    let side = r.w.min(r.h);
    let quiet = 2.0;
    let cell = (side / (w as f32 + quiet * 2.0)).floor().max(1.0);
    let total = cell * (w as f32 + quiet * 2.0);
    let x0 = r.x + (r.w - total) / 2.0;
    let y0 = r.y;
    ctx.scene
        .fill(Rect::new(x0, y0, total, total), [1.0, 1.0, 1.0, 1.0]);
    for row in 0..w {
        for col in 0..w {
            if dark[row * w + col] {
                ctx.scene.fill(
                    Rect::new(
                        x0 + (col as f32 + quiet) * cell,
                        y0 + (row as f32 + quiet) * cell,
                        cell,
                        cell,
                    ),
                    [0.0, 0.0, 0.0, 1.0],
                );
            }
        }
    }
}

/// Word-wrap `text` to `width` (at most 8 lines; the last one is cut with "…").
fn wrap(ctx: &Ctx, text: &str, width: f32, size: f32) -> Vec<String> {
    let mut out = Vec::new();
    for para in text.lines() {
        let mut cur = String::new();
        for word in para.split_whitespace() {
            let next = if cur.is_empty() {
                word.to_string()
            } else {
                format!("{cur} {word}")
            };
            if ctx.text_w(&next, size) > width && !cur.is_empty() {
                out.push(std::mem::take(&mut cur));
                cur = word.to_string();
            } else {
                cur = next;
            }
        }
        out.push(cur);
    }
    if out.len() > 8 {
        out.truncate(8);
        if let Some(last) = out.last_mut() {
            last.push('…');
        }
    }
    out.iter().map(|l| ctx.fit_text(l, width, size)).collect()
}

fn status_line(l: &LinkView) -> String {
    if !l.daemon {
        return "eDEX Link is not running".into();
    }
    match (&l.paired, &l.link) {
        (None, _) => "no phone paired".into(),
        (Some(name), None) => format!("{name} · offline"),
        (Some(name), Some(link)) => {
            let via = match link.as_str() {
                "lan" => "Wi-Fi",
                "bt" => "Bluetooth",
                "tailnet" => "Tailscale",
                "relay" => "relay",
                "p2p" => "Wi-Fi Direct",
                other => other,
            };
            let bat = l
                .battery
                .map(|(b, c)| format!(" · {b}%{}", if c { " ⚡" } else { "" }))
                .unwrap_or_default();
            format!("{name} · ● {via}{bat}")
        }
    }
}

/// Status line, pairing (QR, check code) and the quick actions. Returns the y below them and
/// whether a pairing screen took the area (nothing else should be drawn then).
pub fn draw_device(ctx: &mut Ctx, area: Rect, state: &ShellState) -> (f32, bool) {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w) = (area.x, area.w);
    let mut y = area.y;
    let online = l.link.is_some();
    ctx.label(
        Rect::new(x, y, w, line),
        &status_line(l),
        if online {
            t.text_primary
        } else {
            t.text_secondary
        },
    );
    y += line + 6.0;
    if let Some(uri) = &l.pairing_uri {
        ctx.label_small(
            Rect::new(x, y, w, line),
            "Scan in the eDEX Launcher → eDEX Link",
            t.text_secondary,
        );
        y += line;
        let side = w.min(area.h * 0.55).min(420.0);
        draw_qr(ctx, Rect::new(x, y, w, side), uri);
        y += side + 6.0;
        if let Some(sas) = &l.sas {
            ctx.label_small(
                Rect::new(x, y, w, line),
                "Same code on the phone?",
                t.text_secondary,
            );
            y += line;
            ctx.label(Rect::new(x, y, w, line), sas, t.text_primary);
            y += line + 6.0;
            let bw = (w - 6.0) / 2.0;
            ctx.button(
                Rect::new(x, y, bw, line + 8.0),
                "CONFIRM",
                target(LinkAction::ConfirmPair),
                true,
                true,
            );
            ctx.button(
                Rect::new(x + bw + 6.0, y, bw, line + 8.0),
                "REJECT",
                target(LinkAction::CancelPair),
                false,
                true,
            );
        } else {
            ctx.button(
                Rect::new(x, y, w, line + 8.0),
                "CANCEL",
                target(LinkAction::CancelPair),
                false,
                true,
            );
        }
        return (y + line + 14.0, true);
    }
    if l.daemon && l.paired.is_none() {
        ctx.button(
            Rect::new(x, y, w, line + 8.0),
            "PAIR A PHONE",
            target(LinkAction::Pair),
            false,
            true,
        );
        y += line + 14.0;
    }
    if l.paired.is_some() {
        let bw = (w - 8.0) / 3.0;
        let bh = line + 6.0;
        ctx.button(
            Rect::new(x, y, bw, bh),
            if l.ringing { "STOP" } else { "RING" },
            target(LinkAction::Ring),
            false,
            online,
        );
        ctx.button(
            Rect::new(x + bw + 4.0, y, bw, bh),
            "CLIP",
            target(LinkAction::SendClipboard),
            false,
            online,
        );
        ctx.button(
            Rect::new(x + (bw + 4.0) * 2.0, y, bw, bh),
            "UNPAIR",
            target(LinkAction::Unpair),
            false,
            true,
        );
        y += bh + 8.0;
    }
    if !l.status.is_empty() {
        let s = ctx.fit_text(&l.status, w, ctx.small());
        ctx.label_small(Rect::new(x, y, w, line), &s, t.text_dim);
        y += line;
    }
    (y, false)
}

/// The conversation list.
pub fn draw_list(ctx: &mut Ctx, area: Rect, state: &ShellState) {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w) = (area.x, area.w);
    let mut y = area.y;
    if l.conversations.is_empty() {
        let msg = if l.texts_connected {
            "loading conversations…"
        } else {
            "connecting to Google Messages…"
        };
        ctx.label_small(Rect::new(x, y, w, line), msg, t.text_dim);
    }
    let row_h = line * 2.0 + 4.0;
    for (i, c) in l.conversations.iter().enumerate() {
        if y + row_h > area.bottom() {
            break;
        }
        let r = Rect::new(x - 2.0, y, w + 4.0, row_h);
        ctx.row(
            r,
            l.selected == Some(i),
            target(LinkAction::Conversation(i)),
        );
        let name = ctx.fit_text(&c.name, w - 40.0, ctx.font());
        ctx.label(
            Rect::new(x, y + 1.0, w - 40.0, line),
            &name,
            if c.unread > 0 {
                t.text_primary
            } else {
                t.text_secondary
            },
        );
        if c.unread > 0 {
            ctx.label_right(
                Rect::new(x, y + 1.0, w, line),
                &c.unread.to_string(),
                t.border,
            );
        }
        let snip = ctx.fit_text(&c.snippet, w, ctx.small());
        ctx.label_small(Rect::new(x, y + line, w, line), &snip, t.text_dim);
        y += row_h;
    }
}

/// The open conversation: wrapped bubbles above a reply box. `back` draws the ‹ BACK button
/// (the panel; the app shows the list beside it).
pub fn draw_thread(ctx: &mut Ctx, area: Rect, state: &ShellState, editing: bool, back: bool) {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w) = (area.x, area.w);
    let mut y = area.y;
    let Some(conv) = l.selected.and_then(|i| l.conversations.get(i)) else {
        ctx.label_small(
            Rect::new(x, y, w, line),
            "choose a conversation",
            t.text_dim,
        );
        return;
    };
    let name_x = if back {
        ctx.button(
            Rect::new(x, y, 60.0, line + 4.0),
            "‹ BACK",
            target(LinkAction::Back),
            false,
            true,
        );
        x + 70.0
    } else {
        x
    };
    let name = ctx.fit_text(&conv.name, w - (name_x - x), ctx.font());
    ctx.label(
        Rect::new(name_x, y + 2.0, w - (name_x - x), line),
        &name,
        t.text_primary,
    );
    y += line + 10.0;
    let bottom = area.bottom();
    let input_h = line + 10.0;
    let mut yy = bottom - input_h - 6.0;
    let small = ctx.small();
    let max_w = (w * 0.85).min(560.0);
    for m in l.messages.iter().rev() {
        let lines = wrap(ctx, &m.text, max_w - 12.0, small);
        let lh = line * 0.9;
        let h = lines.len() as f32 * lh + 6.0;
        yy -= h + 3.0;
        if yy < y {
            break;
        }
        let tw = lines
            .iter()
            .map(|s| ctx.text_w(s, small))
            .fold(0.0, f32::max)
            .min(max_w - 12.0)
            + 12.0;
        let bx = if m.from_me { x + w - tw } else { x };
        let fill = if m.from_me {
            ctx.tint(t.border, 0.18)
        } else {
            ctx.tint(t.border, 0.07)
        };
        ctx.scene.fill_rounded(Rect::new(bx, yy, tw, h), fill, 4.0);
        for (i, s) in lines.iter().enumerate() {
            ctx.label_small(
                Rect::new(bx + 6.0, yy + 3.0 + i as f32 * lh, tw - 12.0, lh),
                s,
                t.text_primary,
            );
        }
    }
    ctx.text_input_at(
        Rect::new(x, bottom - input_h, w - 64.0, input_h),
        &l.input,
        "reply…",
        editing,
        false,
        l.caret,
        None,
        target(LinkAction::Input),
    );
    ctx.button(
        Rect::new(x + w - 58.0, bottom - input_h, 58.0, input_h),
        "SEND",
        target(LinkAction::Send),
        false,
        !l.input.trim().is_empty() && l.texts_connected,
    );
}

/// Texts not paired yet: the pairing button, or the emoji to tap while pairing runs.
pub fn draw_texts_unpaired(ctx: &mut Ctx, area: Rect, state: &ShellState) {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w) = (area.x, area.w);
    if !l.daemon {
        ctx.label_small(
            Rect::new(x, area.y, w, line),
            "eDEX Link is not running",
            t.text_dim,
        );
        return;
    }
    if let Some(emoji) = &l.texts_emoji {
        ctx.label_small(
            Rect::new(x, area.y, w, line),
            "On your phone, in Google Messages, tap:",
            t.text_secondary,
        );
        ctx.label(
            Rect::new(x, area.y + line + 4.0, w, line),
            emoji,
            t.text_primary,
        );
        return;
    }
    if l.texts_pairing {
        ctx.label_small(
            Rect::new(x, area.y, w, line),
            "sign in to Google in the window that opened…",
            t.text_secondary,
        );
        return;
    }
    ctx.label_small(
        Rect::new(x, area.y, w, line),
        "Texts come from Google Messages on your phone.",
        t.text_dim,
    );
    ctx.button(
        Rect::new(x, area.y + line + 4.0, w, line + 8.0),
        "PAIR GOOGLE MESSAGES",
        target(LinkAction::PairTexts),
        false,
        true,
    );
}

/// The PHONE side panel: device and actions, then texts (list or the open thread).
pub fn draw(ctx: &mut Ctx, inner: Rect, state: &ShellState, editing: bool) {
    let l = &state.link;
    let line = ctx.line();
    let pad = 6.0;
    let area = Rect::new(
        inner.x + pad,
        inner.y + 2.0,
        inner.w - pad * 2.0,
        inner.h - 2.0,
    );
    // The whole panel takes dropped files (pushed first, so controls on top still win).
    ctx.hits.push(inner, target(LinkAction::Area));
    let (mut y, pairing) = draw_device(ctx, area, state);
    if pairing {
        return;
    }
    if !l.texts_paired {
        draw_texts_unpaired(ctx, Rect::new(area.x, y, area.w, area.bottom() - y), state);
        return;
    }
    ctx.heading(Rect::new(area.x, y, area.w, line), "TEXTS");
    y += line + 4.0;
    let rest = Rect::new(area.x, y, area.w, area.bottom() - y);
    if l.selected.is_some() {
        draw_thread(ctx, rest, state, editing, true);
    } else {
        draw_list(ctx, rest, state);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn qr_for_a_pairing_uri() {
        let uri = "edexlink://pair?v=1&id=30b04352f0041a947bb35c0c35e207ff&n=nullsector&fp=z4fkHUGqErpEqVRTvGew_0pVCSTpA1OsV0VFllTqph0&c=8hftfajm8z&p=47820&h=192.168.25.77,100.90.62.61&r=wss%3A%2F%2Flink-relay.aricummings.com%2Fv1";
        let (w, dark) = qr_modules(uri).unwrap();
        assert!(w >= 41, "version ≥ 6 for this length");
        assert_eq!(dark.len(), w * w);
        // The three finder patterns: their corners are dark.
        assert!(dark[0] && dark[w - 1] && dark[(w - 1) * w]);
    }

    #[test]
    fn status_lines() {
        let mut l = LinkView::default();
        assert_eq!(status_line(&l), "eDEX Link is not running");
        l.daemon = true;
        assert_eq!(status_line(&l), "no phone paired");
        l.paired = Some("Pixel".into());
        assert_eq!(status_line(&l), "Pixel · offline");
        l.link = Some("tailnet".into());
        l.battery = Some((64, true));
        assert_eq!(status_line(&l), "Pixel · ● Tailscale · 64% ⚡");
    }
}
