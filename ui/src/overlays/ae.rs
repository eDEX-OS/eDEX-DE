//! The Aetheris app, laid out like the Aetheris web app and drawn with the eDEX theme.
//!
//! - Narrow (the left sidebar, a classic panel tab, a narrow window): the web's phone layout — the
//!   thread list (projects, groups as a tree with their agents nested, archived folded away), one
//!   conversation with a back button, and Settings.
//! - Wide (the full window): the web's desktop workspace — the rail on the left, the transcript in
//!   the middle, the inspector on the right and a status bar.
//!
//! Everything shown is prepared by the app (`AetherisView`); this module only lays it out.

use crate::{
    geometry::{mix, with_alpha, Color, Rect},
    hit::{AeHit, HitTarget, SidebarItem, AE_CONTROLS},
    rich,
    scene::{Align, TextSpan},
    state::{AeBlock, AeControl, AeRow, AeScreen, AeThreadView, AetherisView, ShellState},
    widgets::Ctx,
};

/// Inner width from which the full window shows the three-pane workspace.
pub const WIDE_MIN: f32 = 980.0;

/// Claude Code's spinner glyphs (as the website).
const FRAMES: [&str; 10] = ["·", "✢", "✳", "✶", "✻", "✽", "✻", "✶", "✳", "✢"];
const GERUNDS: [&str; 12] = [
    "Combobulating",
    "Pondering",
    "Noodling",
    "Percolating",
    "Ruminating",
    "Cogitating",
    "Mulling",
    "Tinkering",
    "Synthesizing",
    "Marinating",
    "Brewing",
    "Untangling",
];

fn unix_now() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn fmt_seconds(sec: f64) -> String {
    let s = sec.round().max(1.0) as u64;
    if s < 60 {
        format!("{s} s")
    } else if s.is_multiple_of(60) {
        format!("{} min", s / 60)
    } else {
        format!("{} min {} s", s / 60, s % 60)
    }
}

fn hit(h: AeHit) -> HitTarget {
    HitTarget::Sidebar(SidebarItem::Ae(h))
}

/// The colour of a state dot (single-accent eDEX style: brightness tells the state).
fn state_color(ctx: &Ctx, st: &str) -> Color {
    let t = ctx.theme;
    match st {
        "running" => with_alpha(t.border, 0.55 + 0.45 * ctx.pulse),
        "background" => t.accent,
        "idle" | "new" => mix(t.text_secondary, t.border, 0.35),
        "paused" => t.warning,
        "main" => t.border,
        _ => t.text_dim,
    }
}

const fn hex(v: u32) -> Color {
    [
        ((v >> 16) & 0xff) as f32 / 255.0,
        ((v >> 8) & 0xff) as f32 / 255.0,
        (v & 0xff) as f32 / 255.0,
        1.0,
    ]
}

/// The status tag colours (text, border) of a server `tone`: the web app's fixed brand tokens.
/// Never themed: green, blue, yellow and red mean the same in every look; only the background
/// and the accent follow the theme.
pub fn tone_colors(tone: &str) -> (Color, Color) {
    match tone {
        "ok" => (hex(0x6fbf73), hex(0x6fbf73)),
        "info" => (hex(0x8dcbfa), hex(0x4aa8f5)),
        "warn" => (hex(0xf2c94c), hex(0xf2c94c)),
        "danger" => (hex(0xe5705c), hex(0xe5705c)),
        _ => (hex(0x7a7864), hex(0x262a22)),
    }
}

/// The dot colour of a status tag (a working one blinks).
fn tag_dot(ctx: &Ctx, tone: &str, kind: &str) -> Color {
    let (c, _) = tone_colors(tone);
    if kind == "working" {
        with_alpha(c, 0.35 + 0.65 * ctx.pulse)
    } else {
        c
    }
}

/// A status kind's place in the website's order (working first, unknown kinds last).
fn tag_rank(kind: &str) -> usize {
    const ORDER: [&str; 10] = [
        "working",
        "reviewing",
        "between",
        "restarting",
        "awaiting",
        "scheduled",
        "watching",
        "blocked",
        "alert",
        "archived",
    ];
    ORDER.iter().position(|k| *k == kind).unwrap_or(ORDER.len())
}

/// The web app's status tag: a 1 px border in the tone colour, a 6 px square dot, the label in
/// uppercase. Returns its width.
fn status_tag(ctx: &mut Ctx, x: f32, y: f32, line: f32, th: &AeThreadView, max_w: f32) -> f32 {
    let (fg, border) = tone_colors(&th.tag_tone);
    let size = (ctx.small() * 0.9).round();
    let label = ctx.fit_text(&th.tag.to_uppercase(), (max_w - 24.0).max(0.0), size);
    let w = (ctx.text_w(&label, size) + 24.0).min(max_w);
    let h = (line - 2.0).max(10.0);
    let r = Rect::new(x, y + (line - h) / 2.0, w, h);
    ctx.scene.stroke(r, border, 1.0);
    let d = 6.0;
    ctx.scene.fill(
        Rect::new(r.x + 6.0, r.y + (h - d) / 2.0, d, d),
        tag_dot(ctx, &th.tag_tone, &th.tag_kind),
    );
    ctx.scene.text_bold(
        Rect::new(r.x + 16.0, y, w - 18.0, line),
        size,
        fg,
        Align::Left,
        label,
    );
    w
}

/// A small square state dot (the website's `dk-dot`), vertically centred on a line at `y`.
fn dot(ctx: &mut Ctx, x: f32, y: f32, line: f32, st: &str) {
    let s = 7.0;
    let r = Rect::new(x, y + (line - s) / 2.0, s, s);
    let c = state_color(ctx, st);
    if st == "main" {
        ctx.scene.stroke(r, c, 1.5);
    } else {
        ctx.scene.fill(r, c);
    }
}

/// An opaque tint over the panel (see `Ctx::tint`).
fn tint(ctx: &Ctx, c: Color, a: f32) -> Color {
    ctx.tint(c, a)
}

// ---------------------------------------------------------------------------------------------
// Entry points
// ---------------------------------------------------------------------------------------------

/// The narrow layout in `body` (the sidebar tab, a classic panel, a narrow window).
pub fn draw_narrow(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool) {
    let ae = &state.ae;
    if !ae.paired && ae.screen != AeScreen::Settings {
        unpaired(ctx, body);
        return;
    }
    match ae.screen {
        AeScreen::List => narrow_list(ctx, body, ae),
        AeScreen::Thread => narrow_thread(ctx, body, state, editing),
        AeScreen::Settings => settings_screen(ctx, body, ae, true),
    }
    confirm_card(ctx, body, ae);
}

/// The wide workspace in `area` (the full Aetheris window).
pub fn draw_wide(ctx: &mut Ctx, area: Rect, state: &ShellState, editing: bool) {
    let ae = &state.ae;
    let t = ctx.theme;
    let line = ctx.line();
    if !ae.paired && ae.screen != AeScreen::Settings {
        unpaired(ctx, area.inset(24.0));
        return;
    }
    let status_h = (line * 1.4).round();
    let main = Rect::new(area.x, area.y, area.w, area.h - status_h);
    let insp_open = ae.inspector_open && ae.screen != AeScreen::Settings;
    let (rail_w, insp_w) =
        super::ae_layout::columns(area.w, ae.rail_open, insp_open, ae.rail_w, ae.insp_w);
    ae.wide_cols.set((area.w, rail_w, insp_w));
    let rail = Rect::new(main.x, main.y, rail_w, main.h);
    let insp = Rect::new(main.right() - insp_w, main.y, insp_w, main.h);
    let center = Rect::new(rail.right(), main.y, main.w - rail_w - insp_w, main.h);
    let sep = with_alpha(t.border, 0.22);
    ctx.scene.vline(rail.right(), main.y, main.h, sep);
    if insp_w > 0.0 {
        ctx.scene.vline(insp.x, main.y, main.h, sep);
    }
    ctx.scene.hline(area.x, main.bottom(), area.w, sep);
    wide_rail(ctx, rail, ae);
    if ae.screen == AeScreen::Settings {
        settings_screen(ctx, center.inset_xy(28.0, 10.0), ae, false);
    } else {
        wide_center(ctx, center, state, editing);
        if insp_w > 0.0 {
            inspector(ctx, insp, ae);
        }
    }
    status_bar(
        ctx,
        Rect::new(area.x, main.bottom() + 1.0, area.w, status_h - 1.0),
        ae,
    );
    splitters(ctx, main, ae, rail_w, insp_w);
    confirm_card(ctx, area, ae);
}

/// The column drag handles: a small grip always, the edge lit while hovered or dragged (the web's
/// `.dk-split`). Pushed after the panes so they win over them; an open confirmation covers them.
fn splitters(ctx: &mut Ctx, main: Rect, ae: &AetherisView, rail_w: f32, insp_w: f32) {
    let t = ctx.theme;
    for (id, r) in super::ae_layout::splitters(main, ae.rail_open, rail_w, insp_w) {
        let edge = if id == super::ae_layout::SPLIT_RAIL {
            main.x + rail_w
        } else {
            main.right() - insp_w
        };
        let active =
            ae.split_drag == Some(id) || (ae.split_drag.is_none() && ae.split_hover == Some(id));
        if active {
            ctx.scene.fill(r, with_alpha(t.border, 0.10));
            ctx.scene.vline(edge, main.y, main.h, t.border);
        }
        // Grip: three short dashes mid-height.
        let c = with_alpha(t.border, if active { 0.9 } else { 0.35 });
        let mid = main.y + main.h / 2.0;
        for k in -1..=1 {
            ctx.scene.fill(
                Rect::new(edge - 1.0, mid + k as f32 * 6.0 - 1.5, 3.0, 3.0),
                c,
            );
        }
        ctx.hits.push(r, hit(AeHit::Splitter(id)));
    }
}

fn unpaired(ctx: &mut Ctx, body: Rect) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.scene.text_bold(
        Rect::new(body.x, body.y, body.w, line * 1.4),
        (ctx.font() * 1.2).round(),
        t.border,
        Align::Left,
        "AETHERIS",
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
}

/// The "A" mark.
fn mark(ctx: &mut Ctx, x: f32, y: f32, size: f32) {
    let t = ctx.theme;
    let r = Rect::new(x, y, size, size);
    ctx.scene.fill_rounded(r, tint(ctx, t.border, 0.18), 3.0);
    ctx.scene
        .text_bold(r, (size * 0.72).round(), t.border, Align::Center, "A");
}

fn live_word(ctx: &mut Ctx, right: f32, y: f32, ae: &AetherisView) -> f32 {
    let t = ctx.theme;
    let small = ctx.small();
    let line = ctx.line();
    let (word, c) = if ae.connected {
        ("live", t.border)
    } else {
        ("offline", t.warning)
    };
    let w = ctx.text_w(word, small) + 14.0;
    ctx.scene
        .fill(Rect::new(right - w, y + (line - 6.0) / 2.0, 6.0, 6.0), c);
    ctx.scene.text_aligned(
        Rect::new(right - w + 10.0, y, w - 10.0, line),
        small,
        t.text_secondary,
        Align::Left,
        word,
    );
    w
}

fn usage_chip(ctx: &mut Ctx, right: f32, y: f32, ae: &AetherisView) -> f32 {
    let Some(u) = &ae.usage else { return 0.0 };
    let t = ctx.theme;
    let small = ctx.small();
    let line = ctx.line();
    let label = format!("{:.0}%", u.used * 100.0);
    let w = ctx.text_w(&label, small) + 24.0;
    let r = Rect::new(right - w, y + 1.0, w, line - 2.0);
    ctx.scene.panel(
        r,
        tint(ctx, t.border, 0.06),
        with_alpha(t.border, 0.5),
        1.0,
        0.0,
    );
    ctx.scene.fill(
        Rect::new(r.x + 6.0, r.y + (r.h - 6.0) / 2.0, 6.0, 6.0),
        t.border,
    );
    ctx.scene.text_aligned(
        Rect::new(r.x + 14.0, r.y + (r.h - line) / 2.0, r.w - 16.0, line),
        small,
        t.text_primary,
        Align::Left,
        label,
    );
    ctx.hits.push(r, hit(AeHit::Usage));
    w
}

// ---------------------------------------------------------------------------------------------
// Thread list (rail)
// ---------------------------------------------------------------------------------------------

fn narrow_list(ctx: &mut Ctx, body: Rect, ae: &AetherisView) {
    let t = ctx.theme;
    let line = ctx.line();
    let head_h = (line * 1.8).round();
    mark(
        ctx,
        body.x + 2.0,
        body.y + (head_h - line * 1.1) / 2.0,
        line * 1.1,
    );
    ctx.scene.text_bold(
        Rect::new(
            body.x + line * 1.6,
            body.y + (head_h - line) / 2.0,
            body.w,
            line,
        ),
        ctx.font(),
        t.text_primary,
        Align::Left,
        "Aetheris",
    );
    let lw = live_word(ctx, body.right(), body.y + (head_h - line) / 2.0, ae);
    usage_chip(
        ctx,
        body.right() - lw - 8.0,
        body.y + (head_h - line) / 2.0,
        ae,
    );
    ctx.scene
        .hline(body.x, body.y + head_h, body.w, with_alpha(t.border, 0.3));
    let foot_h = (line * 1.8).round();
    let foot = Rect::new(body.x, body.bottom() - foot_h, body.w, foot_h);
    ctx.scene
        .hline(body.x, foot.y, body.w, with_alpha(t.border, 0.3));
    let gear = Rect::new(foot.x, foot.y + 2.0, body.w.min(200.0), foot_h - 4.0);
    ctx.scene.text_bold(
        Rect::new(gear.x + 4.0, gear.y + (gear.h - line) / 2.0, gear.w, line),
        ctx.small(),
        t.text_secondary,
        Align::Left,
        "⚙  SETTINGS",
    );
    ctx.hits.push(gear, hit(AeHit::Settings));
    let jb = Rect::new(body.x, body.y + head_h + 6.0, body.w, (line * 1.35).round());
    jump_box(ctx, jb, ae);
    let list_top = owner_bar(ctx, body, jb.bottom() + 6.0, ae);
    let list = Rect::new(body.x, list_top + 4.0, body.w, foot.y - list_top - 8.0);
    if ae.threads.is_empty() {
        ctx.label_small(
            Rect::new(list.x + 6.0, list.y + 6.0, list.w, line),
            if ae.connected {
                "Loading…"
            } else {
                "offline: reconnecting…"
            },
            t.text_dim,
        );
        return;
    }
    rows(ctx, list, ae, false);
}

