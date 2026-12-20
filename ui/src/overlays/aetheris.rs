//! The Aetheris chat (left sidebar tab) and the approval card for desktop actions.

use crate::{
    geometry::{mix, with_alpha, Rect},
    hit::{HitTarget, PanelItem, SidebarItem},
    panels::bar::glyph,
    rich,
    scene::{Align, TextSpan},
    state::{AeItem, AetherisStatus, ShellState},
    widgets::Ctx,
};

/// Labels of the context-sharing buttons, in `AeShare(i)` order.
pub const SHARE: [&str; 4] = ["SCREEN", "REGION", "WINDOW", "CLIPBOARD"];
const SHARE_SHORT: [&str; 4] = ["SCRN", "AREA", "WIN", "CLIP"];

/// Most lines the composer grows to before it scrolls.
pub const COMPOSER_LINES: usize = 4;

/// The composer's wrapped lines, the first one shown and how many are shown.
pub struct ComposerLayout {
    pub lines: Vec<(usize, usize)>,
    pub first: usize,
    pub visible: usize,
}

/// Lay the composer value out for an input `width` wide (8 px text inset each side), keeping
/// the caret's line in view. Shared by drawing and click handling.
pub fn composer_layout(input: &str, caret: usize, width: f32, char_w: f32) -> ComposerLayout {
    text_layout(input, caret, width, char_w, COMPOSER_LINES)
}

/// Wrapped layout of an editable text `width` wide showing at most `max_lines`, scrolled so
/// the caret's line is visible (the composer, quick notes).
pub fn text_layout(
    input: &str,
    caret: usize,
    width: f32,
    char_w: f32,
    max_lines: usize,
) -> ComposerLayout {
    let cols = ((width - 16.0) / char_w.max(1.0)).floor().max(4.0) as usize;
    let lines = rich::wrap_input(input, cols);
    let visible = lines.len().clamp(1, max_lines.max(1));
    let cl = rich::caret_line(&lines, caret);
    let first = cl.saturating_sub(visible - 1).min(lines.len() - visible);
    ComposerLayout {
        lines,
        first,
        visible,
    }
}

/// Char index under a click at (`x`, `y`) relative to the composer rect's top-left.
pub fn composer_index_at(comp: &ComposerLayout, x: f32, y: f32, line: f32, char_w: f32) -> usize {
    let row = ((y - line * 0.3) / line).floor().max(0.0) as usize;
    let li = (comp.first + row)
        .min(comp.first + comp.visible - 1)
        .min(comp.lines.len() - 1);
    let (s, e) = comp.lines[li];
    let col = ((x - 8.0) / char_w.max(1.0) + 0.5).floor().max(0.0) as usize;
    (s + col).min(e)
}

#[allow(clippy::too_many_arguments)]
fn draw_composer(
    ctx: &mut Ctx,
    rect: Rect,
    input: &str,
    comp: &ComposerLayout,
    caret: usize,
    anchor: Option<usize>,
    editing: bool,
) {
    draw_text_editor(
        ctx,
        rect,
        input,
        comp,
        caret,
        anchor,
        editing,
        "message Aetheris…  (Enter sends, Shift+Enter new line)",
        HitTarget::Sidebar(SidebarItem::AeInput),
    );
}

