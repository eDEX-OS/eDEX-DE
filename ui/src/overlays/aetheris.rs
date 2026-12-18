//! The Aetheris chat (left sidebar tab) and the approval card for desktop actions.

use crate::{
    geometry::{with_alpha, Rect},
    hit::{HitTarget, PanelItem, SidebarItem},
    panels::bar::glyph,
    scene::Align,
    state::{AeItem, AetherisStatus, ShellState},
    widgets::Ctx,
};

/// Labels of the context-sharing buttons, in `AeShare(i)` order.
pub const SHARE: [&str; 4] = ["SCREEN", "REGION", "WINDOW", "CLIPBOARD"];
const SHARE_SHORT: [&str; 4] = ["SCRN", "AREA", "WIN", "CLIP"];

/// Rough wrapped line count for `text` in `width` (mono-width estimate).
fn wrapped_lines(text: &str, width: f32, cell: f32) -> usize {
    let cols = (width / cell).floor().max(8.0) as usize;
    text.lines()
        .map(|l| {
            unicode_width::UnicodeWidthStr::width(l)
                .div_ceil(cols)
                .max(1)
        })
        .sum::<usize>()
        .max(1)
}

pub fn draw_chat(ctx: &mut Ctx, body: Rect, state: &ShellState) {
    draw_chat_focused(ctx, body, state, state.ae.editing);
}

/// "Not paired" notice; true when it was drawn.
fn unpaired(ctx: &mut Ctx, body: Rect, state: &ShellState) -> bool {
    if state.ae.paired {
        return false;
    }
    let t = ctx.theme;
    let line = ctx.line();
    ctx.scene.text_bold(
        Rect::new(body.x, body.y, body.w, line * 1.4),
        (ctx.font() * 1.2).round(),
        t.border,
        Align::Left,
        format!("{} AETHERIS", glyph::AETHERIS),
    );
    ctx.scene.paragraph(
        Rect::new(body.x, body.y + line * 2.0, body.w, line * 4.2),
        ctx.small(),
        t.text_secondary,
        "Not paired. Enter your instance URL and the 8-character code from the web app's Settings → Devices (choose Desktop).",
    );
    let bw = (ctx.char_w() * 20.0).min(body.w);
    ctx.button(
        Rect::new(body.x, body.y + line * 6.5, bw, line * 1.5),
        "PAIR THIS DESKTOP",
        HitTarget::Bar(crate::hit::BarItem::Aetheris),
        false,
        true,
    );
    true
}

/// Row height of the agents list.
pub fn agent_row_h(line: f32) -> f32 {
    (line * 2.3).round()
}