fn wide_rail(ctx: &mut Ctx, area: Rect, ae: &AetherisView) {
    let t = ctx.theme;
    let line = ctx.line();
    let head_h = (line * 1.9).round();
    if !ae.rail_open {
        let r = Rect::new(area.x, area.y, area.w, head_h);
        mark(
            ctx,
            area.x + (area.w - line * 1.1) / 2.0,
            area.y + (head_h - line * 1.1) / 2.0,
            line * 1.1,
        );
        ctx.hits.push(r, hit(AeHit::RailToggle));
        // Compact rows: dots and two letters.
        let mut y = area.y + head_h + 6.0;
        for (i, th) in ae.threads.iter().enumerate() {
            if th.archived || th.kind == "group" || y + line * 1.6 > area.bottom() {
                continue;
            }
            let r = Rect::new(area.x + 2.0, y, area.w - 4.0, line * 1.5);
            if th.id == ae.thread {
                ctx.scene.fill(r, tint(ctx, t.border, 0.12));
            }
            dot(
                ctx,
                r.x + 4.0,
                r.y + (r.h - line) / 2.0,
                line,
                if th.is_main() { "main" } else { &th.state },
            );
            let mono: String = th.title.chars().take(2).collect();
            ctx.label_small(
                Rect::new(r.x + 15.0, r.y + (r.h - line) / 2.0, r.w - 15.0, line),
                &mono,
                t.text_secondary,
            );
            ctx.hits
                .push(r, HitTarget::Sidebar(SidebarItem::AeThread(i)));
            y += line * 1.6;
        }
        return;
    }
    mark(
        ctx,
        area.x + 12.0,
        area.y + (head_h - line * 1.1) / 2.0,
        line * 1.1,
    );
    ctx.scene.text_bold(
        Rect::new(
            area.x + 16.0 + line * 1.2,
            area.y + (head_h - line) / 2.0,
            area.w,
            line,
        ),
        ctx.font(),
        t.text_primary,
        Align::Left,
        "Aetheris",
    );
    let tog = Rect::new(
        area.right() - 30.0,
        area.y + (head_h - line) / 2.0,
        24.0,
        line,
    );
    ctx.scene
        .text_aligned(tog, ctx.font(), t.text_dim, Align::Center, "«");
    ctx.hits.push(tog, hit(AeHit::RailToggle));
    ctx.scene
        .hline(area.x, area.y + head_h, area.w, with_alpha(t.border, 0.22));
    let foot_h = (line * 1.8).round();
    let foot = Rect::new(area.x, area.bottom() - foot_h, area.w, foot_h);
    ctx.scene
        .hline(area.x, foot.y, area.w, with_alpha(t.border, 0.22));
    let gear = Rect::new(foot.x + 8.0, foot.y + 2.0, area.w - 16.0, foot_h - 4.0);
    let on = ae.screen == AeScreen::Settings;
    if on {
        ctx.scene.fill(gear, tint(ctx, t.border, 0.12));
    }
    ctx.label_small(
        Rect::new(gear.x + 6.0, gear.y + (gear.h - line) / 2.0, gear.w, line),
        "⚙  Settings",
        if on { t.text_primary } else { t.text_secondary },
    );
    ctx.hits.push(gear, hit(AeHit::Settings));
    let jb = Rect::new(
        area.x + 8.0,
        area.y + head_h + 8.0,
        area.w - 16.0,
        (line * 1.35).round(),
    );
    jump_box(ctx, jb, ae);
    let top = jb.bottom() + 6.0;
    let list = Rect::new(area.x + 4.0, top, area.w - 8.0, foot.y - top - 4.0);
    rows(ctx, list, ae, true);
}

/// "Jump to…  Ctrl+K", or the query being typed.
fn jump_box(ctx: &mut Ctx, r: Rect, ae: &AetherisView) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let on = ae.jump.is_some();
    ctx.scene.panel(
        r,
        tint(ctx, t.border, if on { 0.1 } else { 0.04 }),
        with_alpha(t.border, if on { 0.9 } else { 0.35 }),
        1.0,
        0.0,
    );
    let ty = r.y + (r.h - line) / 2.0;
    match &ae.jump {
        Some(q) => {
            let shown = if q.is_empty() {
                "type a thread name…"
            } else {
                q.as_str()
            };
            let c = if q.is_empty() {
                t.text_dim
            } else {
                t.text_primary
            };
            let s = ctx.fit_text(shown, r.w - 20.0, small);
            ctx.label_small(Rect::new(r.x + 8.0, ty, r.w - 16.0, line), &s, c);
            if (ctx.pulse * 4.0) as i32 % 2 == 0 {
                let cx = r.x
                    + 8.0
                    + if q.is_empty() {
                        0.0
                    } else {
                        ctx.text_w(q, small) + 1.0
                    };
                ctx.scene.fill(
                    Rect::new(cx.min(r.right() - 4.0), ty + 2.0, 1.5, line - 4.0),
                    t.border,
                );
            }
        }
        None => {
            ctx.label_small(
                Rect::new(r.x + 8.0, ty, r.w - 16.0, line),
                "Jump to…",
                t.text_dim,
            );
            let k = "Ctrl+K";
            let kw = ctx.text_w(k, small) + 10.0;
            let kr = Rect::new(r.right() - kw - 4.0, r.y + 3.0, kw, r.h - 6.0);
            ctx.scene.stroke(kr, with_alpha(t.border, 0.4), 1.0);
            ctx.scene.text_aligned(
                Rect::new(kr.x, ty, kr.w, line),
                small,
                t.text_dim,
                Align::Center,
                k,
            );
        }
    }
    ctx.hits.push(r, hit(AeHit::Jump));
}

fn row_h(row: &AeRow, ae: &AetherisView, line: f32, wide: bool) -> f32 {
    match row {
        AeRow::Label(_) => (line * 1.7).round(),
        AeRow::Group { .. } => (line * 1.5).round(),
        AeRow::Archived { .. } => (line * 1.6).round(),
        AeRow::Missing { .. } => (line * 2.3).round(),
        AeRow::Thread { index, .. } => {
            let th = &ae.threads[*index];
            let badge = !th.tag.is_empty()
                || !wide
                    && (!th.state.is_empty() && th.state != "none" || th.pending_questions > 0);
            let shared = if th.shared.is_empty() { 0.0 } else { line };
            shared
                + if th.line.is_empty() && !badge {
                    (line * 1.6).round()
                } else if badge {
                    (line * 3.4).round()
                } else {
                    (line * 2.4).round()
                }
        }
    }
}

/// The list of rows in `area`, scrolled by `ae.rail_scroll` pixels.
fn rows(ctx: &mut Ctx, area: Rect, ae: &AetherisView, wide: bool) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    ctx.hits.push(area, hit(AeHit::RailArea));
    let total: f32 = ae.rows.iter().map(|r| row_h(r, ae, line, wide)).sum();
    let max = (total - area.h).max(0.0);
    ae.rail_scroll_max.set(max);
    let mut y = area.y - ae.rail_scroll.clamp(0.0, max);
    let indent = 14.0;
    for (ri, row) in ae.rows.iter().enumerate() {
        let h = row_h(row, ae, line, wide);
        let r = Rect::new(area.x, y, area.w, h);
        y += h;
        if r.y < area.y - 0.5 || r.bottom() > area.bottom() + 0.5 {
            continue;
        }
        match row {
            AeRow::Label(text) => {
                ctx.scene.text_bold(
                    Rect::new(r.x + 10.0, r.bottom() - line * 1.1, r.w, line),
                    (small * 0.92).round(),
                    t.text_dim,
                    Align::Left,
                    text.to_ascii_uppercase(),
                );
            }
            AeRow::Group {
                name,
                depth,
                collapsed,
                ..
            } => {
                let x = r.x + 10.0 + *depth as f32 * indent;
                let chev = if *collapsed { "›" } else { "⌄" };
                ctx.scene.text_aligned(
                    Rect::new(x, r.y + (h - line) / 2.0, 14.0, line),
                    small,
                    t.text_dim,
                    Align::Left,
                    chev,
                );
                ctx.scene.text_bold(
                    Rect::new(x + 16.0, r.y + (h - line) / 2.0, r.right() - x - 16.0, line),
                    (small * 0.92).round(),
                    t.text_secondary,
                    Align::Left,
                    name.to_ascii_uppercase(),
                );
                ctx.hits.push(r, hit(AeHit::Row(ri)));
            }
            AeRow::Archived { count, open } => {
                ctx.scene.text_bold(
                    Rect::new(r.x + 10.0, r.y + (h - line) / 2.0, r.w - 20.0, line),
                    (small * 0.92).round(),
                    t.text_dim,
                    Align::Left,
                    format!("ARCHIVED · {count}  {}", if *open { "⌄" } else { "›" }),
                );
                ctx.hits.push(r, hit(AeHit::Row(ri)));
            }
            AeRow::Missing { project, depth } => {
                let x = r.x + 10.0 + *depth as f32 * indent;
                ctx.label_small(
                    Rect::new(x + 14.0, r.y + 3.0, r.right() - x - 14.0, line),
                    project,
                    t.text_dim,
                );
                ctx.label_small(
                    Rect::new(x + 14.0, r.y + 3.0 + line, r.right() - x - 14.0, line),
                    "not set up yet",
                    t.text_dim,
                );
            }
            AeRow::Thread { index, depth } => {
                thread_row(
                    ctx,
                    r,
                    &ae.threads[*index],
                    ae.thread == ae.threads[*index].id && (wide || ae.screen != AeScreen::List),
                    *depth,
                    wide,
                );
                ctx.hits
                    .push(r, HitTarget::Sidebar(SidebarItem::AeThread(*index)));
            }
        }
    }
    if max > 0.0 {
        let track = Rect::new(area.right() - 3.0, area.y, 3.0, area.h);
        ctx.scene.fill(track, with_alpha(t.border, 0.1));
        let frac = area.h / total;
        let pos = ae.rail_scroll.clamp(0.0, max) / total;
        ctx.scene.fill(
            Rect::new(
                track.x,
                area.y + area.h * pos,
                3.0,
                (area.h * frac).max(12.0),
            ),
            with_alpha(t.border, 0.6),
        );
    }
}

fn thread_row(ctx: &mut Ctx, r: Rect, th: &AeThreadView, current: bool, depth: usize, wide: bool) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let x0 = r.x + 8.0 + depth as f32 * 14.0;
    if depth > 0 {
        ctx.scene
            .vline(x0 - 6.0, r.y + 2.0, r.h - 4.0, with_alpha(t.border, 0.25));
    }
    if current {
        ctx.scene.fill(
            Rect::new(x0 - 4.0, r.y + 1.0, r.right() - x0 + 4.0, r.h - 2.0),
            tint(ctx, t.border, 0.1),
        );
        ctx.scene
            .fill(Rect::new(x0 - 4.0, r.y + 1.0, 2.0, r.h - 2.0), t.border);
    }
    let st = if th.is_main() {
        "main"
    } else {
        th.state.as_str()
    };
    let top = r.y + 4.0;
    if th.tag.is_empty() || th.is_main() {
        dot(ctx, x0 + 2.0, top, line, st);
    } else {
        let s = 7.0;
        let c = tag_dot(ctx, &th.tag_tone, &th.tag_kind);
        ctx.scene
            .fill(Rect::new(x0 + 2.0, top + (line - s) / 2.0, s, s), c);
    }
    let tx = x0 + 15.0;
    // right side: questions badge, unread dot, time
    let mut right = r.right() - 6.0;
    if !th.ago.is_empty() {
        let w = ctx.text_w(&th.ago, small) + 2.0;
        ctx.scene.text_aligned(
            Rect::new(right - w, top, w, line),
            small,
            t.text_dim,
            Align::Right,
            th.ago.clone(),
        );
        right -= w + 6.0;
    }
    if th.unread {
        ctx.scene.fill(
            Rect::new(right - 6.0, top + (line - 6.0) / 2.0, 6.0, 6.0),
            t.accent,
        );
        right -= 12.0;
    }
    if wide && th.pending_questions > 0 {
        let q = format!("{}?", th.pending_questions);
        let w = ctx.text_w(&q, small) + 10.0;
        let b = Rect::new(right - w, top + 1.0, w, line - 2.0);
        ctx.scene.fill_rounded(b, with_alpha(t.warning, 0.25), 2.0);
        ctx.scene
            .text_aligned(b, small, t.warning, Align::Center, q);
        right -= w + 6.0;
    }
    let name = ctx.fit_text(&th.title, right - tx, ctx.font());
    ctx.scene.text_bold(
        Rect::new(tx, top, right - tx, line),
        ctx.font(),
        if current || th.unread {
            t.text_primary
        } else {
            t.text_secondary
        },
        Align::Left,
        name,
    );
    let mut ly = top + line * 1.05;
    if !th.shared.is_empty() {
        let l = ctx.fit_text(&th.shared, r.right() - tx - 6.0, small);
        ctx.label_small(
            Rect::new(tx, ly, r.right() - tx - 6.0, line),
            &l,
            t.text_dim,
        );
        ly += line;
    }
    // As on the website: the tag, then what the project is doing.
    if !th.tag.is_empty() {
        let x = tx + status_tag(ctx, tx, ly, line, th, r.right() - tx - 6.0) + 8.0;
        if !wide && th.pending_questions > 0 {
            ctx.label_small(
                Rect::new(x, ly, 80.0, line),
                &format!("{}?", th.pending_questions),
                t.warning,
            );
        }
        ly += line + 2.0;
    }
    if !th.line.is_empty() {
        let l = ctx.fit_text(&th.line, r.right() - tx - 6.0, small);
        ctx.label_small(
            Rect::new(tx, ly, r.right() - tx - 6.0, line),
            &l,
            if th.line_live { t.border } else { t.text_dim },
        );
        ly += line;
    }
    if th.tag.is_empty()
        && !wide
        && ((!th.state.is_empty() && th.state != "none") || th.pending_questions > 0)
    {
        let mut x = tx;
        if !th.state.is_empty() && th.state != "none" {
            ctx.scene.fill(
                Rect::new(x, ly + (line - 6.0) / 2.0, 6.0, 6.0),
                state_color(ctx, &th.state),
            );
            let w = th.state_word.to_ascii_uppercase();
            let ww = ctx.text_w(&w, small) + 4.0;
            ctx.scene.text_bold(
                Rect::new(x + 10.0, ly, ww, line),
                (small * 0.9).round(),
                t.text_secondary,
                Align::Left,
                w,
            );
            x += ww + 18.0;
        }
        if th.pending_questions > 0 {
            ctx.label_small(
                Rect::new(x, ly, 80.0, line),
                &format!("{}?", th.pending_questions),
                t.warning,
            );
        }
    }
}

