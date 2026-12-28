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
        // The same offer as text, for a phone that can't scan this screen.
        let shown = ctx.fit_text(uri, w, ctx.small());
        ctx.label_small(Rect::new(x, y, w, line), &shown, t.text_dim);
        y += line + 2.0;
        ctx.button(
            Rect::new(x, y, w, line + 6.0),
            "COPY PAIRING LINK",
            target(LinkAction::CopyPairUri),
            false,
            true,
        );
        y += line + 12.0;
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
        y += bh + 4.0;
        // The phone may have forgotten this laptop (unpaired there): pairing again is always
        // possible, and replaces the old pair.
        if l.daemon {
            ctx.button(
                Rect::new(x, y, w, bh),
                "PAIR AGAIN",
                target(LinkAction::Pair),
                false,
                true,
            );
            y += bh + 8.0;
        }
    }
    y = draw_bluetooth(ctx, Rect::new(x, y, w, area.bottom() - y), state);
    y = draw_kde_prompt(ctx, Rect::new(x, y, w, area.bottom() - y), state);
    if !l.status.is_empty() {
        let s = ctx.fit_text(&l.status, w, ctx.small());
        ctx.label_small(Rect::new(x, y, w, line), &s, t.text_dim);
        y += line;
    }
    (y, false)
}

/// The laptop's Bluetooth adapter (PLAN §3.5): off → say so and offer to turn it on. Returns
/// the y below.
pub fn draw_bluetooth(ctx: &mut Ctx, area: Rect, state: &ShellState) -> f32 {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w, mut y) = (area.x, area.w, area.y);
    if !l.daemon {
        return y;
    }
    match l.bt_adapter {
        Some(true) => {}
        Some(false) => {
            ctx.label_small(
                Rect::new(x, y, w, line),
                "Bluetooth is off: no BT link to the phone",
                t.warning,
            );
            y += line;
            ctx.button(
                Rect::new(x, y, w, line + 6.0),
                "TURN ON BLUETOOTH",
                target(LinkAction::BluetoothOn),
                false,
                true,
            );
            y += line + 12.0;
        }
        None => {
            ctx.label_small(
                Rect::new(x, y, w, line),
                "no Bluetooth adapter: Wi-Fi, Tailscale and relay only",
                t.text_dim,
            );
            y += line + 4.0;
        }
    }
    y
}

/// "KDE Connect is also running": the one-time question. Returns the y below.
pub fn draw_kde_prompt(ctx: &mut Ctx, area: Rect, state: &ShellState) -> f32 {
    let t = ctx.theme;
    let line = ctx.line();
    let (x, w, mut y) = (area.x, area.w, area.y);
    if !state.link.kde_prompt {
        return y;
    }
    let lines = wrap(
        ctx,
        "KDE Connect is also running and will double-notify. Turn off its autostart?",
        w - 12.0,
        ctx.small(),
    );
    let h = lines.len() as f32 * line + line + 18.0;
    ctx.scene.panel(
        Rect::new(x, y, w, h),
        ctx.tint(t.warning, 0.10),
        crate::geometry::with_alpha(t.warning, 0.6),
        1.0,
        0.0,
    );
    let mut ty = y + 4.0;
    for s in &lines {
        ctx.label_small(Rect::new(x + 6.0, ty, w - 12.0, line), s, t.text_primary);
        ty += line;
    }
    let bw = (w - 18.0) / 2.0;
    ctx.button(
        Rect::new(x + 6.0, ty + 4.0, bw, line + 4.0),
        "TURN OFF",
        target(LinkAction::KdeOff),
        true,
        true,
    );
    ctx.button(
        Rect::new(x + 12.0 + bw, ty + 4.0, bw, line + 4.0),
        "KEEP",
        target(LinkAction::KdeKeep),
        false,
        true,
    );
    y += h + 8.0;
    y
}

fn link_name(link: &str) -> &str {
    match link {
        "lan" => "Wi-Fi (same network)",
        "bt" => "Bluetooth",
        "tailnet" => "Tailscale",
        "relay" => "eDEX relay",
        "p2p" => "Wi-Fi Direct",
        other => other,
    }
}

