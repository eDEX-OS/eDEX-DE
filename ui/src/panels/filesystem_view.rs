//! Filesystem panel drawing.

use crate::{
    filesystem::{format_size, icon_for_entry},
    geometry::{with_alpha, Rect},
    hit::HitTarget,
    state::{PanelFocus, ShellState},
    widgets::Ctx,
};

/// The panel title (with a dot while the panel has keyboard focus).
pub fn title(state: &ShellState) -> &'static str {
    if state.focus == PanelFocus::Filesystem && state.shell_focused {
        "FILESYSTEM ●"
    } else {
        "FILESYSTEM"
    }
}

pub fn draw(ctx: &mut Ctx, rect: Rect, state: &ShellState) {
    let inner = ctx.frame(rect, Some(title(state)));
    draw_in(ctx, rect, inner, state);
}

/// The panel contents inside a frame drawn by the caller (`rect` is the whole frame, `inner`
/// its content area); the "FILES" button sits at the right end of the frame header.
pub fn draw_in(ctx: &mut Ctx, rect: Rect, inner: Rect, state: &ShellState) {
    let t = ctx.theme;
    let focused = state.focus == PanelFocus::Filesystem && state.shell_focused;
    ctx.hits.push(rect, HitTarget::FilesystemArea);
    let line = ctx.line();
    // "FILES" in the frame header opens the Files tab (ranger) in a terminal tab here.
    // The frame header bar is one line high (plus the rule under it).
    let head_h = line + 3.0;
    let ranger = Rect::new(rect.right() - 74.0, rect.y + 1.0, 70.0, head_h);
    ctx.scene.fill(ranger, with_alpha(t.border, 0.14));
    ctx.scene.text_aligned(
        Rect::new(ranger.x, ranger.y + (ranger.h - line) / 2.0, ranger.w, line),
        ctx.small(),
        t.border,
        crate::scene::Align::Center,
        "FILES ▸",
    );
    ctx.hits.push(ranger, HitTarget::FsRanger);
    let fs = &state.filesystem;

    // Breadcrumbs
    let crumbs = fs.breadcrumbs();
    let mut x = inner.x;
    let crumb_y = inner.y;
    let cw = ctx.metrics.cell_w * 0.9;
    let max_x = inner.right();
    // Show only the trailing crumbs that fit.
    let mut widths: Vec<f32> = crumbs
        .iter()
        .map(|c| (c.chars().count() as f32 * cw).round() + 10.0)
        .collect();
    let mut start = 0;
    while start < crumbs.len() && widths[start..].iter().sum::<f32>() + 20.0 > inner.w {
        start += 1;
    }
    if start > 0 {
        ctx.label_small(Rect::new(x, crumb_y, 16.0, line), "…", t.text_dim);
        x += 16.0;
    }
    for (i, crumb) in crumbs.iter().enumerate().skip(start) {
        let w = widths[i].min(max_x - x);
        if w <= 0.0 {
            break;
        }
        let r = Rect::new(x, crumb_y, w, line);
        let last = i + 1 == crumbs.len();
        ctx.scene
            .fill_rounded(r, with_alpha(t.border, if last { 0.25 } else { 0.1 }), 2.0);
        ctx.label_small(
            Rect::new(r.x + 5.0, r.y, r.w - 5.0, line),
            crumb,
            if last {
                t.text_primary
            } else {
                t.text_secondary
            },
        );
        ctx.hits.push(r, HitTarget::FsBreadcrumb(i));
        x += w + 4.0;
    }
    widths.clear();

    let list = Rect::new(inner.x, crumb_y + line + 6.0, inner.w, inner.h - line - 6.0);
    ctx.scene
        .hline(list.x, list.y - 3.0, list.w, with_alpha(t.border, 0.3));
    let row_h = line;
    let rows = (list.h / row_h).floor().max(1.0) as usize;
    // Scrolling and selection follow what fits here (see `FilesystemPanel::rows`).
    fs.view_rows.set(rows);

    if let Some(err) = &fs.error {
        ctx.scene.paragraph(
            list,
            ctx.metrics.ui_font,
            t.error,
            format!("cannot read directory: {err}"),
        );
        return;
    }

    if fs.drop_target == Some(None) {
        // Dropping here copies into the folder shown.
        ctx.scene.fill(list, with_alpha(t.accent, 0.08));
        ctx.scene.stroke(list, t.accent, 2.0);
    }
    let selected_visible = fs.selected_visible_index();
    let mut y = list.y;
    for (i, entry) in fs.visible_entries().iter().enumerate() {
        if y + row_h > list.bottom() + 0.5 {
            break;
        }
        let r = Rect::new(list.x, y, list.w, row_h);
        let selected = selected_visible == Some(i);
        if fs.marked.contains(&entry.path) {
            ctx.scene.fill(r, with_alpha(t.accent, 0.16));
            ctx.scene
                .fill(Rect::new(r.right() - 3.0, r.y, 3.0, r.h), t.accent);
        }
        if fs.drop_target == Some(Some(i)) {
            // Files dragged onto this folder land inside it.
            ctx.scene.fill(r, with_alpha(t.accent, 0.3));
            ctx.scene.stroke(r, t.accent, 1.0);
        }
        if selected {
            ctx.scene
                .fill(r, with_alpha(t.border, if focused { 0.28 } else { 0.14 }));
            ctx.scene.fill(Rect::new(r.x, r.y, 2.0, r.h), t.border);
        }
        ctx.hits.push(r, HitTarget::FsEntry(i));
        let icon = icon_for_entry(entry);
        let color = if entry.is_dir {
            t.border
        } else if entry.is_hidden {
            t.text_dim
        } else {
            t.text_primary
        };
        let size_text = entry.size.map(format_size).unwrap_or_default();
        let size_w = (size_text.chars().count() as f32 * cw).round() + 4.0;
        ctx.label_small(
            Rect::new(r.x + 6.0, r.y, 18.0, row_h),
            icon,
            if entry.is_dir {
                t.border
            } else {
                t.text_secondary
            },
        );
        ctx.label_small(
            Rect::new(r.x + 24.0, r.y, (r.w - 28.0 - size_w).max(10.0), row_h),
            &entry.name,
            color,
        );
        if !size_text.is_empty() {
            let s = ctx.small();
            ctx.scene.text_aligned(
                Rect::new(r.right() - size_w - 4.0, r.y, size_w, row_h),
                s,
                t.text_dim,
                crate::scene::Align::Right,
                size_text,
            );
        }
        y += row_h;
        // The right-click menu opens inline under its row and pushes the rows below down
        // (text is drawn above every fill, so nothing may sit under it).
        if let Some(menu) = fs.menu.as_ref().filter(|m| m.row == i) {
            y = draw_menu(
                ctx,
                Rect::new(list.x, y, list.w, list.bottom() - y),
                menu,
                line,
            );
        }
    }
    if fs.entries.is_empty() {
        ctx.label_small(
            Rect::new(list.x + 6.0, list.y, list.w, row_h),
            "(empty)",
            t.text_dim,
        );
    }
    // Scroll indicator
    if fs.entries.len() > rows {
        let track = Rect::new(list.right() - 3.0, list.y, 3.0, list.h);
        ctx.scene.fill(track, with_alpha(t.border, 0.15));
        let frac_h = (rows as f32 / fs.entries.len() as f32).clamp(0.05, 1.0);
        let frac_y = fs.scroll_offset as f32 / fs.entries.len() as f32;
        ctx.scene.fill(
            Rect::new(track.x, track.y + track.h * frac_y, 3.0, track.h * frac_h),
            with_alpha(t.border, 0.7),
        );
    }
}