// ---------------------------------------------------------------------------------------------
// Conversation
// ---------------------------------------------------------------------------------------------

fn subtitle(ae: &AetherisView) -> String {
    match ae.threads.iter().find(|t| t.id == ae.thread) {
        Some(th) if th.is_main() => "Your main conversation".into(),
        Some(th) if th.kind == "group" => "Group room".into(),
        Some(th) => {
            let mut parts = Vec::new();
            if !th.state.is_empty() && th.state != "none" {
                parts.push(th.state_word.clone());
            }
            if !th.activity.is_empty() && th.line_live {
                parts.push(th.activity.clone());
            }
            if parts.is_empty() {
                "project".into()
            } else {
                parts.join(" · ")
            }
        }
        None => String::new(),
    }
}

fn title_of(ae: &AetherisView) -> String {
    ae.threads
        .iter()
        .find(|t| t.id == ae.thread)
        .map(|t| t.title.clone())
        .unwrap_or_else(|| "Aetheris".into())
}

fn narrow_thread(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool) {
    let ae = &state.ae;
    let t = ctx.theme;
    let line = ctx.line();
    let head_h = (line * 2.3).round();
    let back = Rect::new(body.x, body.y, 28.0, head_h);
    ctx.scene.text_aligned(
        Rect::new(back.x, back.y + (head_h - line) / 2.0, back.w, line),
        (ctx.font() * 1.3).round(),
        t.text_secondary,
        Align::Center,
        "‹",
    );
    ctx.hits.push(back, hit(AeHit::Back));
    let tx = body.x + 34.0;
    let title = ctx.fit_text(&title_of(ae), body.right() - tx - 60.0, ctx.font());
    ctx.scene.text_bold(
        Rect::new(tx, body.y + 3.0, body.right() - tx, line),
        ctx.font(),
        t.text_primary,
        Align::Left,
        title,
    );
    let sub = if ae.connected {
        subtitle(ae)
    } else {
        "offline: reconnecting…".into()
    };
    live_word(ctx, body.right(), body.y + 3.0, ae);
    // The main thread's header has "Stop Aetheris" (the web's phone header).
    let mut sub_w = body.right() - tx;
    if let Some(c) = ae.control.as_ref().filter(|_| ae.thread == "main") {
        let label = stop_label(c);
        let bw = btn_w(ctx, label);
        let r = Rect::new(body.right() - bw, body.y + 3.0 + line, bw, line);
        ctl_button(
            ctx,
            r,
            label,
            true,
            c.working.is_none(),
            AeHit::StopAetheris,
        );
        sub_w -= bw + 8.0;
    }
    let sub = ctx.fit_text(&sub, sub_w, ctx.small());
    ctx.label_small(
        Rect::new(tx, body.y + 3.0 + line, sub_w, line),
        &sub,
        if ae.connected { t.text_dim } else { t.warning },
    );
    ctx.scene
        .hline(body.x, body.y + head_h, body.w, with_alpha(t.border, 0.3));
    let conv = Rect::new(body.x, body.y + head_h + 4.0, body.w, body.h - head_h - 4.0);
    conversation(ctx, conv, state, editing, false);
}

fn wide_center(ctx: &mut Ctx, area: Rect, state: &ShellState, editing: bool) {
    let ae = &state.ae;
    let t = ctx.theme;
    let line = ctx.line();
    let head_h = (line * 1.9).round();
    let x = area.x + 22.0;
    let corner_w = 240.0;
    // A long title is cut before the corner buttons (collapse/expand, inspector).
    let title = ctx.fit_text(
        &title_of(ae),
        (area.w - 44.0 - corner_w - 10.0).max(0.0),
        ctx.font(),
    );
    let tw = ctx.text_w(&title, ctx.font()) + 10.0;
    ctx.scene.text_bold(
        Rect::new(x, area.y + (head_h - line) / 2.0, tw, line),
        ctx.font(),
        t.text_primary,
        Align::Left,
        title,
    );
    let sub = if ae.connected {
        subtitle(ae)
    } else {
        "offline: reconnecting…".into()
    };
    let sub = ctx.fit_text(&sub, area.w - tw - 44.0 - corner_w, ctx.small());
    ctx.label_small(
        Rect::new(x + tw + 4.0, area.y + (head_h - line) / 2.0, area.w, line),
        &sub,
        t.text_dim,
    );
    // corner: collapse-all and the inspector button when it is hidden
    let mut cx = area.right() - 12.0;
    if !ae.inspector_open {
        let label = "» inspector";
        let w = ctx.text_w(label, ctx.small()) + 12.0;
        let r = Rect::new(cx - w, area.y + (head_h - line) / 2.0, w, line);
        ctx.label_small(r, label, t.text_secondary);
        ctx.hits.push(r, hit(AeHit::InspectorToggle));
        cx -= w + 10.0;
    }
    let label = "z collapse/expand";
    let w = ctx.text_w(label, ctx.small()) + 12.0;
    let r = Rect::new(cx - w, area.y + (head_h - line) / 2.0, w, line);
    ctx.label_small(r, label, t.text_dim);
    ctx.hits.push(r, hit(AeHit::CollapseAll));
    ctx.scene
        .hline(area.x, area.y + head_h, area.w, with_alpha(t.border, 0.22));
    // A centred reading column, like the website (prose capped at a reading width).
    let body_w = (area.w - 44.0).min(1100.0);
    let conv = Rect::new(
        area.x + (area.w - body_w) / 2.0,
        area.y + head_h + 6.0,
        body_w,
        area.h - head_h - 12.0,
    );
    conversation(ctx, conv, state, editing, true);
}

/// The transcript and the composer under it.
pub fn conversation(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool, wide: bool) {
    let ae = &state.ae;
    let body = hold_banner(ctx, body, ae);
    let comp_top = composer(ctx, body, ae, editing, wide);
    let comp_top = inbox_bars(ctx, body, comp_top, ae);
    let area = Rect::new(body.x, body.y, body.w, (comp_top - 8.0 - body.y).max(0.0));
    transcript(ctx, area, ae, wide);
}

// ---------------------------------------------------------------------------------------------
// Composer
// ---------------------------------------------------------------------------------------------

/// Labels of the context-sharing buttons, in `AeShare(i)` order.
const SHARE: [&str; 4] = ["SCREEN", "REGION", "WINDOW", "CLIP"];
const SHARE_SHORT: [&str; 4] = ["SCRN", "AREA", "WIN", "CLIP"];

/// Draws the composer at the bottom of `body`; returns its top.
fn composer(ctx: &mut Ctx, body: Rect, ae: &AetherisView, editing: bool, wide: bool) -> f32 {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let gap = 4.0;
    let comp = super::aetheris::composer_layout(
        &ae.input,
        ae.caret,
        body.w,
        crate::widgets::char_w(ctx.metrics),
    );
    let input_h = (line * (comp.visible as f32 + 0.7)).round();
    let btn_h = (line * 1.15).round();
    let mic = if ae.recording { "● REC" } else { "MIC" };
    let send = if ae.screen != AeScreen::Settings && turn_running(ae) && ae.input.trim().is_empty()
    {
        "STOP"
    } else {
        "SEND"
    };
    // One row: the target on the left, the buttons on the right (two rows when narrow).
    let font = small;
    let labels: Vec<&str> = if wide {
        SHARE.iter().copied().chain([mic, send]).collect()
    } else {
        SHARE_SHORT.iter().copied().chain([mic, send]).collect()
    };
    let bw_each: Vec<f32> = labels
        .iter()
        .map(|l| (ctx.text_w(l, font) + 18.0).max(44.0))
        .collect();
    let buttons_w: f32 = bw_each.iter().sum::<f32>() + gap * (labels.len() as f32 - 1.0);
    // A long project name is cut to the column (it gets a row of its own when needed).
    let target = target_label(ae).map(|s| ctx.fit_text(&s, (body.w - 16.0).max(0.0), small));
    let target_w = target
        .as_ref()
        .map(|s| ctx.text_w(s, small) + 16.0)
        .unwrap_or(0.0);
    let one_row = target_w + buttons_w + 12.0 <= body.w;
    let rows_h = if one_row { btn_h } else { btn_h * 2.0 + gap };
    let bottom = body.bottom();
    let btn_y = bottom - btn_h;
    let input_y = bottom - rows_h - 6.0 - input_h;
    let pend_y = input_y
        - if ae.pending.is_empty() {
            0.0
        } else {
            line + 2.0
        };
    // buttons, right-aligned
    let mut x = body.right() - buttons_w;
    for (i, label) in labels.iter().enumerate() {
        let (active, target_hit) = match i {
            0..=3 => (false, HitTarget::Sidebar(SidebarItem::AeShare(i as u8))),
            4 => (ae.recording, HitTarget::Sidebar(SidebarItem::AeMic)),
            _ => (
                send == "STOP",
                HitTarget::Sidebar(if send == "STOP" {
                    SidebarItem::AeStop
                } else {
                    SidebarItem::AeSend
                }),
            ),
        };
        let w = bw_each[i];
        let r = Rect::new(x, btn_y, w, btn_h);
        if i == 5 && !active {
            // The send arrow reads as the primary action.
            ctx.scene
                .panel(r, tint(ctx, t.border, 0.2), t.border, 1.0, 0.0);
            ctx.scene.text_aligned(
                Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w, line),
                font,
                t.text_primary,
                Align::Center,
                format!("{label} →"),
            );
            ctx.hits.push(r, target_hit);
        } else {
            ctx.chip_sized(r, label, active, target_hit, font);
        }
        x += w + gap;
    }
    if let Some(label) = target {
        let ty = if one_row { btn_y } else { btn_y - btn_h - gap };
        let r = Rect::new(body.x, ty, target_w, btn_h);
        ctx.scene.text_aligned(
            Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w, line),
            small,
            t.text_secondary,
            Align::Left,
            label,
        );
        ctx.hits.push(r, hit(AeHit::Target));
    } else if wide && one_row {
        ctx.label_small(
            Rect::new(
                body.x,
                btn_y + (btn_h - line) / 2.0,
                body.w - buttons_w - 12.0,
                line,
            ),
            "Enter send · ⇧Enter newline",
            t.text_dim,
        );
    }
    let placeholder = match ae.threads.iter().find(|t| t.id == ae.thread) {
        Some(th) if th.kind == "project" && !ae.to_aetheris => format!("> Message {}", th.title),
        Some(th) if th.kind == "group" => format!("> Message the {} room", th.title),
        _ => "> Message Aetheris".to_string(),
    };
    super::aetheris::draw_text_editor(
        ctx,
        Rect::new(body.x, input_y, body.w, input_h),
        &ae.input,
        &comp,
        ae.caret,
        ae.anchor,
        editing,
        &placeholder,
        HitTarget::Sidebar(SidebarItem::AeInput),
    );
    if !ae.pending.is_empty() {
        ctx.label_small(
            Rect::new(body.x, pend_y, body.w, line),
            &format!("attached: {}", ae.pending.join(", ")),
            t.accent,
        );
    }
    pend_y
}

/// A project's worker is mid-turn (only those can be interrupted, as on the website).
fn turn_running(ae: &AetherisView) -> bool {
    ae.thread.starts_with("project:")
        && ae
            .blocks
            .iter()
            .any(|b| matches!(b, AeBlock::Spinner { .. }))
}