/// Signal bars for 0-4.
fn bars(n: u8) -> String {
    (0..4).map(|i| if i < n { '▮' } else { '▯' }).collect()
}

/// Device status rows for the app's right column: link, battery, network/signal, ringer.
/// Returns the y below.
pub fn draw_details(ctx: &mut Ctx, area: Rect, state: &ShellState) -> f32 {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w, mut y) = (area.x, area.w, area.y);
    if l.paired.is_none() {
        return y;
    }
    let mut rows: Vec<(&str, String)> = vec![(
        "Link",
        l.link
            .as_deref()
            .map(link_name)
            .unwrap_or("offline")
            .to_string(),
    )];
    if let Some((b, c)) = l.battery {
        rows.push((
            "Battery",
            format!("{b}%{}", if c { " · charging" } else { "" }),
        ));
    }
    if let Some(d) = &l.device {
        let net = match d.network.as_str() {
            "wifi" => "Wi-Fi".to_string(),
            "cell" if d.carrier.is_empty() => "mobile".to_string(),
            "cell" => d.carrier.clone(),
            "none" | "" => "no network".to_string(),
            other => other.to_string(),
        };
        let sig = if matches!(d.network.as_str(), "none" | "") {
            String::new()
        } else {
            format!("  {}", bars(d.signal.min(4)))
        };
        rows.push(("Network", format!("{net}{sig}")));
        let mut ringer = if d.ringer.is_empty() {
            "normal".to_string()
        } else {
            d.ringer.clone()
        };
        if d.dnd {
            ringer.push_str(" · do not disturb");
        }
        rows.push(("Ringer", ringer));
    }
    let lw = (w * 0.34).min(90.0);
    for (k, v) in rows {
        ctx.label_small(Rect::new(x, y, lw, line), k, t.text_dim);
        let v = ctx.fit_text(&v, w - lw, ctx.small());
        ctx.label_small(Rect::new(x + lw, y, w - lw, line), &v, t.text_secondary);
        y += line;
    }
    y + 6.0
}

/// Transfers in progress with a bar each. Returns the y below.
pub fn draw_transfers(ctx: &mut Ctx, area: Rect, state: &ShellState) -> f32 {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w, mut y) = (area.x, area.w, area.y);
    if l.transfers.is_empty() {
        return y;
    }
    ctx.heading(Rect::new(x, y, w, line), "TRANSFERS");
    y += line + 4.0;
    for tr in &l.transfers {
        if y + line * 1.6 > area.bottom() {
            break;
        }
        let arrow = if tr.incoming { "↓" } else { "↑" };
        // Finished transfers stay listed (newest first) with how they ended.
        let amount = if tr.state == "active" || tr.state.is_empty() {
            format!(
                "{} / {}",
                crate::filesystem::format_size(tr.done),
                crate::filesystem::format_size(tr.size)
            )
        } else {
            tr.state.clone()
        };
        let aw = ctx.text_w(&amount, ctx.small()) + 6.0;
        let name = ctx.fit_text(&format!("{arrow} {}", tr.name), w - aw, ctx.small());
        ctx.label_small(Rect::new(x, y, w - aw, line), &name, t.text_primary);
        ctx.scene.text_aligned(
            Rect::new(x + w - aw, y, aw, line),
            ctx.small(),
            t.text_dim,
            crate::scene::Align::Right,
            amount,
        );
        y += line;
        ctx.scene.bar(
            Rect::new(x, y, w, 4.0),
            tr.progress(),
            crate::geometry::with_alpha(t.accent, 0.18),
            t.accent,
        );
        y += 10.0;
    }
    y + 4.0
}

