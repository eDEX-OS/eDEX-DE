//! The Aetheris app: a full window inside eDEX with the threads on the left, the open
//! conversation in the middle and live activity on the right, in the spirit of the Aetheris
//! web app, drawn with the eDEX theme.

use crate::{
    geometry::{with_alpha, Rect},
    hit::{HitTarget, SidebarItem},
    scene::Align,
    state::{AeItem, ShellState},
    widgets::Ctx,
};

/// Room for the right-hand activity column (narrower windows leave it out).
const ACTIVITY_MIN_SCREEN_W: f32 = 1100.0;

pub fn draw(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    ctx.backdrop(screen);
    let w = (screen.w * 0.9).min(1680.0);
    let h = (screen.h * 0.88).min(screen.h - 24.0);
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

    let gap = 10.0;
    let left_w = (inner.w * 0.22).clamp(220.0, 320.0);
    let right_w = if screen.w >= ACTIVITY_MIN_SCREEN_W {
        (inner.w * 0.24).clamp(240.0, 380.0)
    } else {
        0.0
    };
    let left = Rect::new(inner.x, inner.y, left_w, inner.h);
    let right = Rect::new(inner.right() - right_w, inner.y, right_w, inner.h);
    let center_x = left.right() + gap;
    let center_r = if right_w > 0.0 {
        right.x - gap
    } else {
        inner.right()
    };
    let center = Rect::new(center_x, inner.y, center_r - center_x, inner.h);

    // Column separators: quiet lines, like the website's panes.
    ctx.scene.fill(
        Rect::new(left.right() + gap / 2.0, inner.y, 1.0, inner.h),
        with_alpha(t.border, 0.18),
    );
    if right_w > 0.0 {
        ctx.scene.fill(
            Rect::new(right.x - gap / 2.0, inner.y, 1.0, inner.h),
            with_alpha(t.border, 0.18),
        );
    }

    draw_threads(ctx, left, state);
    draw_center(ctx, center, state);
    if right_w > 0.0 {
        draw_activity(ctx, right, state);
    }
    let _ = small;
}