/// "→ to edex-de" / "→ to Aetheris" in project threads (click toggles).
fn target_label(ae: &AetherisView) -> Option<String> {
    let th = ae.threads.iter().find(|t| t.id == ae.thread)?;
    if th.kind != "project" {
        return None;
    }
    Some(if ae.to_aetheris {
        "→ to Aetheris  ⇄".to_string()
    } else {
        format!("→ to {}  ⇄", th.title)
    })
}

// ---------------------------------------------------------------------------------------------
// Transcript
// ---------------------------------------------------------------------------------------------

/// One laid-out line of a block.
enum L {
    /// Markdown text (wrapped already).
    Rich(rich::Line, Color),
    /// Plain spans on one line (cut to fit).
    Spans(Vec<(String, Color, bool)>),
    /// A right-aligned small label.
    Right(String, Color),
    /// A clickable option chip.
    Opt(String, HitTarget),
    /// Empty space (padding inside a box).
    Gap,
}

struct Laid {
    lines: Vec<(L, f32)>,
    /// Extra left inset of the lines.
    indent: f32,
    bg: Option<Color>,
    border: Option<Color>,
    bar: Option<Color>,
    target: Option<HitTarget>,
    pad: f32,
    /// Box only around the lines from this index (the user bubble under its label).
    box_from: usize,
    /// Right-aligned box narrower than the column (narrow user messages).
    box_w: Option<f32>,
    /// A "›" prompt mark at the box's left (the website's desktop user lines).
    prompt: bool,
}

impl Laid {
    fn new() -> Laid {
        Laid {
            lines: Vec::new(),
            indent: 0.0,
            bg: None,
            border: None,
            bar: None,
            target: None,
            pad: 0.0,
            box_from: 0,
            box_w: None,
            prompt: false,
        }
    }
    fn h(&self, lh: f32) -> f32 {
        self.lines.iter().map(|(_, k)| k * lh).sum::<f32>() + self.pad * 2.0
    }
}

fn lay_rich(text: &str, cols: usize, color: Color, out: &mut Vec<(L, f32)>) {
    for l in rich::layout(text, cols) {
        out.push((L::Rich(l, color), 1.0));
    }
}

fn wrap_plain(text: &str, cols: usize) -> Vec<String> {
    let mut out = Vec::new();
    for raw in text.lines() {
        let chars: Vec<char> = raw.chars().collect();
        if chars.is_empty() {
            out.push(String::new());
            continue;
        }
        for chunk in chars.chunks(cols.max(8)) {
            out.push(chunk.iter().collect());
        }
    }
    out
}

fn lay_block(ctx: &Ctx, i: usize, b: &AeBlock, w: f32, cw: f32, wide: bool) -> Laid {
    let t = ctx.theme;
    let mut l = Laid::new();
    let cols_for = |inset: f32| ((w - inset) / cw).floor().max(8.0) as usize;
    match b {
        AeBlock::User {
            text,
            time,
            pending,
            failed,
            sender,
            attachments,
            seen,
        } => {
            let who = sender.clone().unwrap_or_else(|| "YOU".into());
            let status = if *failed {
                " · not sent"
            } else if *pending {
                " · sending…"
            } else {
                ""
            };
            l.lines.push((
                L::Right(
                    format!("{} {time}{status}", who.to_ascii_uppercase()),
                    if *failed { t.error } else { t.text_dim },
                ),
                1.0,
            ));
            l.box_from = 1;
            l.lines.push((L::Gap, 0.35));
            let inner = if wide {
                w - 28.0
            } else {
                (w * 0.86).max(120.0) - 20.0
            };
            let cols = ((inner - 24.0) / cw).floor().max(8.0) as usize;
            let start = l.lines.len();
            lay_rich(text, cols, t.text_primary, &mut l.lines);
            if l.lines.len() == start {
                l.lines
                    .push((L::Spans(vec![(String::new(), t.text_primary, false)]), 1.0));
            }
            if !attachments.is_empty() {
                l.lines.push((
                    L::Spans(vec![(
                        format!("📎 {}", attachments.join(", ")),
                        t.text_secondary,
                        false,
                    )]),
                    1.0,
                ));
            }
            l.lines.push((L::Gap, 0.35));
            let size = if wide { ctx.font() } else { ctx.small() };
            if !wide {
                let longest = l.lines[1..]
                    .iter()
                    .map(|(x, _)| match x {
                        L::Rich(r, _) => ctx.text_w(&r.text(), size) + r.indent as f32 * cw,
                        L::Spans(s) => s.iter().map(|x| ctx.text_w(&x.0, size)).sum(),
                        _ => 0.0,
                    })
                    .fold(0.0, f32::max);
                l.box_w = Some((longest + 28.0).min(inner + 20.0));
            }
            l.prompt = wide;
            l.bg = Some(tint(ctx, t.text_primary, 0.04));
            l.border = Some(with_alpha(t.border, 0.35));
            if *seen {
                l.lines.push((L::Right("Seen".into(), t.text_dim), 1.0));
            }
        }
        AeBlock::Said {
            who,
            time,
            text,
            attachments,
            streaming,
        } => {
            let mut head = vec![
                ("● ".to_string(), t.border, false),
                (who.clone(), t.border, true),
            ];
            if !time.is_empty() {
                head.push((format!("  {time}"), t.text_dim, false));
            }
            if *streaming {
                head.push(("  …".into(), t.text_dim, false));
            }
            l.lines.push((L::Spans(head), 1.0));
            l.indent = 0.0;
            lay_rich(text, cols_for(16.0), t.text_primary, &mut l.lines);
            if !attachments.is_empty() {
                l.lines.push((
                    L::Spans(vec![(
                        format!("📎 {}", attachments.join(", ")),
                        t.text_secondary,
                        false,
                    )]),
                    1.0,
                ));
            }
        }
        AeBlock::System { text, time } => {
            l.lines.push((
                L::Spans(vec![
                    ("SYSTEM".into(), t.text_dim, true),
                    (format!("  {time}"), t.text_dim, false),
                ]),
                1.0,
            ));
            for s in wrap_plain(text, cols_for(20.0)).into_iter().take(6) {
                l.lines.push((L::Spans(vec![(s, t.text_dim, false)]), 1.0));
            }
            l.bg = Some(tint(ctx, t.text_dim, 0.05));
            l.pad = 6.0;
        }
        AeBlock::TurnLine {
            summary,
            foot,
            mark,
            time,
            expanded,
            failed,
            has_steps,
            ..
        } => {
            let c = if *failed { t.warning } else { t.text_dim };
            if *expanded {
                l.lines.push((
                    L::Spans(vec![
                        (
                            format!("{mark} "),
                            if *failed { t.warning } else { t.border },
                            false,
                        ),
                        (format!("{summary}{foot} · {time}"), c, false),
                        ("   collapse".into(), t.text_dim, false),
                    ]),
                    1.0,
                ));
            } else {
                l.lines.push((
                    L::Spans(vec![
                        (
                            if *has_steps {
                                "› ".into()
                            } else {
                                "· ".into()
                            },
                            t.text_dim,
                            false,
                        ),
                        (summary.clone(), c, false),
                        (format!("   {time}"), t.text_dim, false),
                    ]),
                    1.0,
                ));
            }
            if *has_steps || *expanded {
                l.target = Some(HitTarget::Sidebar(SidebarItem::AeItem(i)));
            }
        }
        AeBlock::Tool {
            name,
            arg,
            state,
            preview,
            more,
            depth,
            selected,
            ..
        } => {
            l.indent = *depth as f32 * 18.0;
            let dot_c = match state.as_str() {
                "error" => t.error,
                "running" => with_alpha(t.border, 0.45 + 0.55 * ctx.pulse),
                "lost" => t.text_dim,
                _ => t.border,
            };
            let mut head = vec![
                ("● ".to_string(), dot_c, false),
                (name.clone(), t.text_primary, true),
            ];
            if !arg.is_empty() {
                head.push((format!("({arg})"), t.text_secondary, false));
            }
            match state.as_str() {
                "running" => head.push(("  running…".into(), t.text_dim, false)),
                "lost" => head.push(("  no result".into(), t.text_dim, false)),
                "error" => head.push(("  error".into(), t.error, false)),
                _ => {}
            }
            l.lines.push((L::Spans(head), 1.0));
            let cols = cols_for(l.indent + 30.0);
            for (k, p) in preview.iter().enumerate() {
                let s: String = p.chars().take(cols).collect();
                let prefix = if k == 0 { "└ " } else { "  " };
                l.lines.push((
                    L::Spans(vec![
                        (prefix.into(), t.text_dim, false),
                        (
                            s,
                            if state == "error" {
                                t.error
                            } else {
                                t.text_secondary
                            },
                            false,
                        ),
                    ]),
                    1.0,
                ));
            }
            if *more > 0 {
                l.lines.push((
                    L::Spans(vec![(format!("  … +{more} lines"), t.text_dim, false)]),
                    1.0,
                ));
            }
            if *selected {
                l.bar = Some(t.border);
            }
            l.target = Some(HitTarget::Sidebar(SidebarItem::AeItem(i)));
        }
        AeBlock::Thinking {
            title,
            text,
            open,
            live,
            ..
        } => {
            l.lines.push((
                L::Spans(vec![
                    ("✻ ".into(), t.text_dim, false),
                    (title.clone(), t.text_dim, false),
                    (
                        if *open {
                            "  ⌄".into()
                        } else {
                            "  ›".into()
                        },
                        t.text_dim,
                        false,
                    ),
                ]),
                1.0,
            ));
            if *open {
                let body = if text.trim().is_empty() {
                    "Waiting for thoughts…".to_string()
                } else if *live {
                    // the newest part of a long live stream
                    let lines: Vec<&str> = text.lines().collect();
                    lines[lines.len().saturating_sub(12)..].join("\n")
                } else {
                    text.clone()
                };
                for s in wrap_plain(&body, cols_for(30.0))
                    .into_iter()
                    .take(if *live { 12 } else { 60 })
                {
                    l.lines.push((
                        L::Spans(vec![(format!("  {s}"), t.text_secondary, false)]),
                        1.0,
                    ));
                }
            }
            l.target = Some(HitTarget::Sidebar(SidebarItem::AeItem(i)));
        }
        AeBlock::Spinner {
            since,
            last_ts,
            open_tool,
            steps,
            label,
            activity,
            ..
        } => {
            let now = unix_now();
            let elapsed = (now - since).max(0.0);
            let stalled = now - last_ts >= 120.0;
            let frame =
                FRAMES[((ctx.pulse * 20.0) as usize + (elapsed * 8.0) as usize) % FRAMES.len()];
            let word = if stalled {
                if *open_tool {
                    "Waiting on a long tool call…".to_string()
                } else {
                    "No news for a while…".to_string()
                }
            } else {
                format!("{}…", GERUNDS[((elapsed / 8.0) as usize) % GERUNDS.len()])
            };
            let mut parts = vec![fmt_seconds(elapsed)];
            if *steps > 0 {
                parts.push(format!(
                    "{steps} {}",
                    if *steps == 1 { "step" } else { "steps" }
                ));
            }
            if !label.is_empty() {
                parts.push(label.clone());
            }
            l.lines.push((
                L::Spans(vec![
                    (
                        format!("{} ", if stalled { "·" } else { frame }),
                        t.border,
                        true,
                    ),
                    (word, t.border, true),
                    (format!(" ({})", parts.join(" · ")), t.text_dim, false),
                ]),
                1.0,
            ));
            if !activity.is_empty() {
                l.lines.push((
                    L::Spans(vec![(format!("  {activity}"), t.text_dim, false)]),
                    1.0,
                ));
            }
            l.target = Some(HitTarget::Sidebar(SidebarItem::AeItem(i)));
        }
        AeBlock::Question {
            head,
            text,
            options,
            answer,
            ..
        } => {
            l.lines
                .push((L::Spans(vec![(format!("? {head}"), t.warning, true)]), 1.0));
            lay_rich(text, cols_for(20.0), t.text_primary, &mut l.lines);
            match answer {
                Some(a) => l.lines.push((
                    L::Spans(vec![(format!("└ Answered: {a}"), t.text_dim, false)]),
                    1.0,
                )),
                None if options.is_empty() => l.lines.push((
                    L::Spans(vec![(
                        "Type your answer below and press Enter".into(),
                        t.text_dim,
                        false,
                    )]),
                    1.0,
                )),
                None => {
                    for (j, o) in options.iter().enumerate() {
                        l.lines.push((
                            L::Opt(
                                format!("{}  {o}", j + 1),
                                HitTarget::Sidebar(SidebarItem::AeOption(i, j)),
                            ),
                            1.35,
                        ));
                    }
                }
            }
            l.bg = Some(tint(ctx, t.warning, 0.06));
            l.border = Some(with_alpha(t.warning, 0.55));
            l.pad = 8.0;
        }
        AeBlock::Notice { text, level } => {
            let c = match level.as_str() {
                "error" => t.error,
                "warn" => t.warning,
                _ => t.text_dim,
            };
            lay_rich(&format!("· {text}"), cols_for(0.0), c, &mut l.lines);
        }
        AeBlock::Hint(text) => {
            l.lines
                .push((L::Spans(vec![(text.clone(), t.text_dim, false)]), 1.0));
        }
    }
    l
}