/// A wrapped, multi-line text box with caret and selection (see [`text_layout`]).
#[allow(clippy::too_many_arguments)]
pub fn draw_text_editor(
    ctx: &mut Ctx,
    rect: Rect,
    input: &str,
    comp: &ComposerLayout,
    caret: usize,
    anchor: Option<usize>,
    editing: bool,
    placeholder: &str,
    target: HitTarget,
) {
    let t = ctx.theme;
    let line = ctx.line();
    let cw = crate::widgets::char_w(ctx.metrics);
    ctx.scene.panel(
        rect,
        with_alpha(t.background, 0.8),
        if editing {
            t.border
        } else {
            with_alpha(t.border, 0.5)
        },
        1.0,
        // Flat: the focus shows in the border colour only (a glow crowded the buttons below).
        0.0,
    );
    ctx.hits.push(rect, target);
    let x0 = rect.x + 8.0;
    let y0 = rect.y + line * 0.3;
    if input.is_empty() && !editing {
        let p = ctx.fit_text(placeholder, rect.w - 16.0, ctx.font());
        ctx.label(Rect::new(x0, y0, rect.w - 16.0, line), &p, t.text_dim);
        return;
    }
    let chars: Vec<char> = input.chars().collect();
    let sel = anchor
        .filter(|a| *a != caret)
        .map(|a| (a.min(caret), a.max(caret)));
    let caret_li = rich::caret_line(&comp.lines, caret);
    for (row, li) in (comp.first..comp.first + comp.visible).enumerate() {
        let Some(&(s, e)) = comp.lines.get(li) else {
            break;
        };
        let ly = y0 + row as f32 * line;
        if editing {
            if let Some((a, b)) = sel {
                let (a, b) = (a.max(s), b.min(e));
                if a < b {
                    ctx.scene.fill(
                        Rect::new(x0 + (a - s) as f32 * cw, ly, (b - a) as f32 * cw, line),
                        with_alpha(t.border, 0.35),
                    );
                }
            }
            if li == caret_li && ((ctx.pulse * 4.0) as i32 % 2 == 0 || sel.is_some()) {
                let cx = (x0 + caret.saturating_sub(s) as f32 * cw).min(rect.right() - 6.0);
                ctx.scene
                    .fill(Rect::new(cx, ly + 2.0, 1.5, line - 4.0), t.border);
            }
        }
        let text: String = chars[s..e].iter().collect();
        ctx.label(
            Rect::new(x0, ly, rect.w - 16.0, line),
            text.trim_end_matches('\n'),
            t.text_primary,
        );
    }
    if comp.lines.len() > comp.visible {
        // A thin scroll indicator on the right edge.
        let n = comp.lines.len() as f32;
        let track_h = rect.h - 6.0;
        ctx.scene.fill(
            Rect::new(
                rect.right() - 4.0,
                rect.y + 3.0 + track_h * comp.first as f32 / n,
                2.0,
                track_h * comp.visible as f32 / n,
            ),
            with_alpha(t.border, 0.7),
        );
    }
}

/// A laid-out timeline entry: its height and, for text blocks, its lines.
struct Block {
    h: f32,
    /// Index into `items`, or `usize::MAX` for the open turn.
    idx: usize,
    lines: Vec<rich::Line>,
}

/// Draw laid-out lines from `y`, one line per `lh`, skipping lines `visible` rejects.
#[allow(clippy::too_many_arguments)]
fn draw_rich(
    ctx: &mut Ctx,
    lines: &[rich::Line],
    x: f32,
    y: f32,
    width: f32,
    cw: f32,
    lh: f32,
    size: f32,
    color: crate::geometry::Color,
    visible: &dyn Fn(f32) -> bool,
) {
    let t = ctx.theme;
    for (k, line) in lines.iter().enumerate() {
        let ly = y + k as f32 * lh;
        if line.runs.is_empty() || !visible(ly) {
            continue;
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
            .spans(Rect::new(x + ix, ly, width - ix + cw, lh), size, lh, spans);
    }
}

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
    draw_chat_impl(ctx, body, state, editing, true);
}

/// The conversation alone (timeline and composer), for the Aetheris app, which shows the
/// threads and the status in its own columns.
pub fn draw_conversation(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool) {
    draw_chat_impl(ctx, body, state, editing, false);
}

fn draw_chat_impl(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool, header: bool) {
    if unpaired(ctx, body, state) {
        return;
    }
    let gap = 4.0;
    let header_bottom = if header {
        draw_chat_header(ctx, body, state)
    } else {
        body.y
    };
    draw_chat_body(ctx, body, state, editing, header_bottom, gap);
}