/// Brand row, the main conversation and the project threads.
fn draw_threads(ctx: &mut Ctx, area: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let ae = &state.ae;
    let mut y = area.y + 4.0;

    // Brand: "A" mark, name, usage pill and live dot.
    let mark = Rect::new(area.x, y, line * 1.3, line * 1.3);
    ctx.scene.fill_rounded(mark, ctx.tint(t.border, 0.18), 4.0);
    ctx.scene
        .text_bold(mark, ctx.font(), t.border, Align::Center, "A");
    ctx.scene.text_bold(
        Rect::new(mark.right() + 8.0, y + (mark.h - line) / 2.0, area.w, line),
        ctx.font(),
        t.text_primary,
        Align::Left,
        "Aetheris",
    );
    let live = if ae.connected {
        "● live"
    } else {
        "○ offline"
    };
    let live_c = if ae.connected { t.border } else { t.warning };
    let lw = ctx.text_w(live, small) + 4.0;
    ctx.scene.text_aligned(
        Rect::new(area.right() - lw, y + (mark.h - line) / 2.0, lw, line),
        small,
        live_c,
        Align::Right,
        live,
    );
    if let Some(u) = &ae.usage_line {
        let pill = ctx.fit_text(u, area.w * 0.4, small);
        let pw = ctx.text_w(&pill, small) + 12.0;
        let r = Rect::new(
            area.right() - lw - pw - 6.0,
            y + (mark.h - line) / 2.0,
            pw,
            line,
        );
        ctx.scene.fill_rounded(r, ctx.tint(t.accent, 0.12), 3.0);
        ctx.scene
            .text_aligned(r, small, t.accent, Align::Center, pill);
    }
    y += mark.h + 14.0;

    let row = |ctx: &mut Ctx, y: f32, i: usize, title: &str, sub: &str, state_s: &str, q: u32| {
        let h = line * 2.3;
        let r = Rect::new(area.x, y, area.w, h);
        let selected = ae.threads.get(i).is_some_and(|th| th.id == ae.thread);
        if selected {
            ctx.scene.fill_rounded(r, ctx.tint(t.border, 0.09), 4.0);
            ctx.scene
                .fill(Rect::new(r.x, r.y + 4.0, 2.0, r.h - 8.0), t.border);
        }
        ctx.hits
            .push(r, HitTarget::Sidebar(SidebarItem::AeThread(i)));
        let (chip, chip_c) = match state_s {
            "running" => ("RUNNING", t.border),
            "background" => ("BACKGROUND", t.border),
            "waiting" | "waiting_input" | "paused" => ("WAITING", t.warning),
            "suspended" => ("SUSPENDED", t.text_dim),
            "idle" => ("IDLE", t.text_dim),
            "" => ("", t.text_dim),
            other => (other, t.text_dim),
        };
        let chip_up = chip.to_ascii_uppercase();
        let cw = if chip.is_empty() {
            0.0
        } else {
            ctx.text_w(&chip_up, small) + 18.0
        };
        let title_txt = if q > 0 {
            format!("{title}  ?")
        } else {
            title.to_string()
        };
        let tt = ctx.fit_text(&title_txt, r.w - cw - 16.0, ctx.font());
        ctx.scene.text_bold(
            Rect::new(r.x + 10.0, r.y + 3.0, r.w - cw - 16.0, line),
            ctx.font(),
            if selected {
                t.text_primary
            } else {
                t.text_secondary
            },
            Align::Left,
            tt,
        );
        if !chip.is_empty() {
            let cr = Rect::new(r.right() - cw - 6.0, r.y + 5.0, cw, line - 4.0);
            ctx.scene
                .fill(Rect::new(cr.x, cr.y + (cr.h - 6.0) / 2.0, 6.0, 6.0), chip_c);
            ctx.scene.text_aligned(
                Rect::new(cr.x + 10.0, cr.y - 2.0, cr.w - 10.0, line),
                small,
                chip_c,
                Align::Left,
                chip_up,
            );
        }
        if !sub.is_empty() {
            let st = ctx.fit_text(sub, r.w - 20.0, small);
            ctx.label_small(
                Rect::new(r.x + 10.0, r.y + line + 2.0, r.w - 20.0, line),
                &st,
                t.text_dim,
            );
        }
        h + 4.0
    };

    // The main conversation first, then the projects.
    if let Some(i) = ae.threads.iter().position(|th| th.id == "main") {
        let th = &ae.threads[i];
        y += row(
            ctx,
            y,
            i,
            "Aetheris",
            "Your main conversation",
            &th.state,
            th.pending_questions,
        );
    }
    y += 8.0;
    ctx.scene.text_bold(
        Rect::new(area.x + 2.0, y, area.w, line),
        small,
        t.text_dim,
        Align::Left,
        "PROJECTS",
    );
    y += line + 4.0;
    for (i, th) in ae.threads.iter().enumerate() {
        if th.id == "main" {
            continue;
        }
        if y + line * 2.3 > area.bottom() {
            break;
        }
        let sub = if !th.activity.is_empty() {
            th.activity.as_str()
        } else {
            th.preview.as_str()
        };
        y += row(ctx, y, i, &th.title, sub, &th.state, th.pending_questions);
    }
    if ae.threads.len() <= 1 {
        ctx.label_small(
            Rect::new(area.x + 2.0, y, area.w, line),
            "no projects",
            t.text_dim,
        );
    }
}

/// The open thread: a header like the website's, then the conversation (timeline, composer).
fn draw_center(ctx: &mut Ctx, area: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let ae = &state.ae;
    let th = ae.threads.iter().find(|th| th.id == ae.thread);
    let (title, sub) = match th {
        Some(th) if th.id == "main" => {
            ("Aetheris".to_string(), "Your main conversation".to_string())
        }
        Some(th) => {
            let st = match (th.state.as_str(), th.activity.as_str()) {
                ("", _) => "project".to_string(),
                (s, "") => s.to_string(),
                (s, a) => format!("{s} · {a}"),
            };
            (th.title.clone(), st)
        }
        None => ("Aetheris".to_string(), String::new()),
    };
    ctx.scene.text_bold(
        Rect::new(area.x + 2.0, area.y + 2.0, area.w, line * 1.2),
        (ctx.font() * 1.15).round(),
        t.text_primary,
        Align::Left,
        title,
    );
    let status = if ae.connected {
        ae.status_line.clone()
    } else {
        "offline: reconnecting…".to_string()
    };
    let sub_line = if sub.is_empty() {
        status
    } else {
        format!("{sub}   ·   {status}")
    };
    let sub_fit = ctx.fit_text(&sub_line, area.w - 4.0, small);
    ctx.label_small(
        Rect::new(area.x + 2.0, area.y + line * 1.25, area.w, line),
        &sub_fit,
        t.text_dim,
    );
    let top = area.y + line * 2.5;
    ctx.scene
        .hline(area.x, top - 4.0, area.w, with_alpha(t.border, 0.18));
    let body = Rect::new(area.x, top, area.w, area.bottom() - top);
    if ae.items.is_empty() && !ae.turn_open {
        ctx.scene.text_aligned(
            Rect::new(body.x, body.y + body.h * 0.35, body.w, line),
            small,
            t.text_dim,
            Align::Center,
            "No messages loaded in this thread yet. Write below to start.",
        );
    }
    super::aetheris::draw_conversation(ctx, body, state, ae.editing);
}