/// Notifications mirrored from the phone: app, title, text, actions and dismiss.
pub fn draw_notifications(ctx: &mut Ctx, area: Rect, state: &ShellState) {
    let t = ctx.theme;
    let l = &state.link;
    let line = ctx.line();
    let (x, w, mut y) = (area.x, area.w, area.y);
    if l.paired.is_none() || y + line > area.bottom() {
        return;
    }
    ctx.heading(Rect::new(x, y, w, line), "NOTIFICATIONS");
    y += line + 4.0;
    if l.notifs.is_empty() {
        ctx.label_small(
            Rect::new(x, y, w, line),
            "nothing from the phone",
            t.text_dim,
        );
        return;
    }
    let small = ctx.small();
    for (i, n) in l.notifs.iter().enumerate() {
        let body = wrap(ctx, &n.text, w - 12.0, small);
        let body: Vec<String> = body.into_iter().take(2).collect();
        let has_actions = !n.actions.is_empty();
        let h = line * 2.0
            + body.len() as f32 * line
            + if has_actions { line + 8.0 } else { 0.0 }
            + 8.0;
        if y + h > area.bottom() {
            let more = l.notifs.len() - i;
            ctx.label_small(
                Rect::new(x, y, w, line),
                &format!("+{more} more"),
                t.text_dim,
            );
            break;
        }
        let replying = l.notif_reply.as_deref() == Some(n.key.as_str());
        let card = Rect::new(x, y, w, h);
        ctx.scene.panel(
            card,
            ctx.tint(t.border, if replying { 0.14 } else { 0.06 }),
            crate::geometry::with_alpha(t.border, if replying { 0.8 } else { 0.3 }),
            1.0,
            0.0,
        );
        let app = ctx.fit_text(&n.app, w - 40.0, small);
        ctx.label_small(
            Rect::new(x + 6.0, y + 3.0, w - 40.0, line),
            &app,
            t.text_dim,
        );
        let close = Rect::new(x + w - 24.0, y + 2.0, 20.0, line);
        ctx.scene.text_aligned(
            close,
            ctx.metrics.ui_font,
            t.text_secondary,
            crate::scene::Align::Center,
            "×",
        );
        ctx.hits.push(close, target(LinkAction::NotifDismiss(i)));
        let mut ty = y + 3.0 + line;
        let title = ctx.fit_text(&n.title, w - 12.0, ctx.font());
        ctx.label(
            Rect::new(x + 6.0, ty, w - 12.0, line),
            &title,
            t.text_primary,
        );
        ty += line;
        for b in &body {
            ctx.label_small(Rect::new(x + 6.0, ty, w - 12.0, line), b, t.text_secondary);
            ty += line;
        }
        if has_actions {
            let mut bx = x + 6.0;
            for (j, a) in n.actions.iter().enumerate().take(3) {
                let label = a.title.to_uppercase();
                let bw = (ctx.text_w(&label, small) + 16.0).min(x + w - 6.0 - bx);
                if bw < 30.0 {
                    break;
                }
                ctx.chip_sized(
                    Rect::new(bx, ty + 3.0, bw, line + 2.0),
                    &label,
                    replying && a.input,
                    target(LinkAction::NotifAction(i, j)),
                    small,
                );
                bx += bw + 6.0;
            }
        }
        y += h + 6.0;
    }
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

/// Height of an inline image: fits `max_w` × `max_h` at the image's aspect.
fn image_size(img: Option<&crate::scene::ImageData>, max_w: f32, max_h: f32) -> (f32, f32) {
    match img {
        Some(i) if i.width() > 0 && i.height() > 0 => {
            let (iw, ih) = (i.width() as f32, i.height() as f32);
            let s = (max_w / iw).min(max_h / ih).min(1.0);
            ((iw * s).max(24.0), (ih * s).max(24.0))
        }
        _ => (max_w.min(180.0), (max_h * 0.6).min(120.0)),
    }
}

/// The reply box at the bottom of the thread (texts, or a notification reply).
fn draw_reply_box(ctx: &mut Ctx, area: Rect, state: &ShellState, editing: bool) {
    let l = &state.link;
    let line = ctx.line();
    let input_h = line + 10.0;
    let (x, w, bottom) = (area.x, area.w, area.bottom());
    let notif = l
        .notif_reply
        .as_ref()
        .and_then(|k| l.notifs.iter().find(|n| &n.key == k));
    let placeholder = match notif {
        Some(n) => format!("reply to {}: {}…", n.app, n.title),
        None => "reply…".into(),
    };
    let cancel_w = if notif.is_some() { 30.0 } else { 0.0 };
    ctx.text_input_at(
        Rect::new(x, bottom - input_h, w - 64.0 - cancel_w, input_h),
        &l.input,
        &placeholder,
        editing,
        false,
        l.caret,
        None,
        target(LinkAction::Input),
    );
    if notif.is_some() {
        ctx.button(
            Rect::new(
                x + w - 64.0 - cancel_w + 2.0,
                bottom - input_h,
                26.0,
                input_h,
            ),
            "×",
            target(LinkAction::CancelReply),
            false,
            true,
        );
    }
    let can_send = !l.input.trim().is_empty()
        && if notif.is_some() {
            l.link.is_some()
        } else {
            l.texts_connected
        };
    ctx.button(
        Rect::new(x + w - 58.0, bottom - input_h, 58.0, input_h),
        "SEND",
        target(LinkAction::Send),
        false,
        can_send,
    );
}

/// The open conversation: wrapped bubbles (with inline images and attachment chips) above a
/// reply box. `back` draws the ‹ BACK button (the panel; the app shows the list beside it).
/// The wheel over the messages scrolls back; at the top, older messages are asked for.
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
        if l.notif_reply.is_some() {
            draw_reply_box(ctx, area, state, editing);
        }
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
    let msgs_area = Rect::new(x, y, w, bottom - input_h - 6.0 - y);
    ctx.hits.push(msgs_area, target(LinkAction::Thread));
    let mut yy = msgs_area.bottom();
    let small = ctx.small();
    let max_w = (w * 0.85).min(560.0);
    let shown = l.messages.len().saturating_sub(l.scroll);
    let mut all_drawn = true;
    for (mi, m) in l.messages.iter().enumerate().take(shown).rev() {
        let lines = if m.text.is_empty() {
            Vec::new()
        } else {
            wrap(ctx, &m.text, max_w - 12.0, small)
        };
        let lh = line * 0.9;
        // Attachments: images inline, the rest as a name + OPEN chip.
        let atts: Vec<(
            usize,
            &crate::state::LinkAttachment,
            Option<&std::sync::Arc<crate::scene::ImageData>>,
        )> = m
            .attachments
            .iter()
            .enumerate()
            .map(|(ai, a)| (ai, a, a.image_key().and_then(|k| state.icons.get(&k))))
            .collect();
        let mut att_h = 0.0;
        let mut att_w: f32 = 0.0;
        for (_, a, img) in &atts {
            if a.is_image() && a.path.is_some() {
                let (iw, ih) = image_size(img.map(|i| i.as_ref()), max_w - 12.0, 240.0);
                att_h += ih + 4.0;
                att_w = att_w.max(iw);
            } else {
                att_h += line + 6.0;
                att_w = att_w.max((ctx.text_w(&a.name, small) + 80.0).min(max_w - 12.0));
            }
        }
        let text_h = lines.len() as f32 * lh;
        let h = text_h + att_h + 6.0;
        yy -= h + 3.0;
        if yy < msgs_area.y {
            all_drawn = false;
            break;
        }
        let tw = lines
            .iter()
            .map(|s| ctx.text_w(s, small))
            .fold(att_w, f32::max)
            .min(max_w - 12.0)
            + 12.0;
        let bx = if m.from_me { x + w - tw } else { x };
        let fill = if m.from_me {
            ctx.tint(t.border, 0.18)
        } else {
            ctx.tint(t.border, 0.07)
        };
        ctx.scene.fill_rounded(Rect::new(bx, yy, tw, h), fill, 4.0);
        let mut cy = yy + 3.0;
        for (_, a, img) in &atts {
            if a.is_image() && a.path.is_some() {
                let (iw, ih) = image_size(img.map(|i| i.as_ref()), max_w - 12.0, 240.0);
                let r = Rect::new(bx + 6.0, cy, iw, ih);
                match img {
                    Some(img) => {
                        ctx.scene
                            .image(r, img, crate::scene::ImageOptions::icon().radius(3.0))
                    }
                    None => {
                        ctx.scene.fill_rounded(r, ctx.tint(t.border, 0.12), 3.0);
                        ctx.label_small(
                            Rect::new(r.x + 6.0, r.y + (r.h - line) / 2.0, r.w - 12.0, line),
                            "loading image…",
                            t.text_dim,
                        );
                    }
                }
                cy += ih + 4.0;
            }
        }
        for (ai, a, _) in &atts {
            if a.is_image() && a.path.is_some() {
                continue;
            }
            let chip_w = 52.0;
            let label = if a.name.is_empty() {
                "attachment"
            } else {
                &a.name
            };
            let name = ctx.fit_text(&format!("📎 {label}"), tw - 18.0 - chip_w, small);
            ctx.label_small(
                Rect::new(bx + 6.0, cy + 2.0, tw - 18.0 - chip_w, line),
                &name,
                t.text_primary,
            );
            if a.path.is_some() {
                ctx.chip_sized(
                    Rect::new(bx + tw - 6.0 - chip_w, cy + 1.0, chip_w, line + 2.0),
                    "OPEN",
                    false,
                    target(LinkAction::OpenAttachment(mi, *ai)),
                    small,
                );
            } else {
                ctx.label_small(
                    Rect::new(bx + tw - 6.0 - chip_w, cy + 2.0, chip_w, line),
                    "…",
                    t.text_dim,
                );
            }
            cy += line + 6.0;
        }
        for (i, s) in lines.iter().enumerate() {
            ctx.label_small(
                Rect::new(bx + 6.0, cy + i as f32 * lh, tw - 12.0, lh),
                s,
                t.text_primary,
            );
        }
    }
    // At the top of what's loaded: older messages.
    if all_drawn && (l.more || l.loading_older) && yy - line - 6.0 >= msgs_area.y {
        let r = Rect::new(x + (w - 180.0) / 2.0, yy - line - 8.0, 180.0, line + 2.0);
        if l.loading_older {
            ctx.label_center(r, "loading older messages…", t.text_dim);
        } else {
            ctx.chip_sized(
                r,
                "↑ OLDER MESSAGES",
                false,
                target(LinkAction::Older),
                small,
            );
        }
    }
    if l.scroll > 0 {
        ctx.label_small(
            Rect::new(x + w - 140.0, msgs_area.bottom() - line, 140.0, line),
            &format!("↓ {} newer", l.scroll),
            t.text_dim,
        );
    }
    draw_reply_box(ctx, area, state, editing);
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

/// Show the Google pairing prompt instead of the texts: no texts at all, or pairing runs.
/// (`texts_paired` means "texts available"; they may come from the phone's SMS database.)
pub fn texts_prompt(l: &crate::state::LinkView) -> bool {
    !l.texts_paired || l.texts_pairing || l.texts_emoji.is_some()
}

/// Texts work (the phone's SMS database) but Google Messages isn't paired: a compact offer at
/// the bottom of `area`; returns the rest of the area.
pub fn draw_google_offer(ctx: &mut Ctx, area: Rect, state: &ShellState) -> Rect {
    let l = &state.link;
    if l.texts_google_paired || !l.daemon {
        return area;
    }
    let line = ctx.line();
    let h = line + 6.0;
    if area.h < h * 3.0 {
        return area;
    }
    ctx.button(
        Rect::new(area.x, area.bottom() - h, area.w, h),
        "PAIR GOOGLE MESSAGES",
        target(LinkAction::PairTexts),
        false,
        false,
    );
    Rect::new(area.x, area.y, area.w, area.h - h - 4.0)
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
    y = draw_transfers(ctx, Rect::new(area.x, y, area.w, area.bottom() - y), state);
    if texts_prompt(l) {
        draw_texts_unpaired(ctx, Rect::new(area.x, y, area.w, area.bottom() - y), state);
        return;
    }
    ctx.heading(Rect::new(area.x, y, area.w, line), "TEXTS");
    y += line + 4.0;
    let rest = Rect::new(area.x, y, area.w, area.bottom() - y);
    if l.selected.is_some() {
        draw_thread(ctx, rest, state, editing, true);
    } else {
        let rest = draw_google_offer(ctx, rest, state);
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