/// The Aetheris threads and workers: title, state (a dot while running) and waiting
/// questions; the open thread is highlighted. Rows are `Panel(Agent(i))` hits.
pub fn draw_agents(ctx: &mut Ctx, body: Rect, state: &ShellState) {
    if unpaired(ctx, body, state) {
        return;
    }
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let ae = &state.ae;
    let running = ae.threads.iter().filter(|th| th.state == "running").count();
    let waiting: u32 = ae.threads.iter().map(|th| th.pending_questions).sum();
    let mut summary = format!("{} THREADS  ·  {running} RUNNING", ae.threads.len());
    if waiting > 0 {
        summary.push_str(&format!("  ·  {waiting} WAITING"));
    }
    ctx.scene.text_bold(
        Rect::new(body.x, body.y, body.w, line),
        small,
        t.border,
        Align::Left,
        summary,
    );
    ctx.scene.hline(
        body.x,
        body.y + line + 1.0,
        body.w,
        with_alpha(t.border, 0.35),
    );
    let list = Rect::new(body.x, body.y + line + 6.0, body.w, body.h - line - 6.0);
    if ae.threads.is_empty() {
        ctx.label_small(
            Rect::new(list.x + 6.0, list.y, list.w, line),
            if ae.connected {
                "no threads yet"
            } else {
                "offline: reconnecting…"
            },
            t.text_dim,
        );
        return;
    }
    let row_h = agent_row_h(line);
    let visible = (list.h / row_h).floor().max(1.0) as usize;
    let skip = state
        .agents_scroll
        .min(ae.threads.len().saturating_sub(visible));
    for (vi, (i, th)) in ae
        .threads
        .iter()
        .enumerate()
        .skip(skip)
        .take(visible)
        .enumerate()
    {
        let r = Rect::new(list.x, list.y + vi as f32 * row_h, list.w, row_h - 4.0);
        let open = th.id == ae.thread;
        ctx.scene
            .fill(r, with_alpha(t.border, if open { 0.16 } else { 0.05 }));
        if open {
            ctx.scene.fill(Rect::new(r.x, r.y, 2.0, r.h), t.border);
        }
        ctx.hits.push(r, HitTarget::Panel(PanelItem::Agent(i)));
        let (dot, dot_color) = match th.state.as_str() {
            "running" => ("●", with_alpha(t.border, 0.55 + 0.45 * ctx.pulse)),
            "background" => ("◌", t.border),
            "" => ("○", t.text_dim),
            _ => ("○", t.text_secondary),
        };
        let top = r.y + 3.0;
        ctx.scene.text_aligned(
            Rect::new(r.x + 8.0, top, 16.0, line),
            small,
            dot_color,
            Align::Left,
            dot,
        );
        let state_label = if th.state.is_empty() {
            "idle".to_string()
        } else {
            th.state.clone()
        };
        let state_w = (state_label.chars().count() as f32 + 1.0) * ctx.metrics.cell_w;
        ctx.scene.text_bold(
            Rect::new(r.x + 26.0, top, r.w - 34.0 - state_w, line),
            small,
            if open {
                t.text_primary
            } else {
                t.text_secondary
            },
            Align::Left,
            th.title.clone(),
        );
        ctx.scene.text_aligned(
            Rect::new(r.right() - state_w - 8.0, top, state_w, line),
            small,
            if th.state == "running" {
                t.border
            } else {
                t.text_dim
            },
            Align::Right,
            state_label.to_ascii_uppercase(),
        );
        let detail = if th.pending_questions > 0 {
            format!(
                "? {} question{} waiting",
                th.pending_questions,
                if th.pending_questions == 1 { "" } else { "s" }
            )
        } else {
            th.id.clone()
        };
        ctx.label_small(
            Rect::new(r.x + 26.0, top + line * 0.95, r.w - 34.0, line),
            &detail,
            if th.pending_questions > 0 {
                t.warning
            } else {
                t.text_dim
            },
        );
    }
    if ae.threads.len() > visible {
        let track = Rect::new(list.right() - 3.0, list.y, 3.0, visible as f32 * row_h);
        ctx.scene.fill(track, with_alpha(t.border, 0.15));
        let n = ae.threads.len() as f32;
        ctx.scene.fill(
            Rect::new(
                track.x,
                track.y + track.h * skip as f32 / n,
                3.0,
                track.h * visible as f32 / n,
            ),
            with_alpha(t.border, 0.7),
        );
    }
}

