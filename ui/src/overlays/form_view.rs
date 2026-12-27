//! Renders a `TabbedForms` overlay (settings, privacy panel).

use crate::{
    form::{hit_id, ControlKind, PART_ACTION, PART_DEC, PART_INC, PART_MAIN, PART_SLIDER},
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    scene::Align,
    state::{ShellState, TabbedForms},
    widgets::Ctx,
};

pub const HIT_TAB_BASE: u32 = 0xfff0_0000;
pub const HIT_CLOSE: u32 = 0xffff_fff0;

pub fn draw(ctx: &mut Ctx, screen: Rect, state: &ShellState, forms: &TabbedForms) {
    let t = ctx.theme;
    let line = ctx.line();
    let w = (screen.w * 0.72).clamp(640.0, 1200.0);
    let h = (screen.h * 0.8).clamp(420.0, 900.0).min(screen.h - 20.0);
    let panel = screen.centered(w, h).round();
    ctx.backdrop(screen);
    let inner = ctx.frame(panel, Some(&forms.title));
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    let close = Rect::new(panel.right() - 30.0, panel.y + 2.0, 26.0, line);
    ctx.scene.text_aligned(
        close,
        ctx.metrics.ui_font,
        t.text_secondary,
        Align::Center,
        "×",
    );
    ctx.hits.push(close, HitTarget::OverlayItem(HIT_CLOSE));

    // Sidebar with tabs
    let side_w = (inner.w * 0.24).clamp(150.0, 220.0);
    let side = Rect::new(inner.x, inner.y, side_w, inner.h);
    let tab_h = line * 1.7;
    for (i, name) in forms.tabs.iter().enumerate() {
        let r = Rect::new(side.x, side.y + i as f32 * tab_h, side.w - 8.0, tab_h - 2.0);
        let active = i == forms.active;
        if active {
            ctx.scene.fill(r, with_alpha(t.border, 0.22));
            ctx.scene.fill(Rect::new(r.x, r.y, 3.0, r.h), t.border);
        }
        let s = ctx.small();
        ctx.scene.text_bold(
            Rect::new(r.x + 12.0, r.y + (r.h - line) / 2.0, r.w - 12.0, line),
            s,
            if active {
                t.text_primary
            } else {
                t.text_secondary
            },
            Align::Left,
            name.to_ascii_uppercase(),
        );
        ctx.hits
            .push(r, HitTarget::OverlayItem(HIT_TAB_BASE + i as u32));
    }
    ctx.scene.vline(
        side.right() - 4.0,
        side.y,
        side.h,
        with_alpha(t.border, 0.3),
    );

    // Content
    let content = Rect::new(
        side.right() + 8.0,
        inner.y,
        inner.w - side_w - 8.0,
        inner.h
            - if forms.status.is_some() {
                line * 1.4
            } else {
                0.0
            },
    );
    let mark = ctx.scene.mark();
    draw_form(ctx, content, forms);
    if state.animations && state.motion.page_panel.is_none() {
        let p = crate::motion::presence(state.motion.page, state.now);
        ctx.scene
            .fade_since(mark, 0.35 + 0.65 * p, 0.0, (1.0 - p) * 10.0);
    }
    if let Some(status) = &forms.status {
        let r = Rect::new(
            content.x,
            inner.bottom() - line * 1.2,
            content.w,
            line * 1.2,
        );
        ctx.scene.fill(r, with_alpha(t.border, 0.1));
        ctx.label_small(
            Rect::new(r.x + 8.0, r.y + (r.h - line) / 2.0, r.w - 16.0, line),
            status,
            t.text_secondary,
        );
    }
}