fn transcript(ctx: &mut Ctx, area: Rect, ae: &AetherisView, wide: bool) {
    let t = ctx.theme;
    let small = if wide { ctx.font() } else { ctx.small() };
    let lh = (small * 1.45).round();
    // Average glyph width of running text (the font is proportional): wraps near the edge.
    let cw = ctx.text_w("the quick brown fox jumps over a lazy dog, IT 0123", small) / 50.0 * 1.04;
    const GAP: f32 = 10.0;
    let laid: Vec<Laid> = ae
        .blocks
        .iter()
        .enumerate()
        .map(|(i, b)| lay_block(ctx, i, b, area.w, cw, wide))
        .collect();
    let gap_after = |i: usize| -> f32 {
        // Tool rows and thinking lines of one turn sit close together.
        match (ae.blocks.get(i), ae.blocks.get(i + 1)) {
            (
                Some(AeBlock::Tool { .. } | AeBlock::Thinking { .. }),
                Some(AeBlock::Tool { .. } | AeBlock::Thinking { .. }),
            ) => 4.0,
            _ => GAP,
        }
    };
    let total: f32 = laid.iter().map(|l| l.h(lh)).sum::<f32>()
        + (0..laid.len().saturating_sub(1))
            .map(gap_after)
            .sum::<f32>();
    let max = (total - area.h).max(0.0);
    ae.scroll_max.set(max);
    let mut spans = vec![(0.0, 0.0); laid.len()];
    let mut acc = 0.0;
    for i in (0..laid.len()).rev() {
        if i + 1 < laid.len() {
            acc += gap_after(i);
        }
        let h = laid[i].h(lh);
        spans[i] = (acc, h);
        acc += h;
    }
    *ae.block_spans.borrow_mut() = spans;
    ae.transcript_h.set(area.h);
    let offset = ae.scroll.clamp(0.0, max);
    let mut y = area.bottom() + offset;
    let visible = |ly: f32, h: f32| ly >= area.y - 0.5 && ly + h <= area.bottom() + 0.5;
    for (i, l) in laid.iter().enumerate().rev() {
        if y <= area.y {
            break;
        }
        if i + 1 < laid.len() {
            y -= gap_after(i);
        }
        let h = l.h(lh);
        y -= h;
        let r = Rect::new(area.x, y, area.w, h);
        let top = r.y.max(area.y);
        let bottom = r.bottom().min(area.bottom());
        if bottom - top < 1.0 {
            continue;
        }
        // background box (around the lines from `box_from`)
        if l.bg.is_some() || l.border.is_some() {
            let pre: f32 = l.lines[..l.box_from].iter().map(|(_, k)| k * lh).sum();
            let bx_w = l.box_w.unwrap_or(r.w);
            let bx = Rect::new(r.right() - bx_w, r.y + pre, bx_w, h - pre);
            let tail: f32 = l
                .lines
                .iter()
                .rev()
                .take_while(|(x, _)| matches!(x, L::Right(s, _) if s == "Seen"))
                .map(|(_, k)| k * lh)
                .sum();
            let bx = Rect::new(bx.x, bx.y, bx.w, bx.h - tail);
            let b_top = bx.y.max(area.y);
            let b_bot = bx.bottom().min(area.bottom());
            if b_bot > b_top {
                let shown = Rect::new(bx.x, b_top, bx.w, b_bot - b_top);
                if let Some(bg) = l.bg {
                    ctx.scene.fill(shown, bg);
                }
                if let Some(bc) = l.border {
                    ctx.scene.stroke(shown, bc, 1.0);
                }
            }
        }
        if let Some(bar) = l.bar {
            ctx.scene
                .fill(Rect::new(r.x + l.indent, top, 2.0, bottom - top), bar);
            ctx.scene.fill(
                Rect::new(r.x + l.indent, top, r.w - l.indent, bottom - top),
                with_alpha(bar, 0.06),
            );
        }
        if let Some(target) = l.target {
            ctx.hits
                .push(Rect::new(r.x, top, r.w, bottom - top), target);
        }
        let mut ly = r.y + l.pad;
        let boxed = l.bg.is_some() || l.border.is_some();
        for (k, (line, mult)) in l.lines.iter().enumerate() {
            let hh = mult * lh;
            let in_box = boxed && k >= l.box_from;
            let x = match l.box_w {
                Some(bw) if in_box => r.right() - bw + 12.0,
                _ => {
                    r.x + l.indent
                        + if in_box {
                            if l.prompt {
                                26.0
                            } else {
                                12.0
                            }
                        } else {
                            0.0
                        }
                }
            };
            let w = r.right() - x - if in_box { 12.0 } else { 0.0 };
            let ly_text = ly;
            if l.prompt && k == l.box_from + 1 && visible(ly_text, hh) {
                ctx.scene.text_bold(
                    Rect::new(r.x + 10.0, ly_text, 14.0, lh),
                    small,
                    t.border,
                    Align::Left,
                    "›",
                );
            }
            if visible(ly_text, hh) {
                match line {
                    L::Rich(rl, color) => {
                        draw_rich_line(
                            ctx,
                            rl,
                            x + if matches!(ae.blocks[i], AeBlock::Said { .. }) {
                                16.0
                            } else {
                                0.0
                            },
                            ly_text,
                            w,
                            cw,
                            lh,
                            small,
                            *color,
                        );
                    }
                    L::Spans(sp) => {
                        let spans = fit_spans(ctx, sp, w, small);
                        ctx.scene
                            .spans(Rect::new(x, ly_text, w + cw, lh), small, lh, spans);
                    }
                    L::Right(s, c) => {
                        let s = ctx.fit_text(s, w, ctx.small());
                        ctx.scene.text_aligned(
                            Rect::new(x, ly_text + (lh - ctx.line()) / 2.0, w, ctx.line()),
                            ctx.small(),
                            *c,
                            Align::Right,
                            s,
                        );
                    }
                    L::Gap => {}
                    L::Opt(label, target) => {
                        let ow = (ctx.text_w(label, small) + 24.0).min(w);
                        ctx.chip_sized(
                            Rect::new(x, ly_text + 2.0, ow, lh * 1.2),
                            label,
                            false,
                            *target,
                            small,
                        );
                    }
                }
            }
            ly += hh;
        }
        // keep the user's box padding: shift handled by ly_text
        let _ = t;
    }
    if ae.blocks.is_empty() {
        ctx.scene.text_aligned(
            Rect::new(area.x, area.y + area.h * 0.4, area.w, lh),
            small,
            t.text_dim,
            Align::Center,
            "No messages loaded in this thread yet. Write below to start.",
        );
    }
    if offset > 0.5 {
        let r = Rect::new(area.x, area.bottom() - lh, area.w, lh);
        ctx.scene.fill(r, with_alpha(t.panel_bg, 0.85));
        ctx.scene.text_aligned(
            r,
            ctx.small(),
            t.text_dim,
            Align::Center,
            "▼ newer below (scroll, or End)",
        );
    }
}

/// The `scroll` that centres transcript block `i` (from the last layout), when it was laid out.
pub fn scroll_to_block(ae: &AetherisView, i: usize) -> Option<f32> {
    let (below, h) = *ae.block_spans.borrow().get(i)?;
    let view = ae.transcript_h.get();
    Some((below + h / 2.0 - view / 2.0).clamp(0.0, ae.scroll_max.get().max(0.0)))
}

/// Cut a line of spans to `w` with an ellipsis.
fn fit_spans(ctx: &Ctx, sp: &[(String, Color, bool)], w: f32, size: f32) -> Vec<TextSpan> {
    let mut out = Vec::new();
    let mut used = 0.0;
    for (text, color, bold) in sp {
        let tw = ctx.text_w(text, size);
        if used + tw <= w {
            out.push(TextSpan {
                text: text.clone(),
                color: *color,
                bold: *bold,
                italic: false,
            });
            used += tw;
        } else {
            let rest = ctx.fit_text(text, (w - used).max(0.0), size);
            if !rest.is_empty() {
                out.push(TextSpan {
                    text: rest,
                    color: *color,
                    bold: *bold,
                    italic: false,
                });
            }
            break;
        }
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn draw_rich_line(
    ctx: &mut Ctx,
    line: &rich::Line,
    x: f32,
    y: f32,
    width: f32,
    cw: f32,
    lh: f32,
    size: f32,
    color: Color,
) {
    let t = ctx.theme;
    if line.runs.is_empty() {
        return;
    }
    let spans = line
        .runs
        .iter()
        .map(|(text, style)| {
            let (c, bold, italic) = match style {
                rich::Style::Normal => (color, false, false),
                rich::Style::Bold => (color, true, false),
                rich::Style::Italic => (color, false, true),
                rich::Style::Code => (t.accent, false, false),
                rich::Style::Link => (t.accent, false, false),
                rich::Style::Quote => (t.text_secondary, false, true),
            };
            TextSpan {
                text: text.clone(),
                color: c,
                bold,
                italic,
            }
        })
        .collect();
    let ix = line.indent as f32 * cw;
    ctx.scene
        .spans(Rect::new(x + ix, y, width - ix + cw, lh), size, lh, spans);
}

// ---------------------------------------------------------------------------------------------
// Inspector
// ---------------------------------------------------------------------------------------------

fn inspector(ctx: &mut Ctx, area: Rect, ae: &AetherisView) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let head_h = (line * 1.9).round();
    ctx.hits.push(area, hit(AeHit::InspectorArea));
    // tabs
    let tabs = ["THREAD", "TOOL CALL"];
    let mut x = area.x + 14.0;
    for (i, name) in tabs.iter().enumerate() {
        let on = (i == 1) == ae.inspector.tool_tab;
        let enabled = i == 0 || ae.inspector.tool.is_some();
        let w = ctx.text_w(name, small) + 22.0;
        let r = Rect::new(x, area.y, w, head_h);
        ctx.scene.text_bold(
            Rect::new(r.x, r.y + (head_h - line) / 2.0, r.w, line),
            (small * 0.92).round(),
            if on {
                t.text_primary
            } else if enabled {
                t.text_secondary
            } else {
                t.text_dim
            },
            Align::Center,
            name.to_string(),
        );
        if on {
            ctx.scene
                .fill(Rect::new(r.x, r.bottom() - 2.0, r.w, 2.0), t.border);
        }
        if enabled {
            ctx.hits.push(r, hit(AeHit::InspectorTab(i as u8)));
        }
        x += w + 4.0;
    }
    let close = Rect::new(
        area.right() - 30.0,
        area.y + (head_h - line) / 2.0,
        24.0,
        line,
    );
    ctx.scene
        .text_aligned(close, ctx.font(), t.text_dim, Align::Center, "»");
    ctx.hits.push(close, hit(AeHit::InspectorToggle));
    ctx.scene
        .hline(area.x, area.y + head_h, area.w, with_alpha(t.border, 0.22));
    let body = Rect::new(
        area.x + 16.0,
        area.y + head_h + 12.0,
        area.w - 32.0,
        area.h - head_h - 20.0,
    );
    if ae.inspector.tool_tab {
        if let Some(tool) = &ae.inspector.tool {
            tool_detail(ctx, body, tool);
            return;
        }
    }
    thread_detail(ctx, body, ae);
}

fn section_head(ctx: &mut Ctx, area: Rect, y: &mut f32, text: &str) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.scene
        .hline(area.x, *y, area.w, with_alpha(t.border, 0.18));
    *y += 8.0;
    ctx.scene.text_bold(
        Rect::new(area.x, *y, area.w, line),
        (ctx.small() * 0.92).round(),
        t.text_dim,
        Align::Left,
        text.to_ascii_uppercase(),
    );
    *y += line + 4.0;
}