/// The chat with the composer drawn focused when `editing`.
pub fn draw_chat_focused(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool) {
    let t = ctx.theme;
    let line = ctx.line();
    let ae = &state.ae;
    let small = ctx.small();
    if unpaired(ctx, body, state) {
        return;
    }
    // Thread chips: measured, wrapped onto at most three rows, never wider than the panel.
    // The open thread is always shown; threads that don't fit collapse into a "+N" chip that
    // opens the next hidden one.
    let chip_h = (line * 1.15).round();
    let chip_font = small;
    let gap = 4.0;
    let pad = ctx.text_w("  ", chip_font) + 8.0;
    let labels: Vec<String> = ae
        .threads
        .iter()
        .map(|th| {
            let dot = match th.state.as_str() {
                "running" => "● ",
                "background" => "◌ ",
                _ => "",
            };
            let q = if th.pending_questions > 0 { " ?" } else { "" };
            format!("{dot}{}{q}", th.title)
        })
        .collect();
    let chip_w = |ctx: &Ctx, l: &str| (ctx.text_w(l, chip_font) + pad).min(body.w).round();
    let layout = |order: &[usize], ctx: &Ctx| -> (Vec<Vec<(usize, f32)>>, usize) {
        let mut rows: Vec<Vec<(usize, f32)>> = vec![Vec::new()];
        let mut x = 0.0;
        for (n, &i) in order.iter().enumerate() {
            let w = chip_w(ctx, &labels[i]);
            if x > 0.0 && x + w > body.w {
                if rows.len() == 3 {
                    return (rows, n);
                }
                rows.push(Vec::new());
                x = 0.0;
            }
            rows.last_mut().unwrap().push((i, w));
            x += w + gap;
        }
        (rows, order.len())
    };
    let active_idx = ae.threads.iter().position(|th| th.id == ae.thread);
    let mut order: Vec<usize> = (0..labels.len()).collect();
    let (mut rows, mut shown) = layout(&order, ctx);
    let mut more: Option<(usize, f32)> = None;
    if shown < order.len() {
        // Reserve room for "+N" at the end of the last row and keep the open thread visible.
        loop {
            if let Some(a) = active_idx {
                if !order[..shown].contains(&a) && shown > 0 {
                    order.retain(|&i| i != a);
                    order.insert(shown - 1, a);
                }
            }
            let hidden = order.len() - shown;
            let mw = chip_w(ctx, &format!("+{hidden}"));
            let last_x: f32 = rows
                .last()
                .map(|r| r.iter().map(|(_, w)| w + gap).sum())
                .unwrap_or(0.0);
            if last_x + mw <= body.w || shown <= 1 {
                more = Some((order[shown.min(order.len() - 1)], mw));
                break;
            }
            shown -= 1;
            (rows, _) = layout(&order[..shown], ctx);
        }
        (rows, _) = layout(&order[..shown], ctx);
    }
    let mut y = body.y;
    let n_rows = rows.len();
    for (r, row) in rows.iter().enumerate() {
        let mut x = body.x;
        for (i, w) in row {
            ctx.chip_sized(
                Rect::new(x, y, *w, chip_h),
                &labels[*i],
                ae.threads[*i].id == ae.thread,
                HitTarget::Sidebar(SidebarItem::AeThread(*i)),
                chip_font,
            );
            x += w + gap;
        }
        if r + 1 == n_rows {
            if let Some((next, mw)) = more {
                let hidden = order.len() - shown;
                ctx.chip_sized(
                    Rect::new(x, y, mw, chip_h),
                    &format!("+{hidden}"),
                    false,
                    HitTarget::Sidebar(SidebarItem::AeThread(next)),
                    chip_font,
                );
            }
        }
        y += chip_h + gap;
    }
    // Status line(s): fitted inside the panel; usage moves to its own line when both don't fit.
    let status = if ae.connected {
        ae.status_line.clone()
    } else {
        "offline: reconnecting…".to_string()
    };
    let status_color = if ae.connected { t.text_dim } else { t.warning };
    let mut status_lines = vec![status.clone()];
    if let Some(u) = &ae.usage_line {
        let joined = format!("{status}  ·  {u}");
        if ctx.text_w(&joined, small) <= body.w {
            status_lines[0] = joined;
        } else {
            status_lines.push(u.clone());
        }
    }
    for l in &status_lines {
        let fitted = ctx.fit_text(l, body.w, small);
        ctx.label_small(Rect::new(body.x, y, body.w, line), &fitted, status_color);
        y += line;
    }
    let header_bottom = y;
    // Composer at the bottom: pending attachments, input, buttons. The six buttons take one
    // row with full labels when they fit, then short labels, then two rows of three.
    let btn_h = (line * 1.2).round();
    let input_h = (line * 1.6).round();
    let bottom = body.bottom();
    let font = ctx.font();
    let fits = |labels: &[&str], cols: usize, ctx: &Ctx| {
        let bw = (body.w - gap * (cols as f32 - 1.0)) / cols as f32;
        labels.iter().all(|l| ctx.text_w(l, font) + 8.0 <= bw)
    };
    let mic = if ae.recording { "● REC" } else { "MIC" };
    let send = if ae.turn_open { "STOP" } else { "SEND" };
    let long: Vec<&str> = SHARE.iter().copied().chain([mic, send]).collect();
    let short: Vec<&str> = SHARE_SHORT.iter().copied().chain([mic, send]).collect();
    let (labels, cols) = if fits(&long, 6, ctx) {
        (long, 6)
    } else if fits(&short, 6, ctx) {
        (short, 6)
    } else if fits(&long, 3, ctx) {
        (long, 3)
    } else {
        (short, 3)
    };
    let btn_rows = 6 / cols;
    let btn_y = bottom - btn_rows as f32 * (btn_h + gap) + gap;
    let input_y = btn_y - 4.0 - input_h;
    let pend_y = input_y
        - if ae.pending.is_empty() {
            0.0
        } else {
            line + 2.0
        };
    let bw = (body.w - gap * (cols as f32 - 1.0)) / cols as f32;
    for (i, label) in labels.iter().enumerate() {
        let (active, target) = match i {
            0..=3 => (false, HitTarget::Sidebar(SidebarItem::AeShare(i as u8))),
            4 => (ae.recording, HitTarget::Sidebar(SidebarItem::AeMic)),
            _ => (
                ae.turn_open,
                HitTarget::Sidebar(if ae.turn_open {
                    SidebarItem::AeStop
                } else {
                    SidebarItem::AeSend
                }),
            ),
        };
        let (row, col) = (i / cols, i % cols);
        ctx.chip(
            Rect::new(
                body.x + col as f32 * (bw + gap),
                btn_y + row as f32 * (btn_h + gap),
                bw,
                btn_h,
            ),
            label,
            active,
            target,
        );
    }
    let sel = ae
        .anchor
        .filter(|a| *a != ae.caret)
        .map(|a| (a.min(ae.caret), a.max(ae.caret)));
    ctx.text_input_at(
        Rect::new(body.x, input_y, body.w, input_h),
        &ae.input,
        "message Aetheris…  (Enter sends)",
        editing,
        false,
        ae.caret.min(ae.input.chars().count()),
        sel,
        HitTarget::Sidebar(SidebarItem::AeInput),
    );
    if !ae.pending.is_empty() {
        ctx.label_small(
            Rect::new(body.x, pend_y, body.w, line),
            &format!("attached: {}", ae.pending.join(", ")),
            t.accent,
        );
    }
    // Timeline, bottom-aligned, newest last.
    let top = header_bottom + 6.0;
    let area = Rect::new(body.x, top, body.w, (pend_y - 6.0 - top).max(0.0));
    let cell = ctx.metrics.cell_w * 0.9;
    let lh = (small * 1.4).round();
    let mut blocks: Vec<(f32, usize)> = Vec::new(); // (height, item index or usize::MAX for stream)
    for (i, it) in ae.items.iter().enumerate() {
        let h = match it {
            AeItem::Message {
                text, attachments, ..
            } => {
                (wrapped_lines(text, area.w - 16.0, cell) as f32 + 1.0) * lh
                    + if attachments.is_empty() { 0.0 } else { lh }
                    + 8.0
            }
            AeItem::Turn {
                details, expanded, ..
            } => {
                lh * (1.0
                    + if *expanded {
                        details.len().min(20) as f32
                    } else {
                        0.0
                    })
                    + 6.0
            }
            AeItem::Question {
                text,
                options,
                answered,
                ..
            } => {
                (wrapped_lines(text, area.w - 16.0, cell) as f32 + 1.0) * lh
                    + if answered.is_some() {
                        lh
                    } else {
                        (lh * 1.3) * options.len().max(1) as f32
                    }
                    + 10.0
            }
            AeItem::Notice { text, .. } => {
                wrapped_lines(text, area.w - 16.0, cell) as f32 * lh + 6.0
            }
        };
        blocks.push((h, i));
    }
    if ae.turn_open {
        let mut text = ae.stream_text.clone();
        if ae.show_thinking && !ae.stream_thinking.is_empty() {
            text = format!("{}\n{}", ae.stream_thinking, text);
        }
        let h = (wrapped_lines(&text, area.w - 16.0, cell) as f32 + 1.0) * lh + 8.0;
        blocks.push((h, usize::MAX));
    }
    // Skip `scroll` blocks from the bottom, then fill upwards.
    let skip = ae.scroll.min(blocks.len().saturating_sub(1));
    let mut y = area.bottom();
    for (h, idx) in blocks.iter().rev().skip(skip) {
        if y - h < area.y {
            break;
        }
        y -= h;
        let r = Rect::new(area.x, y, area.w, *h - 4.0);
        if *idx == usize::MAX {
            ctx.scene.fill_rounded(r, with_alpha(t.border, 0.06), 4.0);
            let spin = ["◐", "◓", "◑", "◒"][((ctx.pulse * 8.0) as usize) % 4];
            ctx.label_small(
                Rect::new(r.x + 8.0, r.y + 2.0, r.w - 16.0, lh),
                &format!("{spin} working…"),
                t.border,
            );
            let mut text = ae.stream_text.clone();
            if ae.show_thinking && !ae.stream_thinking.is_empty() {
                text = format!("{}\n{}", ae.stream_thinking, text);
            }
            ctx.scene.paragraph(
                Rect::new(r.x + 8.0, r.y + 2.0 + lh, r.w - 16.0, r.h - lh),
                small,
                t.text_secondary,
                text,
            );
            continue;
        }
        match &ae.items[*idx] {
            AeItem::Message {
                role,
                source,
                text,
                attachments,
            } => {
                let mine = role == "user" && source != "aetheris";
                let (bg, who, c) = if mine {
                    (with_alpha(t.accent, 0.08), "YOU", t.accent)
                } else if role == "system" {
                    (with_alpha(t.text_dim, 0.06), "SYSTEM", t.text_dim)
                } else if source == "worker" {
                    (with_alpha(t.border, 0.06), "WORKER", t.border)
                } else {
                    (with_alpha(t.border, 0.1), "AETHERIS", t.border)
                };
                ctx.scene.fill_rounded(r, bg, 4.0);
                ctx.scene.text_bold(
                    Rect::new(r.x + 8.0, r.y + 2.0, r.w - 16.0, lh),
                    (small * 0.85).round(),
                    c,
                    Align::Left,
                    who,
                );
                ctx.scene.paragraph(
                    Rect::new(r.x + 8.0, r.y + 2.0 + lh, r.w - 16.0, r.h - lh),
                    small,
                    t.text_primary,
                    text.clone(),
                );
                if !attachments.is_empty() {
                    ctx.label_small(
                        Rect::new(r.x + 8.0, r.bottom() - lh, r.w - 16.0, lh),
                        &format!("📎 {}", attachments.join(", ")),
                        t.text_secondary,
                    );
                }
            }
            AeItem::Turn {
                summary,
                details,
                expanded,
            } => {
                ctx.hits
                    .push(r, HitTarget::Sidebar(SidebarItem::AeItem(*idx)));
                ctx.label_small(
                    Rect::new(r.x + 8.0, r.y + 2.0, r.w - 16.0, lh),
                    &format!("{} {summary}", if *expanded { "▾" } else { "▸" }),
                    t.text_dim,
                );
                if *expanded {
                    for (j, d) in details.iter().take(20).enumerate() {
                        ctx.label_small(
                            Rect::new(r.x + 20.0, r.y + 2.0 + lh * (j + 1) as f32, r.w - 28.0, lh),
                            d,
                            t.text_secondary,
                        );
                    }
                }
            }
            AeItem::Question {
                text,
                options,
                answered,
                ..
            } => {
                ctx.scene.fill_rounded(r, with_alpha(t.warning, 0.1), 4.0);
                ctx.scene.stroke(r, with_alpha(t.warning, 0.6), 1.0);
                ctx.scene.text_bold(
                    Rect::new(r.x + 8.0, r.y + 2.0, r.w - 16.0, lh),
                    (small * 0.85).round(),
                    t.warning,
                    Align::Left,
                    "QUESTION",
                );
                let qh = wrapped_lines(text, r.w - 16.0, cell) as f32 * lh;
                ctx.scene.paragraph(
                    Rect::new(r.x + 8.0, r.y + 2.0 + lh, r.w - 16.0, qh),
                    small,
                    t.text_primary,
                    text.clone(),
                );
                let mut oy = r.y + 2.0 + lh + qh + 2.0;
                if let Some(a) = answered {
                    ctx.label_small(
                        Rect::new(r.x + 8.0, oy, r.w - 16.0, lh),
                        &format!("answered: {a}"),
                        t.text_dim,
                    );
                } else {
                    for (j, o) in options.iter().enumerate() {
                        let b = Rect::new(r.x + 8.0, oy, r.w - 16.0, lh * 1.2);
                        ctx.chip(
                            b,
                            &format!("{}. {o}", j + 1),
                            false,
                            HitTarget::Sidebar(SidebarItem::AeOption(*idx, j)),
                        );
                        oy += lh * 1.3;
                    }
                    if options.is_empty() {
                        ctx.label_small(
                            Rect::new(r.x + 8.0, oy, r.w - 16.0, lh),
                            "type your answer below and press Enter",
                            t.text_dim,
                        );
                    }
                }
            }
            AeItem::Notice { text, level } => {
                let c = match level.as_str() {
                    "error" => t.error,
                    "warn" => t.warning,
                    _ => t.text_dim,
                };
                ctx.scene.paragraph(
                    Rect::new(r.x + 8.0, r.y + 2.0, r.w - 16.0, r.h),
                    small,
                    c,
                    format!("· {text}"),
                );
            }
        }
    }
    if skip > 0 {
        ctx.label_small(
            Rect::new(area.x, area.bottom() - lh, area.w, lh),
            "▼ newer below (scroll)",
            t.text_dim,
        );
    }
    let _ = AetherisStatus::Idle;
}