pub fn draw_form(ctx: &mut Ctx, area: Rect, forms: &TabbedForms) {
    let t = ctx.theme;
    let line = ctx.line();
    let row_h = line * 1.9;
    let fs = &forms.form_state;
    ctx.hits.push(area, HitTarget::FormArea);
    let mut y = area.y - fs.scroll;
    let label_w = (area.w * 0.42).round();
    let value_x = area.x + label_w + 12.0;
    let value_w = area.w - label_w - 16.0;

    for section in &forms.form.sections {
        if !section.title.is_empty() {
            if y >= area.y - 1.0 && y + line * 1.2 <= area.bottom() + 1.0 {
                ctx.heading(Rect::new(area.x, y, area.w, line * 1.2), &section.title);
                ctx.scene
                    .hline(area.x, y + line * 1.2, area.w, with_alpha(t.border, 0.35));
            }
            y += line * 1.6;
        }
        for control in &section.controls {
            let height = control_height(control, line, row_h, value_w, chip_unit(ctx.metrics));
            let r = Rect::new(area.x, y, area.w, height);
            // Only rows that fit entirely: a half-scrolled row would spill over the window frame.
            let list = matches!(control.kind, ControlKind::List { .. });
            if (list && r.bottom() > area.y && r.y < area.bottom())
                || (r.y >= area.y - 1.0 && r.bottom() <= area.bottom() + 1.0)
            {
                let focused = fs.focused == Some(control.id);
                if focused {
                    // Tall controls (long lists) extend past the visible area: only tint the
                    // part that is on screen.
                    let top = r.y.max(area.y);
                    let bottom = r.bottom().min(area.bottom());
                    ctx.scene.fill(
                        Rect::new(r.x, top, r.w, bottom - top),
                        with_alpha(t.border, 0.08),
                    );
                }
                let fg = if control.enabled {
                    t.text_primary
                } else {
                    t.text_dim
                };
                let label_rect =
                    Rect::new(r.x + 6.0, r.y + (row_h - line) / 2.0, label_w - 6.0, line);
                match &control.kind {
                    ControlKind::Separator => {
                        ctx.scene
                            .hline(r.x, r.y + height / 2.0, r.w, with_alpha(t.border, 0.25));
                    }
                    ControlKind::Note(text) => {
                        let s = ctx.small();
                        ctx.scene.paragraph(
                            Rect::new(r.x + 6.0, r.y + 2.0, r.w - 12.0, height - 4.0),
                            s,
                            t.text_secondary,
                            text.clone(),
                        );
                    }
                    ControlKind::Info(value) => {
                        draw_label(ctx, label_rect, &control.label, t.text_secondary);
                        // Long values (the GPU name on About) end in "…" instead of being cut
                        // off mid-word at the panel edge.
                        let value = ctx.fit_text(value, value_w, ctx.font());
                        ctx.label(Rect::new(value_x, label_rect.y, value_w, line), &value, fg);
                    }
                    ControlKind::Toggle(on) => {
                        draw_label(ctx, label_rect, &control.label, fg);
                        let tr = Rect::new(value_x, r.y + (row_h - 22.0) / 2.0, 46.0, 22.0);
                        ctx.toggle(
                            tr,
                            *on,
                            HitTarget::OverlayItem(hit_id(control.id, PART_MAIN)),
                            focused,
                            control.enabled,
                        );
                        let s = ctx.small();
                        ctx.scene.text(
                            Rect::new(tr.right() + 10.0, label_rect.y, value_w - 56.0, line),
                            s,
                            t.text_secondary,
                            if *on { "ON" } else { "OFF" },
                        );
                    }
                    ControlKind::Slider {
                        value,
                        min,
                        max,
                        step,
                        unit,
                    } => {
                        draw_label(ctx, label_rect, &control.label, fg);
                        let frac = if max > min {
                            (value - min) / (max - min)
                        } else {
                            0.0
                        };
                        let text = slider_text(*value, *step, unit);
                        let text_w = 64.0;
                        let sr = Rect::new(value_x, r.y, value_w - text_w - 8.0, row_h);
                        if control.enabled {
                            ctx.slider(
                                sr,
                                frac,
                                HitTarget::OverlayItem(hit_id(control.id, PART_SLIDER)),
                                focused,
                            );
                        } else {
                            ctx.scene.fill(
                                Rect::new(sr.x, sr.y + sr.h / 2.0 - 2.0, sr.w, 4.0),
                                with_alpha(t.text_secondary, 0.15),
                            );
                        }
                        ctx.label_right(
                            Rect::new(sr.right() + 8.0, label_rect.y, text_w, line),
                            &text,
                            fg,
                        );
                    }
                    ControlKind::Choice { options, selected } => {
                        draw_label(ctx, label_rect, &control.label, fg);
                        let mut cx = value_x;
                        let cy = r.y + (row_h - line * 1.3) / 2.0;
                        let mut wrapped = 0.0;
                        for (i, opt) in options.iter().enumerate() {
                            let w = chip_width(opt, chip_unit(ctx.metrics));
                            if cx + w > value_x + value_w && cx > value_x {
                                cx = value_x;
                                wrapped += line * 1.5;
                            }
                            let cr = Rect::new(cx, cy + wrapped, w, line * 1.3);
                            if control.enabled {
                                ctx.chip(
                                    cr,
                                    opt,
                                    i == *selected,
                                    HitTarget::OverlayItem(hit_id(control.id, i as u8 + 1)),
                                );
                            } else {
                                ctx.scene.fill_rounded(cr, with_alpha(t.border, 0.06), 3.0);
                                ctx.label_center(
                                    Rect::new(cr.x, cr.y + (cr.h - line) / 2.0, cr.w, line),
                                    opt,
                                    t.text_dim,
                                );
                            }
                            cx += w + 6.0;
                        }
                    }
                    ControlKind::Button(text) => {
                        draw_label(ctx, label_rect, &control.label, fg);
                        let w = (text.chars().count() as f32 * ctx.metrics.cell_w).round() + 28.0;
                        ctx.button(
                            Rect::new(
                                value_x,
                                r.y + (row_h - line * 1.5) / 2.0,
                                w.min(value_w),
                                line * 1.5,
                            ),
                            text,
                            HitTarget::OverlayItem(hit_id(control.id, PART_MAIN)),
                            focused,
                            control.enabled,
                        );
                    }
                    ControlKind::Text {
                        value,
                        secret,
                        placeholder,
                    } => {
                        draw_label(ctx, label_rect, &control.label, fg);
                        let editing = fs.editing == Some(control.id);
                        let sel = fs
                            .anchor
                            .filter(|a| *a != fs.caret)
                            .map(|a| (a.min(fs.caret), a.max(fs.caret)));
                        ctx.text_input_at(
                            Rect::new(
                                value_x,
                                r.y + (row_h - line * 1.5) / 2.0,
                                value_w,
                                line * 1.5,
                            ),
                            value,
                            placeholder,
                            editing,
                            *secret,
                            if editing {
                                fs.caret
                            } else {
                                value.chars().count()
                            },
                            if editing { sel } else { None },
                            HitTarget::OverlayItem(hit_id(control.id, PART_MAIN)),
                        );
                    }
                    ControlKind::Progress { frac, label } => {
                        draw_label(ctx, label_rect, &control.label, t.text_secondary);
                        let br = Rect::new(value_x, r.y + row_h / 2.0 - 5.0, value_w - 90.0, 10.0);
                        ctx.meter(br, *frac, t.border);
                        ctx.label_right(
                            Rect::new(br.right() + 6.0, label_rect.y, 84.0, line),
                            label,
                            fg,
                        );
                    }
                    ControlKind::List {
                        items,
                        action_label,
                        empty,
                    } => {
                        if r.y >= area.y {
                            ctx.label(
                                Rect::new(r.x + 6.0, r.y + 2.0, area.w, line),
                                &control.label,
                                t.text_secondary,
                            );
                        }
                        let mut ly = r.y + line + 4.0;
                        if items.is_empty() {
                            ctx.label_small(
                                Rect::new(r.x + 16.0, ly, r.w - 24.0, line),
                                empty,
                                t.text_dim,
                            );
                        }
                        let cursor = fs.list_cursor(control.id);
                        for (i, item) in items.iter().enumerate() {
                            let ir = Rect::new(r.x + 10.0, ly, r.w - 20.0, line * 1.5);
                            // Long lists (services) scroll with the form: rows outside the
                            // content area are neither drawn nor clickable.
                            if ir.y < area.y || ir.bottom() > area.bottom() {
                                ly += line * 1.5 + 2.0;
                                continue;
                            }
                            let action_label = item.action.as_ref().or(action_label.as_ref());
                            let highlighted = focused && cursor == i;
                            if item.selected {
                                ctx.scene.fill(ir, with_alpha(t.accent, 0.12));
                            }
                            if highlighted {
                                ctx.scene.stroke(ir, t.border, 1.0);
                            }
                            ctx.hits
                                .push(ir, HitTarget::OverlayItem(hit_id(control.id, i as u8 + 1)));
                            let mark = if item.selected { "● " } else { "○ " };
                            let s = ctx.small();
                            // Detail on the right, the label gets whatever room is left.
                            let right_w = if action_label.is_some()
                                || (item.selected && item.badge.is_some())
                            {
                                110.0
                            } else {
                                8.0
                            };
                            let detail_w = if item.detail.is_empty() {
                                0.0
                            } else {
                                (ctx.text_w(&item.detail, s) + 4.0).min(ir.w * 0.55 - right_w)
                            };
                            let label_w = (ir.w - 20.0 - right_w - detail_w).max(40.0);
                            let label =
                                ctx.fit_text(&format!("{mark}{}", item.label), label_w, ctx.font());
                            ctx.label(
                                Rect::new(ir.x + 8.0, ir.y + (ir.h - line) / 2.0, label_w, line),
                                &label,
                                if item.selected { t.accent } else { fg },
                            );
                            if detail_w > 0.0 {
                                let detail = ctx.fit_text(&item.detail, detail_w, s);
                                ctx.scene.text_aligned(
                                    Rect::new(
                                        ir.right() - right_w - detail_w,
                                        ir.y + (ir.h - line) / 2.0,
                                        detail_w,
                                        line,
                                    ),
                                    s,
                                    t.text_secondary,
                                    Align::Right,
                                    detail,
                                );
                            }
                            let ar = Rect::new(ir.right() - 100.0, ir.y + 3.0, 94.0, ir.h - 6.0);
                            match (&item.badge, action_label) {
                                // The current choice shows its badge ("IN USE") instead of a
                                // button that would do nothing.
                                (Some(badge), al)
                                    if item.selected
                                        && al.is_none_or(|a| a == "USE" || a == "CONNECT") =>
                                {
                                    ctx.scene.text_aligned(
                                        ar,
                                        ctx.small(),
                                        t.accent,
                                        Align::Center,
                                        badge.clone(),
                                    );
                                }
                                (_, Some(al)) => {
                                    ctx.button(
                                        ar,
                                        al,
                                        HitTarget::OverlayItem(
                                            hit_id(control.id, PART_ACTION)
                                                + i as u32 * 0x0100_0000,
                                        ),
                                        false,
                                        control.enabled,
                                    );
                                }
                                _ => {}
                            }
                            ly += line * 1.5 + 2.0;
                        }
                    }
                }
                // Keyboard hints for focused adjustable controls
                if focused
                    && matches!(
                        control.kind,
                        ControlKind::Slider { .. } | ControlKind::Choice { .. }
                    )
                {
                    // In the label column's free space (it overlapped the value before).
                    let label_room =
                        label_w - 12.0 - control.label.chars().count() as f32 * ctx.char_w();
                    if label_room > ctx.char_w() * 12.0 {
                        let s = ctx.small();
                        ctx.scene.text_aligned(
                            Rect::new(r.x, r.y + (row_h - line) / 2.0, label_w - 12.0, line),
                            s,
                            t.text_dim,
                            Align::Right,
                            "← → adjust",
                        );
                    }
                    let _ = (PART_DEC, PART_INC);
                }
            }
            y += height;
        }
        y += line * 0.5;
    }
}