fn thread_detail(ctx: &mut Ctx, area: Rect, ae: &AetherisView) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let lh = (small * 1.5).round();
    let mut y = area.y;
    let Some(th) = ae.threads.iter().find(|x| x.id == ae.thread) else {
        return;
    };
    dot(
        ctx,
        area.x,
        y + 2.0,
        line,
        if th.is_main() { "main" } else { &th.state },
    );
    let title = ctx.fit_text(&th.title, area.w - 120.0, ctx.font());
    ctx.scene.text_bold(
        Rect::new(area.x + 14.0, y + 2.0, area.w - 14.0, line),
        (ctx.font() * 1.05).round(),
        t.text_primary,
        Align::Left,
        title,
    );
    if !th.state.is_empty() && th.state != "none" {
        ctx.scene.text_aligned(
            Rect::new(area.x, y + 2.0, area.w, line),
            small,
            state_color(ctx, &th.state),
            Align::Right,
            th.state_word.clone(),
        );
    }
    y += line * 1.8;
    let bottom = area.bottom();
    let row = |ctx: &mut Ctx, y: &mut f32, k: &str, v: &str, c: Color| {
        if *y + lh > bottom {
            return;
        }
        let kw = 76.0;
        ctx.label_small(Rect::new(area.x, *y, kw, lh), k, t.text_dim);
        let v = ctx.fit_text(v, area.w - kw, small);
        ctx.label_small(Rect::new(area.x + kw, *y, area.w - kw, lh), &v, c);
        *y += lh;
    };
    if th.kind == "project" {
        for (k, v) in &th.facts {
            row(ctx, &mut y, k, v, t.text_secondary);
        }
        y += 8.0;
        // controls
        let mut controls: Vec<(u8, &str)> = Vec::new();
        if th.archived {
            controls.push((4, "Restore"));
        } else {
            if th.state == "running" {
                controls.push((0, "Interrupt  Esc"));
            }
            if th.paused {
                controls.push((2, "Resume"));
            } else {
                controls.push((1, "Pause"));
            }
            controls.push((3, "Archive"));
        }
        let mut x = area.x;
        let bh = (line * 1.3).round();
        for (i, label) in controls {
            let w = ctx.text_w(label, small) + 20.0;
            if x + w > area.right() {
                x = area.x;
                y += bh + 6.0;
            }
            let r = Rect::new(x, y, w, bh);
            let danger = AE_CONTROLS[i as usize] == "stop";
            ctx.scene.panel(
                r,
                tint(ctx, if danger { t.error } else { t.border }, 0.06),
                with_alpha(if danger { t.error } else { t.border }, 0.6),
                1.0,
                0.0,
            );
            ctx.scene.text_aligned(
                Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w, line),
                small,
                if danger { t.error } else { t.text_primary },
                Align::Center,
                label,
            );
            ctx.hits.push(r, hit(AeHit::Control(i)));
            x += w + 6.0;
        }
        y += bh + 14.0;
        if !th.archived {
            agent_stop(ctx, area, &mut y, th);
        }
    } else if th.is_main() {
        if let Some(c) = &ae.control {
            owner_panel(ctx, area, &mut y, c);
        }
        section_head(ctx, area, &mut y, "Workers");
        // As the website lists them: by status (working first), each with its tag.
        let mut order: Vec<usize> = (0..ae.threads.len())
            .filter(|i| ae.threads[*i].kind == "project" && !ae.threads[*i].archived)
            .collect();
        order.sort_by_key(|i| tag_rank(&ae.threads[*i].tag_kind));
        for i in order {
            let w = &ae.threads[i];
            if y + lh > bottom - line * 8.0 {
                break;
            }
            let r = Rect::new(area.x, y, area.w, lh);
            if !w.tag.is_empty() {
                let size = (small * 0.9).round();
                let tw = (ctx.text_w(&w.tag.to_uppercase(), size) + 30.0).min(area.w * 0.6);
                let name = ctx.fit_text(&w.title, area.w - tw - 8.0, small);
                ctx.label_small(
                    Rect::new(area.x, y, area.w - tw - 8.0, lh),
                    &name,
                    t.text_secondary,
                );
                status_tag(ctx, area.right() - tw, y + (lh - line) / 2.0, line, w, tw);
                ctx.hits.push(r, hit(AeHit::Worker(i)));
                y += lh.max(line + 4.0);
                continue;
            }
            dot(ctx, area.x, y + (lh - line) / 2.0, line, &w.state);
            let name = ctx.fit_text(&w.title, area.w * 0.6, small);
            ctx.label_small(
                Rect::new(area.x + 14.0, y, area.w * 0.65, lh),
                &name,
                t.text_secondary,
            );
            let word = if w.state.is_empty() || w.state == "none" {
                "no worker".to_string()
            } else {
                w.state_word.clone()
            };
            ctx.scene
                .text_aligned(r, small, t.text_dim, Align::Right, word);
            ctx.hits.push(r, hit(AeHit::Worker(i)));
            y += lh;
        }
        y += 10.0;
    }
    section_head(
        ctx,
        area,
        &mut y,
        &format!("Open questions · {}", ae.inspector.questions.len()),
    );
    if ae.inspector.questions.is_empty() {
        ctx.label_small(Rect::new(area.x, y, area.w, lh), "None open.", t.text_dim);
        y += lh;
    }
    for (qi, (_, text, options)) in ae.inspector.questions.iter().enumerate() {
        if y + lh * 2.0 > bottom {
            break;
        }
        let lines = wrap_plain(text, ((area.w) / ctx.text_w("M", small)).max(10.0) as usize);
        for l in lines.iter().take(3) {
            ctx.label_small(Rect::new(area.x, y, area.w, lh), l, t.text_primary);
            y += lh;
        }
        let mut x = area.x;
        for (j, o) in options.iter().enumerate() {
            let label = format!("{} {o}", j + 1);
            let w = (ctx.text_w(&label, small) + 16.0).min(area.w);
            if x + w > area.right() {
                x = area.x;
                y += lh * 1.3;
            }
            ctx.chip_sized(
                Rect::new(x, y, w, lh * 1.15),
                &label,
                false,
                hit(AeHit::InspectorOption(qi, j)),
                small,
            );
            x += w + 6.0;
        }
        y += lh * 1.6;
    }
    y += 6.0;
    section_head(
        ctx,
        area,
        &mut y,
        &format!("Images · {}", ae.inspector.images.len()),
    );
    if ae.inspector.images.is_empty() {
        ctx.label_small(
            Rect::new(area.x, y, area.w, lh),
            "No images in this thread yet.",
            t.text_dim,
        );
        y += lh;
    }
    for img in ae.inspector.images.iter().take(6) {
        if y + lh > bottom {
            break;
        }
        let s = ctx.fit_text(&format!("▣ {img}"), area.w, small);
        ctx.label_small(Rect::new(area.x, y, area.w, lh), &s, t.text_secondary);
        y += lh;
    }
    y += 12.0;
    if y + lh * 2.0 < bottom {
        ctx.scene.paragraph(
            Rect::new(area.x, y, area.w, lh * 2.2),
            small,
            t.text_dim,
            "Click any ● tool line in the transcript to see its full input and output here.",
        );
    }
}

fn tool_detail(ctx: &mut Ctx, area: Rect, tool: &crate::state::AeToolDetail) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let lh = (small * 1.4).round();
    let cw = ctx.text_w("M", small);
    let cols = ((area.w - 16.0) / cw).floor().max(10.0) as usize;
    let mut y = area.y;
    let c = match tool.state.as_str() {
        "error" => t.error,
        "running" => t.border,
        _ => t.text_primary,
    };
    ctx.scene.text_bold(
        Rect::new(area.x, y, area.w, line),
        ctx.font(),
        c,
        Align::Left,
        tool.name.clone(),
    );
    y += line * 1.5;
    for (k, v) in &tool.facts {
        ctx.label_small(Rect::new(area.x, y, 76.0, lh), k, t.text_dim);
        let v = ctx.fit_text(v, area.w - 76.0, small);
        ctx.label_small(
            Rect::new(area.x + 76.0, y, area.w - 76.0, lh),
            &v,
            t.text_secondary,
        );
        y += lh;
    }
    y += 8.0;
    let bh = (line * 1.2).round();
    let copy = Rect::new(area.x, y, 70.0, bh);
    ctx.chip_sized(copy, "Copy", false, hit(AeHit::CopyOutput), small);
    let show = Rect::new(area.x + 78.0, y, 150.0, bh);
    ctx.chip_sized(
        show,
        "Show in transcript",
        false,
        hit(AeHit::ShowInTranscript),
        small,
    );
    y += bh + 10.0;
    let boxed =
        |ctx: &mut Ctx, y: &mut f32, title: &str, text: &str, color: Color, max_frac: f32| {
            ctx.scene.text_bold(
                Rect::new(area.x, *y, area.w, line),
                (small * 0.92).round(),
                t.text_dim,
                Align::Left,
                title.to_string(),
            );
            *y += line;
            let lines = wrap_plain(if text.is_empty() { "(no output)" } else { text }, cols);
            let room = (((area.bottom() - *y) * max_frac) / lh).floor().max(1.0) as usize;
            let shown = lines.len().min(room);
            let h = shown as f32 * lh + 12.0;
            let r = Rect::new(area.x, *y, area.w, h);
            ctx.scene.fill(r, with_alpha(t.background, 0.7));
            ctx.scene.stroke(r, with_alpha(t.border, 0.3), 1.0);
            for (k, l) in lines.iter().take(shown).enumerate() {
                ctx.label_small(
                    Rect::new(r.x + 8.0, r.y + 6.0 + k as f32 * lh, r.w - 16.0, lh),
                    l,
                    color,
                );
            }
            *y += h + 4.0;
            if lines.len() > shown {
                ctx.label_small(
                    Rect::new(area.x, *y, area.w, lh),
                    &format!("… {} more lines (Copy for all)", lines.len() - shown),
                    t.text_dim,
                );
                *y += lh;
            }
            *y += 8.0;
        };
    boxed(ctx, &mut y, "INPUT", &tool.input, t.text_secondary, 0.3);
    let title = if tool.is_error { "ERROR" } else { "OUTPUT" };
    boxed(
        ctx,
        &mut y,
        title,
        &tool.output,
        if tool.is_error {
            t.error
        } else {
            t.text_primary
        },
        1.0,
    );
}

// ---------------------------------------------------------------------------------------------
// Status bar
// ---------------------------------------------------------------------------------------------

fn status_bar(ctx: &mut Ctx, area: Rect, ae: &AetherisView) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let y = area.y + (area.h - line) / 2.0;
    let mut x = area.x + 12.0;
    let put = |ctx: &mut Ctx, x: &mut f32, text: &str, c: Color, dotc: Option<Color>| {
        if let Some(d) = dotc {
            ctx.scene
                .fill(Rect::new(*x, y + (line - 6.0) / 2.0, 6.0, 6.0), d);
            *x += 10.0;
        }
        let w = ctx.text_w(text, small);
        ctx.scene.text_aligned(
            Rect::new(*x, y, w + 4.0, line),
            small,
            c,
            Align::Left,
            text.to_string(),
        );
        *x += w + 14.0;
    };
    put(
        ctx,
        &mut x,
        if ae.connected { "live" } else { "reconnecting" },
        t.text_secondary,
        Some(if ae.connected { t.border } else { t.warning }),
    );
    let name = if ae.instance_name.is_empty() {
        "Aetheris"
    } else {
        &ae.instance_name
    };
    put(ctx, &mut x, name, t.text_primary, None);
    put(ctx, &mut x, "│", t.text_dim, None);
    let (r, b, i, o, q) = ae.counts;
    if !ae.status_counts.is_empty() {
        // The web app's groups: "10 working · 5 between turns · 8 blocked · 3 alert".
        for (word, n, tone) in &ae.status_counts {
            put(
                ctx,
                &mut x,
                &format!("{n} {word}"),
                t.text_secondary,
                Some(tone_colors(tone).0),
            );
        }
    } else {
        put(
            ctx,
            &mut x,
            &format!("{r} running"),
            t.text_secondary,
            Some(state_color(ctx, "running")),
        );
        put(
            ctx,
            &mut x,
            &format!("{b} background"),
            t.text_secondary,
            Some(state_color(ctx, "background")),
        );
        put(
            ctx,
            &mut x,
            &format!("{i} idle"),
            t.text_secondary,
            Some(state_color(ctx, "idle")),
        );
        if o > 0 {
            put(ctx, &mut x, &format!("{o} other"), t.text_dim, None);
        }
    }
    put(ctx, &mut x, "│", t.text_dim, None);
    put(
        ctx,
        &mut x,
        &format!("{q} {}", if q == 1 { "question" } else { "questions" }),
        if q > 0 { t.warning } else { t.text_secondary },
        None,
    );
    put(ctx, &mut x, "│", t.text_dim, None);
    put(
        ctx,
        &mut x,
        &format!(
            "last event {}",
            if ae.last_event.is_empty() {
                "–"
            } else {
                &ae.last_event
            }
        ),
        t.text_dim,
        None,
    );
    if let Some((msg, err)) = &ae.toast {
        put(
            ctx,
            &mut x,
            msg,
            if *err { t.error } else { t.border },
            None,
        );
    }
    // usage on the right
    if let Some(u) = &ae.usage {
        let label = &u.label;
        let lw = ctx.text_w(label, small);
        let bar_w = 64.0;
        let total = lw + bar_w + 30.0;
        let rx = area.right() - 12.0 - total;
        let r = Rect::new(rx, area.y, total, area.h);
        ctx.scene
            .fill(Rect::new(rx, y + (line - 6.0) / 2.0, 6.0, 6.0), t.border);
        let br = Rect::new(rx + 12.0, y + line / 2.0 - 2.0, bar_w, 4.0);
        ctx.scene.fill(br, with_alpha(t.text_secondary, 0.2));
        ctx.scene.fill(
            Rect::new(br.x, br.y, bar_w * u.used.clamp(0.0, 1.0), 4.0),
            if u.used > 0.9 { t.error } else { t.border },
        );
        ctx.scene.fill(
            Rect::new(br.x + bar_w * u.pace.clamp(0.0, 1.0), br.y - 3.0, 1.5, 10.0),
            t.text_primary,
        );
        ctx.scene.text_aligned(
            Rect::new(br.right() + 10.0, y, lw + 4.0, line),
            small,
            t.text_secondary,
            Align::Left,
            label.clone(),
        );
        ctx.hits.push(r, hit(AeHit::Usage));
    }
}

/// The usage panel (over the corner), when open.
pub fn usage_panel(ctx: &mut Ctx, anchor: Rect, ae: &AetherisView) {
    let Some(u) = &ae.usage else { return };
    if !ae.usage_open {
        return;
    }
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let lh = (small * 1.5).round();
    let w = (anchor.w * 0.9).min(380.0);
    let h = lh * (u.lines.len() as f32 + 2.5) + 16.0;
    let r = Rect::new(anchor.right() - w - 8.0, anchor.bottom() - h - 8.0, w, h);
    ctx.scene.panel(r, t.panel_bg, t.border, 1.0, 0.4);
    ctx.hits.push(r, HitTarget::OverlayPanel);
    ctx.scene.text_bold(
        Rect::new(r.x + 12.0, r.y + 8.0, r.w - 24.0, line),
        small,
        t.text_primary,
        Align::Left,
        "WEEKLY USAGE",
    );
    let close = Rect::new(r.right() - 28.0, r.y + 6.0, 22.0, line);
    ctx.scene
        .text_aligned(close, ctx.font(), t.text_dim, Align::Center, "×");
    ctx.hits.push(close, hit(AeHit::Usage));
    let mut y = r.y + 8.0 + lh * 1.3;
    let br = Rect::new(r.x + 12.0, y, r.w - 24.0, 6.0);
    ctx.scene.fill(br, with_alpha(t.text_secondary, 0.2));
    ctx.scene.fill(
        Rect::new(br.x, br.y, br.w * u.used.clamp(0.0, 1.0), 6.0),
        t.border,
    );
    ctx.scene.fill(
        Rect::new(br.x + br.w * u.pace.clamp(0.0, 1.0), br.y - 3.0, 2.0, 12.0),
        t.text_primary,
    );
    y += lh;
    for l in &u.lines {
        let s = ctx.fit_text(l, r.w - 24.0, small);
        ctx.label_small(
            Rect::new(r.x + 12.0, y, r.w - 24.0, lh),
            &s,
            t.text_secondary,
        );
        y += lh;
    }
}