/// The FILESYSTEM context menu in `area` (from its top); returns the y below it.
fn draw_menu(ctx: &mut Ctx, area: Rect, menu: &crate::filesystem::FsMenu, line: f32) -> f32 {
    let t = ctx.theme;
    let item_h = line + 4.0;
    let mh = (item_h * menu.items.len() as f32 + 4.0).min(area.h.max(0.0));
    let mr = Rect::new(area.x + 20.0, area.y + 2.0, (area.w - 24.0).max(40.0), mh);
    ctx.scene.panel(mr, t.panel_bg, t.border, 1.0, 0.4);
    for (k, item) in menu.items.iter().enumerate() {
        let r = Rect::new(
            mr.x + 2.0,
            mr.y + 2.0 + k as f32 * item_h,
            mr.w - 4.0,
            item_h,
        );
        if r.bottom() > mr.bottom() + 0.5 {
            break;
        }
        let c = if *item == crate::filesystem::FsMenuItem::SendToPhone {
            t.accent
        } else {
            t.text_primary
        };
        ctx.label_small(
            Rect::new(r.x + 8.0, r.y + 2.0, r.w - 12.0, line),
            item.label(),
            c,
        );
        ctx.hits.push(r, HitTarget::FsMenu(k));
    }
    mr.bottom() + 4.0
}