/// A slider's value as shown next to it, with as many decimals as its step needs: a 0.25 step
/// shows "1.25x", not "1x", and a 0.1 step shows "-0.3", not "-0" or "0".
pub fn slider_text(value: f32, step: f32, unit: &str) -> String {
    let decimals = if step > 0.0 && step < 1.0 {
        let mut d = 0;
        let mut s = step;
        while d < 3 && (s - s.round()).abs() > 1e-3 {
            s *= 10.0;
            d += 1;
        }
        d
    } else {
        0
    };
    let mut text = format!("{value:.decimals$}");
    // "-0" / "-0.0" for a value that is zero after rounding.
    if text.starts_with('-') && text[1..].chars().all(|c| c == '0' || c == '.') {
        text.remove(0);
    }
    text + unit
}

/// Width of one character of a choice chip's label: the UI font's (measured), never less than
/// the terminal cell. Sizing chips by the terminal cell cut labels short ("transpare…") because
/// the UI font is larger.
pub fn chip_unit(m: &crate::layout::Metrics) -> f32 {
    m.cell_w.max(m.ui_upper_w).max(m.ui_lower_w)
}

fn chip_width(option: &str, cell_w: f32) -> f32 {
    // Full cell width: with a monospace UI font 0.9 cut every label short ("ProtonVPN-…").
    (option.chars().count() as f32 * cell_w).round() + 18.0
}