// ---------------------------------------------------------------------------------------------
// Settings
// ---------------------------------------------------------------------------------------------

fn settings_screen(ctx: &mut Ctx, body: Rect, ae: &AetherisView, narrow: bool) {
    let t = ctx.theme;
    let line = ctx.line();
    let head_h = (line * 2.6).round();
    let mut x = body.x;
    if narrow {
        let back = Rect::new(body.x, body.y, 80.0, line * 1.3);
        ctx.label_small(
            Rect::new(back.x + 2.0, back.y, back.w, line),
            "‹ CHAT",
            t.text_secondary,
        );
        ctx.hits.push(back, hit(AeHit::Settings));
        x = body.x + 2.0;
    }
    let ty = body.y + if narrow { line * 1.3 } else { 0.0 };
    ctx.label_small(Rect::new(x, ty, body.w, line), "AETHERIS", t.text_dim);
    ctx.scene.text_bold(
        Rect::new(x, ty + line, body.w, line * 1.3),
        (ctx.font() * 1.35).round(),
        t.text_primary,
        Align::Left,
        "Settings",
    );
    let top = ty + head_h;
    let forms = &ae.settings;
    // tabs: a wrapped row of chips (the website's sections)
    let small = ctx.small();
    let chip_h = (line * 1.15).round();
    let mut cx = body.x;
    let mut cy = top;
    for (i, name) in forms.tabs.iter().enumerate() {
        let w = ctx.text_w(&name.to_ascii_uppercase(), small) + 18.0;
        if cx + w > body.right() && cx > body.x {
            cx = body.x;
            cy += chip_h + 4.0;
        }
        ctx.chip_sized(
            Rect::new(cx, cy, w, chip_h),
            &name.to_ascii_uppercase(),
            i == forms.active,
            HitTarget::OverlayItem(super::form_view::HIT_TAB_BASE + i as u32),
            small,
        );
        cx += w + 4.0;
    }
    let form_top = cy + chip_h + 12.0;
    let status_h = if forms.status.is_some() {
        line * 1.4
    } else {
        0.0
    };
    let area = Rect::new(
        body.x,
        form_top,
        body.w,
        body.bottom() - form_top - status_h,
    );
    super::form_view::draw_form(ctx, area, forms);
    if let Some(status) = &forms.status {
        let r = Rect::new(body.x, body.bottom() - line * 1.2, body.w, line * 1.2);
        ctx.scene.fill(r, with_alpha(t.border, 0.1));
        let s = ctx.fit_text(status, r.w - 16.0, small);
        ctx.label_small(
            Rect::new(r.x + 8.0, r.y + (r.h - line) / 2.0, r.w - 16.0, line),
            &s,
            t.text_secondary,
        );
    }
}

// ---------------------------------------------------------------------------------------------
// Owner controls (the web app's Controls.tsx)
// ---------------------------------------------------------------------------------------------

const STOP_HINT: &str =
    "Kills the current turn. Agents keep running; your next message starts it fresh.";

/// A bordered control button; danger ones in the error colour, disabled ones dim and not
/// clickable.
fn ctl_button(ctx: &mut Ctx, r: Rect, label: &str, danger: bool, enabled: bool, h: AeHit) {
    let t = ctx.theme;
    let line = ctx.line();
    let base = if danger { t.error } else { t.border };
    let a = if enabled { 0.6 } else { 0.25 };
    ctx.scene
        .panel(r, tint(ctx, base, 0.06), with_alpha(base, a), 1.0, 0.0);
    let fg = match (enabled, danger) {
        (false, _) => t.text_dim,
        (true, true) => t.error,
        (true, false) => t.text_primary,
    };
    ctx.scene.text_aligned(
        Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w, line),
        ctx.small(),
        fg,
        Align::Center,
        label,
    );
    if enabled {
        ctx.hits.push(r, hit(h));
    }
}

fn btn_w(ctx: &Ctx, label: &str) -> f32 {
    ctx.text_w(label, ctx.small()) + 20.0
}

/// "Stop all agents (3)".
fn stop_all_label(c: &AeControl) -> String {
    if c.working.as_deref() == Some("stop-agents") {
        "Stopping…".into()
    } else if c.live > 0 {
        format!("Stop all agents ({})", c.live)
    } else {
        "Stop all agents".into()
    }
}

fn stop_label(c: &AeControl) -> &'static str {
    if c.working.as_deref() == Some("hold:stop") {
        "Stopping…"
    } else {
        "Stop Aetheris"
    }
}

/// The inspector's Aetheris section (main's Thread tab): its state, Stop Aetheris, Resume while
/// on hold, Stop all agents.
fn owner_panel(ctx: &mut Ctx, area: Rect, y: &mut f32, c: &AeControl) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let lh = (small * 1.5).round();
    let head_y = *y + 8.0;
    section_head(ctx, area, y, "Controls");
    let (word, color) = if c.held {
        ("on hold", t.warning)
    } else if c.busy {
        ("working", state_color(ctx, "running"))
    } else {
        ("idle", t.text_dim)
    };
    ctx.scene.text_aligned(
        Rect::new(area.x, head_y, area.w, line),
        small,
        color,
        Align::Right,
        word,
    );
    let kw = 76.0;
    let kv = |ctx: &mut Ctx, y: &mut f32, k: &str, v: String| {
        ctx.label_small(Rect::new(area.x, *y, kw, lh), k, t.text_dim);
        let v = ctx.fit_text(&v, area.w - kw, small);
        ctx.label_small(
            Rect::new(area.x + kw, *y, area.w - kw, lh),
            &v,
            t.text_secondary,
        );
        *y += lh;
    };
    if c.busy && !c.activity.is_empty() {
        kv(ctx, y, "Doing", c.activity.clone());
    }
    if c.held {
        let mut v = if c.hold_reason.trim().is_empty() {
            "on".to_string()
        } else {
            c.hold_reason.trim().to_string()
        };
        if !c.hold_by.is_empty() {
            v.push_str(&format!(" · by {}", c.hold_by));
        }
        kv(ctx, y, "Hold", v);
    }
    let mut agents = format!("{} running", c.live);
    if c.cap > 0 {
        agents.push_str(&format!(" · cap {}", c.cap));
    }
    kv(ctx, y, "Agents", agents);
    if let Some(w) = &c.waiting {
        kv(ctx, y, "Waiting", w.clone());
    }
    *y += 6.0;
    let bh = (line * 1.3).round();
    let idle = c.working.is_none();
    let act = |ctx: &mut Ctx, y: &mut f32, label: &str, danger, enabled, h, hint: &str| {
        let r = Rect::new(area.x, *y, btn_w(ctx, label).min(area.w), bh);
        ctl_button(ctx, r, label, danger, enabled, h);
        *y += bh + 3.0;
        let hint = ctx.fit_text(hint, area.w, small);
        ctx.label_small(Rect::new(area.x, *y, area.w, lh), &hint, t.text_dim);
        *y += lh + 6.0;
    };
    act(
        ctx,
        y,
        stop_label(c),
        true,
        idle,
        AeHit::StopAetheris,
        STOP_HINT,
    );
    if c.held {
        act(
            ctx,
            y,
            "Resume",
            false,
            idle,
            AeHit::ResumeAetheris,
            "Clear the hold now instead of on your next message.",
        );
    }
    act(
        ctx,
        y,
        &stop_all_label(c),
        true,
        idle && c.live > 0,
        AeHit::StopAllAgents,
        if c.live > 0 {
            "Ends every running agent. Asks first."
        } else {
            "No agent is running."
        },
    );
    *y += 4.0;
}

/// A project's worker has a live process (the web's `stoppable`: running, background or idle).
fn agent_live(th: &AeThreadView) -> bool {
    th.has_worker && matches!(th.state.as_str(), "running" | "background" | "idle")
}

/// The inspector's "Agent" section for a project thread (the web's `AgentStop`): its live state
/// and "Stop agent", a hard kill of its process tree (asks first).
fn agent_stop(ctx: &mut Ctx, area: Rect, y: &mut f32, th: &AeThreadView) {
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let lh = (small * 1.5).round();
    let live = agent_live(th);
    let head_y = *y + 8.0;
    section_head(ctx, area, y, "Agent");
    let (word, color) = if th.has_worker && !th.state_word.is_empty() {
        let c = if live {
            state_color(ctx, &th.state)
        } else {
            t.text_dim
        };
        (th.state_word.as_str(), c)
    } else {
        ("not running", t.text_dim)
    };
    ctx.scene.text_aligned(
        Rect::new(area.x, head_y, area.w, line),
        small,
        color,
        Align::Right,
        word,
    );
    let bh = (line * 1.3).round();
    let label = "Stop agent";
    let r = Rect::new(area.x, *y, btn_w(ctx, label).min(area.w), bh);
    ctl_button(ctx, r, label, true, live, AeHit::Control(5));
    *y += bh + 3.0;
    let hint = if live {
        "Kills its process tree now. A new message resumes it."
    } else {
        "Nothing to stop: a message here starts it."
    };
    let hint = ctx.fit_text(hint, area.w, small);
    ctx.label_small(Rect::new(area.x, *y, area.w, lh), &hint, t.text_dim);
    *y += lh + 10.0;
}

/// The phone layout's "Stop Aetheris" and "Stop all agents (N)" at the top of the thread list,
/// and the hold line. Returns the bottom.
fn owner_bar(ctx: &mut Ctx, body: Rect, top: f32, ae: &AetherisView) -> f32 {
    let Some(c) = &ae.control else {
        return top;
    };
    let t = ctx.theme;
    let line = ctx.line();
    let bh = (line * 1.3).round();
    let idle = c.working.is_none();
    let mut x = body.x;
    let mut y = top;
    for (label, enabled, h) in [
        (stop_label(c).to_string(), idle, AeHit::StopAetheris),
        (stop_all_label(c), idle && c.live > 0, AeHit::StopAllAgents),
    ] {
        let w = btn_w(ctx, &label).min(body.w);
        if x > body.x && x + w > body.right() {
            x = body.x;
            y += bh + 4.0;
        }
        ctl_button(ctx, Rect::new(x, y, w, bh), &label, true, enabled, h);
        x += w + 6.0;
    }
    y += bh;
    if c.held {
        y += 4.0;
        y = hold_line(ctx, Rect::new(body.x, y, body.w, bh), c, t.warning);
    }
    y
}

/// "Aetheris is on hold — <reason> · by X  [Resume]" in `r`; returns its bottom.
fn hold_line(ctx: &mut Ctx, r: Rect, c: &AeControl, color: Color) -> f32 {
    let line = ctx.line();
    let mut text = c.hold_text.clone();
    if !c.hold_by.is_empty() {
        text.push_str(&format!(" · by {}", c.hold_by));
    }
    let bw = btn_w(ctx, "Resume");
    ctl_button(
        ctx,
        Rect::new(r.right() - bw, r.y, bw, r.h),
        "Resume",
        false,
        c.working.is_none(),
        AeHit::ResumeAetheris,
    );
    let text = ctx.fit_text(&format!("■ {text}"), r.w - bw - 8.0, ctx.small());
    ctx.label_small(
        Rect::new(r.x, r.y + (r.h - line) / 2.0, r.w - bw - 8.0, line),
        &text,
        color,
    );
    r.bottom()
}

/// Above the main conversation's composer: "N messages waiting · Read now" (the web's
/// `InboxBar`). Returns the new top of the composer area.
fn inbox_bars(ctx: &mut Ctx, body: Rect, top: f32, ae: &AetherisView) -> f32 {
    let Some(c) = ae.control.as_ref().filter(|_| ae.thread == "main") else {
        return top;
    };
    let t = ctx.theme;
    let line = ctx.line();
    let bh = (line * 1.3).round();
    let mut y = top;
    if let Some(waiting) = c.waiting.clone() {
        y -= bh + 6.0;
        let label = if c.working.as_deref() == Some("read-now") {
            "Reading…"
        } else {
            "Read now"
        };
        let bw = btn_w(ctx, label);
        ctl_button(
            ctx,
            Rect::new(body.right() - bw, y, bw, bh),
            label,
            false,
            c.working.is_none(),
            AeHit::ReadNow,
        );
        let text = if c.busy {
            format!("{waiting} · Aetheris is busy")
        } else {
            waiting
        };
        let text = ctx.fit_text(&text, body.w - bw - 8.0, ctx.small());
        ctx.label_small(
            Rect::new(body.x, y + (bh - line) / 2.0, body.w - bw - 8.0, line),
            &text,
            t.accent,
        );
    }
    y
}