/// The approval card for the first pending desktop action.
pub fn draw_approval(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.backdrop(screen);
    let Some(a) = state.approvals.first() else {
        return;
    };
    let cell = ctx.metrics.cell_w * 0.9;
    let w = (screen.w * 0.5).clamp(480.0, 860.0);
    let detail_lines = wrapped_lines(&a.detail, w - 40.0, cell).min(16);
    let h = line * (8.0 + detail_lines as f32) + 20.0;
    let panel = screen.centered(w, h).round();
    let title = match a.action.as_str() {
        "exec" => "AETHERIS WANTS TO RUN A COMMAND",
        "open_url" => "AETHERIS WANTS TO OPEN SOMETHING",
        "screenshot" => "AETHERIS WANTS A SCREENSHOT",
        "clipboard" => "AETHERIS WANTS YOUR CLIPBOARD",
        _ => "AETHERIS REQUEST",
    };
    let inner = ctx.frame(panel, Some(title));
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    let mut y = inner.y;
    ctx.scene.paragraph(
        Rect::new(inner.x, y, inner.w, line * 2.0),
        ctx.small(),
        t.text_secondary,
        format!("Why: {}", a.reason),
    );
    y += line * 2.0;
    if !a.cwd.is_empty() {
        ctx.label_small(
            Rect::new(inner.x, y, inner.w, line),
            &format!("in {}", a.cwd),
            t.text_dim,
        );
        y += line;
    }
    let box_h = detail_lines as f32 * (ctx.small() * 1.4).round() + 12.0;
    let dr = Rect::new(inner.x, y, inner.w, box_h);
    ctx.scene.fill(dr, with_alpha(t.background, 0.9));
    ctx.scene.stroke(dr, with_alpha(t.warning, 0.7), 1.0);
    ctx.scene
        .paragraph(dr.inset(6.0), ctx.small(), t.text_primary, a.detail.clone());
    y += box_h + 10.0;
    let bw = (inner.w - 16.0) / 3.0;
    let bh = line * 1.5;
    ctx.button(
        Rect::new(inner.x, y, bw, bh),
        "APPROVE ONCE",
        HitTarget::Approve(0),
        false,
        true,
    );
    ctx.button(
        Rect::new(inner.x + bw + 8.0, y, bw, bh),
        "DENY",
        HitTarget::Approve(1),
        false,
        true,
    );
    ctx.button(
        Rect::new(inner.x + 2.0 * (bw + 8.0), y, bw, bh),
        if a.action == "exec" {
            "ALWAYS ALLOW THIS"
        } else {
            "ALWAYS ALLOW"
        },
        HitTarget::Approve(2),
        false,
        true,
    );
    let more = state.approvals.len().saturating_sub(1);
    ctx.label_small(
        Rect::new(inner.x, y + bh + 6.0, inner.w, line),
        &if more > 0 {
            format!("{more} more waiting  ·  Enter approves once, Escape denies")
        } else {
            "Enter approves once, Escape denies. Nothing runs without your click.".to_string()
        },
        t.text_dim,
    );
}