/// Rows a choice control's chips wrap onto, using the same flow as the drawing code.
fn choice_rows(options: &[String], value_w: f32, cell_w: f32) -> usize {
    let mut rows = 1;
    let mut x = 0.0;
    for opt in options {
        let w = chip_width(opt, cell_w);
        if x + w > value_w && x > 0.0 {
            rows += 1;
            x = 0.0;
        }
        x += w + 6.0;
    }
    rows
}

/// Long labels wrap instead of being cut off at the value column.
fn draw_label(ctx: &mut Ctx, rect: Rect, text: &str, color: crate::geometry::Color) {
    let cw = ctx.char_w();
    if text.chars().count() as f32 * cw <= rect.w {
        ctx.label(rect, text, color);
        return;
    }
    let lines = label_lines(text, rect.w, cw);
    let size = ctx.font();
    let lh = (size * 1.4).round();
    // Centre the block on the row's first line position, growing downwards.
    let r = Rect::new(
        rect.x,
        rect.y - (lh - rect.h).max(0.0) / 2.0,
        rect.w,
        lh * lines as f32,
    );
    ctx.scene.paragraph(r, size, color, text.to_string());
}

/// Lines a label needs in `width` with `cw` per character.
fn label_lines(text: &str, width: f32, cw: f32) -> usize {
    let cols = (width / cw.max(1.0)).floor().max(8.0) as usize;
    let mut lines = 1;
    let mut col = 0;
    for word in text.split_whitespace() {
        let n = word.chars().count();
        if col > 0 && col + 1 + n > cols {
            lines += 1;
            col = n;
        } else {
            col += if col > 0 { 1 + n } else { n };
        }
    }
    lines
}