/// Live activity of the open turn, the last finished turn's details and the busy workers.
fn draw_activity(ctx: &mut Ctx, area: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let ae = &state.ae;
    let lh = (small * 1.4).round();
    let mut y = area.y + 4.0;
    let section = |ctx: &mut Ctx, y: &mut f32, title: &str| {
        ctx.scene.text_bold(
            Rect::new(area.x, *y, area.w, line),
            small,
            t.text_dim,
            Align::Left,
            title,
        );
        *y += line + 2.0;
    };
    let text_row = |ctx: &mut Ctx, y: &mut f32, s: &str, c| {
        if *y + lh > area.bottom() {
            return;
        }
        let f = ctx.fit_text(s, area.w - 6.0, small);
        ctx.label_small(Rect::new(area.x + 4.0, *y, area.w - 6.0, lh), &f, c);
        *y += lh;
    };

    section(ctx, &mut y, "LIVE ACTIVITY");
    if ae.turn_open {
        let spin = ["◐", "◓", "◑", "◒"][((ctx.pulse * 8.0) as usize) % 4];
        text_row(ctx, &mut y, &format!("{spin} working…"), t.border);
        let room = ((area.h * 0.45) / lh) as usize;
        let n = ae.stream_steps.len();
        for s in &ae.stream_steps[n.saturating_sub(room.max(4))..] {
            text_row(ctx, &mut y, s, t.text_secondary);
        }
        if ae.show_thinking && !ae.stream_thinking.is_empty() {
            y += 4.0;
            let last: String = ae
                .stream_thinking
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .unwrap_or_default()
                .to_string();
            text_row(ctx, &mut y, &format!("thinking: {last}"), t.text_dim);
        }
    } else {
        text_row(
            ctx,
            &mut y,
            "idle: nothing running in this thread",
            t.text_dim,
        );
    }
    y += 10.0;

    // The newest finished turn: its summary and every step (tool calls, bash, thinking).
    section(ctx, &mut y, "LAST TURN");
    match ae.items.iter().rev().find_map(|it| match it {
        AeItem::Turn {
            summary, details, ..
        } => Some((summary, details)),
        _ => None,
    }) {
        Some((summary, details)) => {
            text_row(ctx, &mut y, summary, t.text_secondary);
            let room = (((area.bottom() - y) * 0.6) / lh) as usize;
            for d in details.iter().take(room.max(3)) {
                text_row(ctx, &mut y, &format!("  {d}"), t.text_dim);
            }
            if details.len() > room.max(3) {
                text_row(
                    ctx,
                    &mut y,
                    &format!(
                        "  … {} more (click the turn in the chat)",
                        details.len() - room.max(3)
                    ),
                    t.text_dim,
                );
            }
        }
        None => text_row(ctx, &mut y, "no finished turn loaded yet", t.text_dim),
    }
    y += 10.0;

    section(ctx, &mut y, "WORKERS");
    let busy: Vec<_> = ae
        .threads
        .iter()
        .filter(|th| th.state == "running" || th.state == "background")
        .collect();
    if busy.is_empty() {
        text_row(ctx, &mut y, "none working", t.text_dim);
    }
    for th in busy {
        let s = if th.activity.is_empty() {
            format!("● {}", th.title)
        } else {
            format!("● {}: {}", th.title, th.activity)
        };
        text_row(ctx, &mut y, &s, t.text_secondary);
    }
}