/// At the top of the main conversation while Aetheris is on hold: "Aetheris is on hold — …"
/// with Resume (the web's `HoldBanner`). Returns what is left of `body` under it.
fn hold_banner(ctx: &mut Ctx, body: Rect, ae: &AetherisView) -> Rect {
    let Some(c) = ae
        .control
        .as_ref()
        .filter(|c| c.held && ae.thread == "main")
    else {
        return body;
    };
    let bh = (ctx.line() * 1.3).round();
    let warning = ctx.theme.warning;
    let bottom = hold_line(ctx, Rect::new(body.x, body.y, body.w, bh), c, warning) + 6.0;
    Rect::new(body.x, bottom, body.w, (body.bottom() - bottom).max(0.0))
}

/// The confirmation before "Stop all agents" or a project's "Stop", centred over `area`; it
/// takes every click until answered (Escape or Cancel closes it).
fn confirm_card(ctx: &mut Ctx, area: Rect, ae: &AetherisView) {
    let Some(confirm) = &ae.confirm else {
        return;
    };
    let t = ctx.theme;
    let line = ctx.line();
    let small = ctx.small();
    let lh = (small * 1.5).round();
    let (title, list, yes) = (&confirm.title, &confirm.list, confirm.yes.as_str());
    let w = area.w.clamp(200.0, 460.0);
    let cols = ((w - 32.0) / ctx.text_w("M", small)).max(10.0) as usize;
    let lines = wrap_plain(&confirm.body, cols);
    let shown = list.len().min(8);
    let bh = (line * 1.3).round();
    let h = 16.0 + line * 1.4 + lines.len() as f32 * lh + shown as f32 * lh + 14.0 + bh + 16.0;
    let card = Rect::new(
        area.x + (area.w - w) / 2.0,
        area.y + (area.h - h).max(0.0) / 3.0,
        w,
        h,
    )
    .round();
    // Everything under the card ignores clicks while it is open.
    ctx.hits.push(area, HitTarget::OverlayPanel);
    ctx.scene.fill(area, with_alpha(t.background, 0.55));
    ctx.scene.panel(
        card,
        tint(ctx, t.error, 0.08),
        with_alpha(t.error, 0.8),
        1.0,
        0.0,
    );
    let x = card.x + 16.0;
    let iw = card.w - 32.0;
    let mut y = card.y + 16.0;
    ctx.scene.text_bold(
        Rect::new(x, y, iw, line),
        ctx.font(),
        t.text_primary,
        Align::Left,
        ctx.fit_text(title, iw, ctx.font()),
    );
    y += line * 1.4;
    for l in &lines {
        ctx.label_small(Rect::new(x, y, iw, lh), l, t.text_secondary);
        y += lh;
    }
    for n in list.iter().take(shown) {
        let n = ctx.fit_text(&format!("· {n}"), iw, small);
        ctx.label_small(Rect::new(x, y, iw, lh), &n, t.text_primary);
        y += lh;
    }
    y += 14.0;
    let busy = ae.control.as_ref().is_some_and(|c| c.working.is_some());
    let yes_label = if busy { "Working…" } else { yes };
    let yw = btn_w(ctx, yes_label);
    let cw = btn_w(ctx, "Cancel");
    let yr = Rect::new(card.right() - 16.0 - yw, y, yw, bh);
    ctl_button(ctx, yr, yes_label, true, !busy, AeHit::ConfirmYes);
    ctl_button(
        ctx,
        Rect::new(yr.x - 8.0 - cw, y, cw, bh),
        "Cancel",
        false,
        true,
        AeHit::ConfirmNo,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{
        hit::HitMap,
        layout::Metrics,
        scene::Scene,
        state::{AeConfirm, AeConfirmKind},
        theme,
    };

    #[test]
    fn scroll_to_block_centres_it_and_clamps() {
        let ae = AetherisView::default();
        // Three blocks, the last at the bottom; a 100 px view over 400 px of content.
        *ae.block_spans.borrow_mut() = vec![(320.0, 80.0), (60.0, 180.0), (0.0, 50.0)];
        ae.transcript_h.set(100.0);
        ae.scroll_max.set(300.0);
        assert_eq!(scroll_to_block(&ae, 1), Some(60.0 + 90.0 - 50.0));
        assert_eq!(scroll_to_block(&ae, 2), Some(0.0));
        // Centring the top block would need 310: clamped to the end.
        assert_eq!(scroll_to_block(&ae, 0), Some(300.0));
        assert_eq!(scroll_to_block(&ae, 3), None);
    }

    fn state() -> ShellState {
        let mut s = ShellState::new(theme::builtin_edex(), Metrics::default());
        let ae = &mut s.ae;
        ae.paired = true;
        ae.connected = true;
        ae.screen = AeScreen::Thread;
        ae.inspector_open = true;
        ae.rail_open = true;
        ae.thread = "main".into();
        ae.threads = vec![
            AeThreadView {
                id: "main".into(),
                kind: "main".into(),
                title: "Aetheris".into(),
                ..Default::default()
            },
            AeThreadView {
                id: "project:edex".into(),
                kind: "project".into(),
                title: "edex-de".into(),
                state: "running".into(),
                has_worker: true,
                ..Default::default()
            },
        ];
        ae.control = Some(AeControl {
            held: true,
            hold_text: "Aetheris is on hold — looping".into(),
            hold_reason: "looping".into(),
            waiting: Some("3 messages waiting".into()),
            agents: vec!["edex-de".into()],
            live: 1,
            cap: 6,
            ..Default::default()
        });
        s
    }

    /// Draws the wide workspace; returns the hits and every drawn text.
    fn draw(s: &ShellState, wide: bool) -> (HitMap, Vec<String>) {
        let mut scene = Scene::new(1920.0, 1080.0, s.theme.background);
        let mut hits = HitMap::default();
        {
            let mut ctx = Ctx {
                scene: &mut scene,
                hits: &mut hits,
                theme: &s.theme,
                metrics: &s.metrics,
                pulse: 0.0,
            };
            if wide {
                draw_wide(&mut ctx, Rect::new(0.0, 0.0, 1900.0, 1050.0), s, false);
            } else {
                draw_narrow(&mut ctx, Rect::new(0.0, 0.0, 420.0, 1000.0), s, false);
            }
        }
        let texts = scene
            .texts
            .iter()
            .map(|t| t.spans.iter().map(|s| s.text.as_str()).collect())
            .collect();
        (hits, texts)
    }

    #[test]
    fn a_long_project_name_is_cut_to_fit() {
        let mut s = state();
        let long = "ｗｉｄｅ-project-name-".repeat(20);
        s.ae.threads[1].title = long.clone();
        s.ae.thread = "project:edex".into();
        let (_, texts) = draw(&s, true);
        // The header title and the "→ to …" target are cut, never drawn whole over the corner
        // buttons or past the column.
        assert!(!texts.iter().any(|t| t.contains(&long)), "{texts:?}");
        assert!(texts
            .iter()
            .any(|t| t.starts_with("ｗｉｄｅ") && t.ends_with('…')));
        assert!(texts
            .iter()
            .any(|t| t.starts_with("→ to ｗｉｄｅ") && t.ends_with('…')));
        assert!(texts.iter().any(|t| t == "z collapse/expand"));
    }

    fn clickable(hits: &HitMap, h: AeHit) -> bool {
        hits.rect_of(hit(h))
            .is_some_and(|r| hits.resolve(r.x + r.w / 2.0, r.y + r.h / 2.0) == hit(h))
    }

    #[test]
    fn main_thread_shows_the_owner_controls() {
        let s = state();
        let (hits, texts) = draw(&s, true);
        for h in [
            AeHit::StopAetheris,
            AeHit::ResumeAetheris,
            AeHit::StopAllAgents,
            AeHit::ReadNow,
        ] {
            assert!(clickable(&hits, h), "{h:?} not clickable");
        }
        for want in [
            "Stop Aetheris",
            "Stop all agents (1)",
            "Read now",
            "3 messages waiting",
        ] {
            assert!(texts.iter().any(|t| t.contains(want)), "{want} not drawn");
        }
        assert!(texts
            .iter()
            .any(|t| t.contains("Aetheris is on hold — looping")));
    }

    #[test]
    fn controls_disable_while_working_and_without_agents() {
        let mut s = state();
        if let Some(c) = s.ae.control.as_mut() {
            c.live = 0;
            c.agents.clear();
            c.waiting = None;
        }
        let (hits, _) = draw(&s, true);
        assert!(clickable(&hits, AeHit::StopAetheris));
        assert!(!clickable(&hits, AeHit::StopAllAgents));
        assert!(!clickable(&hits, AeHit::ReadNow));
        if let Some(c) = s.ae.control.as_mut() {
            c.working = Some("hold:stop".into());
        }
        let (hits, texts) = draw(&s, true);
        assert!(!clickable(&hits, AeHit::StopAetheris));
        assert!(texts.iter().any(|t| t == "Stopping…"));
        // No control routes on the backend: nothing shows.
        s.ae.control = None;
        let (hits, _) = draw(&s, true);
        assert!(hits.rect_of(hit(AeHit::StopAetheris)).is_none());
    }

    #[test]
    fn read_now_only_on_main() {
        let mut s = state();
        s.ae.thread = "project:edex".into();
        let (hits, _) = draw(&s, true);
        assert!(hits.rect_of(hit(AeHit::ReadNow)).is_none());
        // The project's own Stop is in its controls.
        assert!(clickable(&hits, AeHit::Control(5)));
    }

    #[test]
    fn agent_stop_only_for_a_live_worker() {
        let mut s = state();
        s.ae.thread = "project:edex".into();
        let (_, texts) = draw(&s, true);
        assert!(texts.iter().any(|t| t == "Stop agent"));
        for (state, has_worker) in [("suspended", true), ("none", false)] {
            s.ae.threads[1].state = state.into();
            s.ae.threads[1].has_worker = has_worker;
            let (hits, texts) = draw(&s, true);
            assert!(!clickable(&hits, AeHit::Control(5)), "{state}");
            assert!(texts
                .iter()
                .any(|t| t == "Nothing to stop: a message here starts it."));
        }
        // Archived: no Agent section at all.
        s.ae.threads[1].archived = true;
        let (_, texts) = draw(&s, true);
        assert!(!texts.iter().any(|t| t == "Stop agent"));
    }

    #[test]
    fn hold_banner_tops_the_main_conversation() {
        let s = state();
        let (hits, _) = draw(&s, false);
        // The narrow main thread: Stop Aetheris in the header, Resume under it, Read now low.
        let stop = hits.rect_of(hit(AeHit::StopAetheris)).unwrap();
        let resume = hits.rect_of(hit(AeHit::ResumeAetheris)).unwrap();
        let read = hits.rect_of(hit(AeHit::ReadNow)).unwrap();
        assert!(stop.y < resume.y && resume.y < read.y);
        assert!(resume.y < 200.0, "the hold banner is at the top");
        assert!(!clickable(&hits, AeHit::StopAllAgents));
    }

    #[test]
    fn splitters_follow_the_dragged_widths() {
        use super::super::ae_layout::{SPLIT_INSPECTOR, SPLIT_RAIL};
        let mut s = state();
        s.ae.rail_w = Some(320.0);
        s.ae.insp_w = Some(500.0);
        let (hits, _) = draw(&s, true);
        let rail = hits.rect_of(hit(AeHit::Splitter(SPLIT_RAIL))).unwrap();
        let insp = hits.rect_of(hit(AeHit::Splitter(SPLIT_INSPECTOR))).unwrap();
        assert!((rail.x + rail.w / 2.0 - 320.0).abs() <= 1.0);
        assert!((insp.x + insp.w / 2.0 - (1900.0 - 500.0)).abs() <= 1.0);
        assert!(clickable(&hits, AeHit::Splitter(SPLIT_RAIL)));
        assert_eq!(s.ae.wide_cols.get(), (1900.0, 320.0, 500.0));
        // A hidden inspector has no handle; an open confirmation covers the rest.
        s.ae.inspector_open = false;
        s.ae.confirm = Some(AeConfirm {
            kind: AeConfirmKind::StopAll,
            title: "Stop all agents?".into(),
            body: String::new(),
            list: Vec::new(),
            yes: "Stop them".into(),
        });
        let (hits, _) = draw(&s, true);
        assert!(hits
            .rect_of(hit(AeHit::Splitter(SPLIT_INSPECTOR)))
            .is_none());
        assert!(!clickable(&hits, AeHit::Splitter(SPLIT_RAIL)));
    }

    #[test]
    fn narrow_list_has_the_stops() {
        let mut s = state();
        s.ae.screen = AeScreen::List;
        let (hits, _) = draw(&s, false);
        assert!(clickable(&hits, AeHit::StopAetheris));
        assert!(clickable(&hits, AeHit::StopAllAgents));
        assert!(clickable(&hits, AeHit::ResumeAetheris));
    }

    #[test]
    fn confirmation_takes_every_click() {
        let mut s = state();
        s.ae.confirm = Some(AeConfirm {
            kind: AeConfirmKind::StopAll,
            title: "Stop 1 agent?".into(),
            body: "This ends 1 agent now: edex-de.".into(),
            list: vec!["edex-de".into()],
            yes: "Stop them".into(),
        });
        let (hits, texts) = draw(&s, true);
        assert!(clickable(&hits, AeHit::ConfirmYes));
        assert!(clickable(&hits, AeHit::ConfirmNo));
        assert!(texts.iter().any(|t| t == "Stop 1 agent?"));
        // The buttons under it are covered.
        assert!(!clickable(&hits, AeHit::StopAetheris));
        assert!(!clickable(&hits, AeHit::ReadNow));
    }
}