pub fn control_height(
    control: &crate::form::Control,
    line: f32,
    row_h: f32,
    value_w: f32,
    cell_w: f32,
) -> f32 {
    // The label column is 42% of the form width (see `draw_form`).
    let label_w = (value_w + 16.0) * 0.42 / 0.58 - 6.0;
    let lines = match &control.kind {
        ControlKind::Separator | ControlKind::Note(_) | ControlKind::List { .. } => 1,
        _ => label_lines(&control.label, label_w, cell_w * 1.08),
    };
    let label_h = if lines > 1 {
        lines as f32 * line * 1.05 + (row_h - line) * 0.6
    } else {
        0.0
    };
    let h = match &control.kind {
        ControlKind::Separator => line * 0.8,
        ControlKind::Note(text) => {
            // Notes span the whole form width in the small font.
            let width = (value_w + 16.0) / 0.58 - 12.0;
            let cols = (width / (cell_w * 0.95)).floor().max(20.0) as usize;
            let lines: usize = text
                .lines()
                .map(|l| l.chars().count().div_ceil(cols).max(1))
                .sum();
            lines.max(1) as f32 * line * 1.2 + 8.0
        }
        ControlKind::List { items, .. } => {
            line + 6.0 + items.len().max(1) as f32 * (line * 1.5 + 2.0) + 6.0
        }
        ControlKind::Choice { options, .. } => {
            row_h + (choice_rows(options, value_w, cell_w) - 1) as f32 * line * 1.5
        }
        _ => row_h,
    };
    h.max(label_h)
}

