//! The Aetheris chat (left sidebar tab) and the approval card for desktop actions.

use crate::{
    geometry::{with_alpha, Rect},
    hit::{HitTarget, PanelItem},
    panels::bar::glyph,
    rich,
    scene::Align,
    state::ShellState,
    widgets::Ctx,
};

/// Labels of the context-sharing buttons, in `AeShare(i)` order.
pub const SHARE: [&str; 4] = ["SCREEN", "REGION", "WINDOW", "CLIPBOARD"];

/// Most lines the composer grows to before it scrolls.
pub const COMPOSER_LINES: usize = 4;

/// The composer's wrapped lines, the first one shown and how many are shown.
pub struct ComposerLayout {
    pub lines: Vec<(usize, usize)>,
    pub first: usize,
    pub visible: usize,
    /// Display columns of each char (2 for CJK and emoji, as the wrapping counts them).
    pub widths: Vec<u8>,
}

impl ComposerLayout {
    /// Columns taken by chars `s..e` (the caret and selection sit after wide glyphs, not inside).
    pub fn cols(&self, s: usize, e: usize) -> usize {
        let e = e.min(self.widths.len());
        self.widths
            .get(s.min(e)..e)
            .map_or(0, |w| w.iter().map(|&c| c as usize).sum())
    }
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
    let widths = input
        .chars()
        .map(|c| {
            unicode_width::UnicodeWidthChar::width(c)
                .unwrap_or(0)
                .min(2) as u8
        })
        .collect();
    ComposerLayout {
        lines,
        first,
        visible,
        widths,
    }
}

/// Char index under a click at (`x`, `y`) relative to the composer rect's top-left.
pub fn composer_index_at(comp: &ComposerLayout, x: f32, y: f32, line: f32, char_w: f32) -> usize {
    let row = ((y - line * 0.3) / line).floor().max(0.0) as usize;
    let li = (comp.first + row)
        .min(comp.first + comp.visible - 1)
        .min(comp.lines.len() - 1);
    let (s, e) = comp.lines[li];
    let col = ((x - 8.0) / char_w.max(1.0)).max(0.0);
    // Walk the line by display width: a click on the right half of a glyph lands after it.
    let mut used = 0.0;
    for i in s..e {
        let w = comp.cols(i, i + 1) as f32;
        if col < used + w / 2.0 {
            return i;
        }
        used += w;
    }
    e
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
                        Rect::new(
                            x0 + comp.cols(s, a) as f32 * cw,
                            ly,
                            comp.cols(a, b) as f32 * cw,
                            line,
                        ),
                        with_alpha(t.border, 0.35),
                    );
                }
            }
            if li == caret_li && ((ctx.pulse * 4.0) as i32 % 2 == 0 || sel.is_some()) {
                let cx = (x0 + comp.cols(s, caret) as f32 * cw).min(rect.right() - 6.0);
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

/// The Aetheris app in a narrow place (sidebar tab, classic panel): the web app's phone layout.
pub fn draw_chat_focused(ctx: &mut Ctx, body: Rect, state: &ShellState, editing: bool) {
    super::ae::draw_narrow(ctx, body, state, editing);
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_maps_to_chars_by_display_width() {
        // 8 px inset, 10 px per column: "日本語" takes 6 columns.
        let comp = text_layout("日本語abc", 0, 400.0, 10.0, 4);
        assert_eq!(comp.cols(0, 3), 6);
        assert_eq!(comp.cols(0, 6), 9);
        let at = |x: f32| composer_index_at(&comp, x, 5.0, 20.0, 10.0);
        assert_eq!(at(8.0), 0);
        // Right half of the second wide glyph (columns 2..4): after it.
        assert_eq!(at(8.0 + 35.0), 2);
        // The "a" sits at columns 6..7.
        assert_eq!(at(8.0 + 61.0), 3);
        assert_eq!(at(8.0 + 64.0), 3);
        // Right half of the "a": after it.
        assert_eq!(at(8.0 + 66.0), 4);
        assert_eq!(at(1000.0), 6);
    }

    #[test]
    fn ascii_click_mapping_unchanged() {
        let comp = text_layout("hello world", 0, 400.0, 10.0, 4);
        let at = |x: f32| composer_index_at(&comp, x, 5.0, 20.0, 10.0);
        assert_eq!(at(8.0 + 14.0), 1);
        assert_eq!(at(8.0 + 16.0), 2);
        assert_eq!(at(0.0), 0);
    }
}