/// Thread chips and status lines at the top of the chat panel; returns where they end.
fn draw_chat_header(ctx: &mut Ctx, body: Rect, state: &ShellState) -> f32 {
    let t = ctx.theme;
    let line = ctx.line();
    let ae = &state.ae;
    let small = ctx.small();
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
    y
}

/// Composer and timeline below `header_bottom`.
fn draw_chat_body(
    ctx: &mut Ctx,
    body: Rect,
    state: &ShellState,
    editing: bool,
    header_bottom: f32,
    gap: f32,
) {
    let t = ctx.theme;
    let line = ctx.line();
    let ae = &state.ae;
    let small = ctx.small();
    // Composer at the bottom: pending attachments, input, buttons. The six buttons take one
    // row with full labels when they fit, then short labels, then two rows of three.
    let btn_h = (line * 1.2).round();
    // The input wraps and grows up to COMPOSER_LINES lines, then scrolls with the caret.
    let comp = composer_layout(
        &ae.input,
        ae.caret,
        body.w,
        crate::widgets::char_w(ctx.metrics),
    );
    let input_h = (line * (comp.visible as f32 + 0.6)).round();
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
    // Clear air between the message box and the buttons (4 px crowded them).
    let input_y = btn_y - 10.0 - input_h;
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
    draw_composer(
        ctx,
        Rect::new(body.x, input_y, body.w, input_h),
        &ae.input,
        &comp,
        ae.caret,
        ae.anchor,
        editing,
    );
    if !ae.pending.is_empty() {
        ctx.label_small(
            Rect::new(body.x, pend_y, body.w, line),
            &format!("attached: {}", ae.pending.join(", ")),
            t.accent,
        );
    }
    // Timeline, bottom-aligned, newest last. Every block is laid out into lines first, so its
    // height is exactly what gets drawn; blocks are separated by `GAP`.
    const GAP: f32 = 8.0;
    const PAD: f32 = 8.0;
    let top = header_bottom + 6.0;
    let area = Rect::new(body.x, top, body.w, (pend_y - 6.0 - top).max(0.0));
    let lh = (small * 1.4).round();
    let cw = ctx.text_w("M", small);
    let inner_w = area.w - 2.0 * PAD;
    let cols = (inner_w / cw).floor().max(8.0) as usize;
    let mut blocks: Vec<Block> = Vec::new();
    for (i, it) in ae.items.iter().enumerate() {
        // Background system inputs and the turns answering them bury the replies: hidden
        // unless the owner asked to see them.
        if !ae.show_system {
            match it {
                AeItem::Message { role, .. } if role == "system" => continue,
                AeItem::Turn {
                    background: true, ..
                } => continue,
                _ => {}
            }
        }
        let b = match it {
            AeItem::Message {
                text, attachments, ..
            } => {
                let lines = rich::layout(text, cols);
                let h = PAD
                    + lh
                    + lines.len() as f32 * lh
                    + if attachments.is_empty() { 0.0 } else { lh }
                    + PAD;
                Block { h, idx: i, lines }
            }
            AeItem::Turn {
                details, expanded, ..
            } => {
                let n = if *expanded { details.len().min(20) } else { 0 };
                Block {
                    h: lh * (1 + n) as f32,
                    idx: i,
                    lines: Vec::new(),
                }
            }
            AeItem::Question {
                text,
                options,
                answered,
                ..
            } => {
                let lines = rich::layout(text, cols);
                let h = PAD
                    + lh
                    + lines.len() as f32 * lh
                    + 2.0
                    + if answered.is_some() || options.is_empty() {
                        lh
                    } else {
                        (lh * 1.3) * options.len() as f32
                    }
                    + PAD;
                Block { h, idx: i, lines }
            }
            AeItem::Notice { text, .. } => {
                let lines = rich::layout(&format!("· {text}"), cols);
                Block {
                    h: lines.len() as f32 * lh,
                    idx: i,
                    lines,
                }
            }
        };
        blocks.push(b);
    }
    if ae.turn_open && (ae.show_system || !ae.turn_background) {
        // The open turn: a spinner, the latest tool steps, then the reply as it streams in.
        let mut text = ae.stream_text.clone();
        if ae.show_thinking && !ae.stream_thinking.is_empty() {
            text = format!("{}\n\n{}", ae.stream_thinking, text);
        }
        let lines = if text.trim().is_empty() {
            Vec::new()
        } else {
            rich::layout(&text, cols)
        };
        let steps = ae.stream_steps.len().min(4);
        let h = PAD + lh + steps as f32 * lh + lines.len() as f32 * lh + PAD;
        blocks.push(Block {
            h,
            idx: usize::MAX,
            lines,
        });
    }
    // Pixel scrolling: `scroll` pixels up from the bottom. Blocks are cut at both edges and
    // only lines fully inside the timeline are drawn.
    let total: f32 =
        blocks.iter().map(|b| b.h).sum::<f32>() + GAP * blocks.len().saturating_sub(1) as f32;
    let max = (total - area.h).max(0.0);
    ae.scroll_max.set(max);
    let offset = ae.scroll.clamp(0.0, max);
    let mut y = area.bottom() + offset;
    for b in blocks.iter().rev() {
        if y <= area.y {
            break;
        }
        y -= b.h;
        let r = Rect::new(area.x, y, area.w, b.h);
        y -= GAP;
        let top = r.y.max(area.y);
        let bottom = r.bottom().min(area.bottom());
        if bottom - top < 2.0 {
            continue;
        }
        let shown = Rect::new(r.x, top, r.w, bottom - top);
        // Draw one line of text only when it is fully inside the timeline.
        let visible = |ly: f32| ly >= area.y && ly + lh <= area.bottom() + 0.5;
        if b.idx == usize::MAX {
            ctx.scene
                .fill_rounded(shown, with_alpha(t.border, 0.06), 4.0);
            let spin = ["◐", "◓", "◑", "◒"][((ctx.pulse * 8.0) as usize) % 4];
            let mut ly = r.y + PAD;
            if visible(ly) {
                ctx.label_small(
                    Rect::new(r.x + PAD, ly, inner_w, lh),
                    &format!("{spin} working…"),
                    t.border,
                );
            }
            ly += lh;
            let n = ae.stream_steps.len();
            for step in &ae.stream_steps[n.saturating_sub(4)..] {
                if visible(ly) {
                    let fitted = ctx.fit_text(step, inner_w - 12.0, small);
                    ctx.label_small(
                        Rect::new(r.x + PAD + 12.0, ly, inner_w - 12.0, lh),
                        &fitted,
                        t.text_dim,
                    );
                }
                ly += lh;
            }
            draw_rich(
                ctx,
                &b.lines,
                r.x + PAD,
                ly,
                inner_w,
                cw,
                lh,
                small,
                t.text_secondary,
                &visible,
            );
            continue;
        }
        match &ae.items[b.idx] {
            AeItem::Message {
                role,
                source,
                attachments,
                ..
            } => {
                let mine = role == "user" && source != "aetheris";
                // Quiet bubbles: a light tint over the panel, so the text carries the contrast
                // (the stronger tints read as bright slabs on dark themes).
                // Opaque tints mixed in sRGB: translucent fills are blended in linear light,
                // which made a 10 % tint of the accent read as a bright slab.
                let tint = |c: crate::geometry::Color, a: f32| {
                    let mut m = mix(t.panel_bg, c, a);
                    m[3] = 1.0;
                    m
                };
                let (bg, who, c) = if mine {
                    (tint(t.accent, 0.07), "YOU", t.accent)
                } else if role == "system" {
                    (tint(t.text_dim, 0.06), "SYSTEM", t.text_dim)
                } else if source == "worker" {
                    (tint(t.border, 0.05), "WORKER", t.border)
                } else {
                    (tint(t.border, 0.08), "AETHERIS", t.border)
                };
                ctx.scene.fill_rounded(shown, bg, 4.0);
                let ly = r.y + PAD;
                if visible(ly) {
                    ctx.scene.text_bold(
                        Rect::new(r.x + PAD, ly, inner_w, lh),
                        (small * 0.85).round(),
                        c,
                        Align::Left,
                        who,
                    );
                }
                draw_rich(
                    ctx,
                    &b.lines,
                    r.x + PAD,
                    ly + lh,
                    inner_w,
                    cw,
                    lh,
                    small,
                    t.text_primary,
                    &visible,
                );
                if !attachments.is_empty() {
                    let ay = ly + lh + b.lines.len() as f32 * lh;
                    if visible(ay) {
                        let label =
                            ctx.fit_text(&format!("📎 {}", attachments.join(", ")), inner_w, small);
                        ctx.label_small(
                            Rect::new(r.x + PAD, ay, inner_w, lh),
                            &label,
                            t.text_secondary,
                        );
                    }
                }
            }
            AeItem::Turn {
                summary,
                details,
                expanded,
                ..
            } => {
                ctx.hits
                    .push(shown, HitTarget::Sidebar(SidebarItem::AeItem(b.idx)));
                if visible(r.y) {
                    let label = ctx.fit_text(
                        &format!("{} {summary}", if *expanded { "▾" } else { "▸" }),
                        inner_w,
                        small,
                    );
                    ctx.label_small(Rect::new(r.x + PAD, r.y, inner_w, lh), &label, t.text_dim);
                }
                if *expanded {
                    for (j, d) in details.iter().take(20).enumerate() {
                        let ly = r.y + lh * (j + 1) as f32;
                        if visible(ly) {
                            let label = ctx.fit_text(d, inner_w - 12.0, small);
                            ctx.label_small(
                                Rect::new(r.x + PAD + 12.0, ly, inner_w - 12.0, lh),
                                &label,
                                t.text_secondary,
                            );
                        }
                    }
                }
            }
            AeItem::Question {
                options, answered, ..
            } => {
                ctx.scene
                    .fill_rounded(shown, with_alpha(t.warning, 0.1), 4.0);
                ctx.scene.stroke(shown, with_alpha(t.warning, 0.6), 1.0);
                let ly = r.y + PAD;
                if visible(ly) {
                    ctx.scene.text_bold(
                        Rect::new(r.x + PAD, ly, inner_w, lh),
                        (small * 0.85).round(),
                        t.warning,
                        Align::Left,
                        "QUESTION",
                    );
                }
                draw_rich(
                    ctx,
                    &b.lines,
                    r.x + PAD,
                    ly + lh,
                    inner_w,
                    cw,
                    lh,
                    small,
                    t.text_primary,
                    &visible,
                );
                let mut oy = ly + lh + b.lines.len() as f32 * lh + 2.0;
                if let Some(a) = answered {
                    if visible(oy) {
                        let label = ctx.fit_text(&format!("answered: {a}"), inner_w, small);
                        ctx.label_small(Rect::new(r.x + PAD, oy, inner_w, lh), &label, t.text_dim);
                    }
                } else if options.is_empty() {
                    if visible(oy) {
                        ctx.label_small(
                            Rect::new(r.x + PAD, oy, inner_w, lh),
                            "type your answer below and press Enter",
                            t.text_dim,
                        );
                    }
                } else {
                    for (j, o) in options.iter().enumerate() {
                        if visible(oy) {
                            ctx.chip_sized(
                                Rect::new(r.x + PAD, oy, inner_w, lh * 1.2),
                                &format!("{}. {o}", j + 1),
                                false,
                                HitTarget::Sidebar(SidebarItem::AeOption(b.idx, j)),
                                small,
                            );
                        }
                        oy += lh * 1.3;
                    }
                }
            }
            AeItem::Notice { level, .. } => {
                let c = match level.as_str() {
                    "error" => t.error,
                    "warn" => t.warning,
                    _ => t.text_dim,
                };
                draw_rich(
                    ctx,
                    &b.lines,
                    r.x + PAD,
                    r.y,
                    inner_w,
                    cw,
                    lh,
                    small,
                    c,
                    &visible,
                );
            }
        }
    }
    if offset > 0.5 {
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