/// Total form height, used for scroll clamping.
/// Scroll offset of the section titled `title` (its heading at the top of the area).
pub fn section_y(
    forms: &TabbedForms,
    title: &str,
    line: f32,
    value_w: f32,
    cell_w: f32,
) -> Option<f32> {
    let row_h = line * 1.9;
    let mut h = 0.0;
    for section in &forms.form.sections {
        if section.title == title {
            return Some(h);
        }
        if !section.title.is_empty() {
            h += line * 1.6;
        }
        for c in &section.controls {
            h += control_height(c, line, row_h, value_w, cell_w);
        }
        h += line * 0.5;
    }
    None
}

pub fn form_height(forms: &TabbedForms, line: f32, value_w: f32, cell_w: f32) -> f32 {
    let row_h = line * 1.9;
    let mut h = 0.0;
    for section in &forms.form.sections {
        if !section.title.is_empty() {
            h += line * 1.6;
        }
        for c in &section.controls {
            h += control_height(c, line, row_h, value_w, cell_w);
        }
        h += line * 0.5;
    }
    h
}

#[cfg(test)]
mod tests {
    use super::*;

    fn themes() -> Vec<String> {
        [
            "amber",
            "apollo",
            "blade",
            "cyborg",
            "horizon",
            "interstellar",
            "matrix",
            "navy",
            "nord",
            "purple",
            "red",
            "tron",
        ]
        .iter()
        .map(|s| s.to_string())
        .collect()
    }

    #[test]
    fn slider_text_shows_the_step_decimals() {
        assert_eq!(slider_text(1.25, 0.25, "x"), "1.25x");
        assert_eq!(slider_text(1.5, 0.25, "x"), "1.50x");
        assert_eq!(slider_text(-0.3, 0.1, ""), "-0.3");
        assert_eq!(slider_text(0.3 + 1e-6, 0.1, ""), "0.3");
        assert_eq!(slider_text(-0.00000005, 0.1, ""), "0.0");
        assert_eq!(slider_text(4500.0, 100.0, " K"), "4500 K");
        assert_eq!(slider_text(50.4, 1.0, "%"), "50%");
        assert_eq!(slider_text(7.0, 0.0, ""), "7");
    }

    /// The reserved height must fit every wrapped row, or chips overlap the next control.
    #[test]
    fn choice_height_covers_all_wrapped_rows() {
        let (line, row_h, cell_w) = (18.0, 18.0 * 1.9, 8.4);
        for value_w in [240.0, 380.0, 520.0, 900.0] {
            let rows = choice_rows(&themes(), value_w, cell_w);
            let control = crate::form::Control::new(
                1,
                "Theme",
                ControlKind::Choice {
                    options: themes(),
                    selected: 0,
                },
            );
            let h = control_height(&control, line, row_h, value_w, cell_w);
            let last_row_bottom =
                (row_h - line * 1.3) / 2.0 + (rows - 1) as f32 * line * 1.5 + line * 1.3;
            assert!(
                h >= last_row_bottom,
                "width {value_w}: {rows} rows need {last_row_bottom}, got {h}"
            );
        }
        assert_eq!(choice_rows(&themes(), 380.0, 8.4), 3);
        assert_eq!(choice_rows(&themes(), 2000.0, 8.4), 1);
    }
}
