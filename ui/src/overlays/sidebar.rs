//! Desktop-mode sidebars, the drop-down terminal and the keybind cheatsheet.

use chrono::{Datelike, Local, NaiveDate};

use crate::{
    geometry::{with_alpha, Rect},
    hit::{HitTarget, SidebarItem},
    panels::{bar::glyph, filesystem_view, sysinfo, terminal_view},
    scene::{Align, RectKind},
    state::ShellState,
    widgets::Ctx,
};

/// Quick toggles in the right sidebar, in order: (id, label, glyph).
pub const QUICK_TOGGLES: [(&str, &str, &str); 8] = [
    ("wifi", "Wi-Fi", "\u{f05a9}"),
    ("bluetooth", "Bluetooth", "\u{f00af}"),
    ("dnd", "Do not disturb", "\u{f009b}"),
    ("night", "Night light", "\u{f0594}"),
    ("idle", "Keep awake", "\u{f0176}"),
    ("airplane", "Airplane", "\u{f001d}"),
    ("profile", "Power profile", "\u{f0e1b}"),
    ("record", "Record screen", "\u{f044a}"),
];

fn bar_offset(state: &ShellState, screen: Rect) -> (f32, f32) {
    let bar = crate::panels::bar::height(state);
    if state.look.bar_bottom {
        (screen.y, screen.h - bar)
    } else {
        (screen.y + bar, screen.h - bar)
    }
}

/// The panel rect for a sidebar on the left or right.
pub fn panel_rect(state: &ShellState, screen: Rect, left: bool) -> Rect {
    let (y, h) = bar_offset(state, screen);
    let m = (state.metrics.line * 0.5).round();
    let w = (screen.w * 0.27)
        .clamp(340.0, 520.0)
        .min(screen.w - 2.0 * m);
    let x = if left {
        screen.x + m
    } else {
        screen.right() - w - m
    };
    Rect::new(x, y + m, w, h - 2.0 * m).round()
}

/// Panel background in the preset's style; returns the content rect.
fn panel(ctx: &mut Ctx, state: &ShellState, rect: Rect, title: &str) -> Rect {
    let t = ctx.theme;
    let look = &state.look;
    if look.radius >= 4.0 {
        ctx.scene.fill_rounded(
            rect,
            with_alpha(t.panel_bg, look.panel_opacity),
            look.radius,
        );
        if look.border_width > 0.0 {
            ctx.scene.panel(
                rect,
                [0.0; 4],
                with_alpha(t.border, 0.45),
                look.border_width,
                look.glow * 0.5,
            );
        }
        let pad = look.radius.max(10.0);
        let head = Rect::new(rect.x + pad, rect.y + 6.0, rect.w - 2.0 * pad, ctx.line());
        ctx.scene
            .text_bold(head, ctx.small(), t.border, Align::Left, title);
        Rect::new(
            rect.x + pad,
            head.bottom() + 6.0,
            rect.w - 2.0 * pad,
            rect.bottom() - head.bottom() - 6.0 - pad,
        )
    } else {
        ctx.frame(rect, Some(title))
    }
}

pub fn draw_left(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let line = ctx.line();
    ctx.hits.push(screen, HitTarget::OverlayClose);
    let rect = panel_rect(state, screen, true);
    ctx.hits.push(rect, HitTarget::Sidebar(SidebarItem::Panel));
    let inner = panel(ctx, state, rect, "SYSTEM  //  SUPER+A");
    let tabs = &state.look.left_sidebar;
    if tabs.is_empty() {
        return;
    }
    let active = state.left_tab.min(tabs.len() - 1);
    let tab_h = (line * 1.4).round();
    let tw = inner.w / tabs.len() as f32;
    for (i, name) in tabs.iter().enumerate() {
        let r = Rect::new(inner.x + i as f32 * tw, inner.y, tw - 4.0, tab_h);
        ctx.chip(
            r,
            &name.to_ascii_uppercase(),
            i == active,
            HitTarget::Sidebar(SidebarItem::Tab(i)),
        );
    }
    let body = Rect::new(
        inner.x,
        inner.y + tab_h + 8.0,
        inner.w,
        inner.h - tab_h - 8.0,
    );
    match tabs[active].as_str() {
        "sysmon" => sysinfo::draw(ctx, body, state),
        "files" => filesystem_view::draw(ctx, body, state),
        "terminal" => terminal_view::draw(ctx, body, state),
        "notifications" => crate::overlays::notifications::draw_list(ctx, body, state),
        "calendar" => calendar(ctx, body, state),
        "media" => media(ctx, body, state),
        "quick-toggles" => toggles(ctx, body, state),
        _ => crate::overlays::aetheris::draw_chat(ctx, body, state),
    }
}

pub fn draw_right(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let line = ctx.line();
    ctx.hits.push(screen, HitTarget::OverlayClose);
    let rect = panel_rect(state, screen, false);
    ctx.hits.push(rect, HitTarget::Sidebar(SidebarItem::Panel));
    let inner = panel(ctx, state, rect, "CONTROL  //  SUPER+N");
    let mut y = inner.y;
    let widgets = state.look.right_sidebar.clone();
    // Fixed-height widgets first; flexible ones (notifications, system, files, …) share the rest.
    let fixed = |w: &str| -> Option<f32> {
        match w {
            "quick-toggles" => Some(line * 2.2 * 2.0 + line * 2.6 + 8.0),
            "calendar" => Some(line * 9.0),
            "media" => Some(if state.media.is_some() {
                line * 4.0
            } else {
                0.0
            }),
            _ => None,
        }
    };
    let gaps = 10.0 * widgets.len().saturating_sub(1) as f32;
    let fixed_total: f32 = widgets.iter().filter_map(|w| fixed(w)).sum();
    let flexible = widgets.iter().filter(|w| fixed(w).is_none()).count().max(1);
    let flex_h = ((inner.h - fixed_total - gaps) / flexible as f32).max(line * 4.0);
    for w in &widgets {
        let remaining = inner.bottom() - y;
        let h = fixed(w).unwrap_or(flex_h).min(remaining);
        if h <= 0.0 {
            continue;
        }
        let r = Rect::new(inner.x, y, inner.w, h);
        match w.as_str() {
            "quick-toggles" => toggles(ctx, r, state),
            "notifications" => crate::overlays::notifications::draw_list(ctx, r, state),
            "calendar" => calendar(ctx, r, state),
            "media" => media(ctx, r, state),
            "sysmon" => sysinfo::draw(ctx, r, state),
            "files" => filesystem_view::draw(ctx, r, state),
            "aetheris" => crate::overlays::aetheris::draw_chat(ctx, r, state),
            _ => {}
        }
        y += h + 10.0;
        if y >= inner.bottom() {
            break;
        }
    }
}

/// Quick toggles and the volume / brightness sliders.
pub fn toggles(ctx: &mut Ctx, r: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let s = &state.status;
    let on = [
        s.wifi_on,
        s.bluetooth_on,
        s.dnd,
        s.night_light,
        s.idle_inhibit,
        s.airplane,
        s.power_profile != "balanced" && !s.power_profile.is_empty(),
        s.recording,
    ];
    let cols = 4;
    let gap = 6.0;
    let cw = (r.w - gap * (cols - 1) as f32) / cols as f32;
    let ch = line * 2.2;
    for (i, (id, label, g)) in QUICK_TOGGLES.iter().enumerate() {
        let (cx, cy) = ((i % cols) as f32, (i / cols) as f32);
        let cell = Rect::new(r.x + cx * (cw + gap), r.y + cy * (ch + gap), cw, ch);
        let active = on[i];
        let fill = if active {
            with_alpha(t.border, 0.28)
        } else {
            with_alpha(t.border, 0.06)
        };
        ctx.scene
            .fill_rounded(cell, fill, state.look.radius.min(ch / 2.0));
        if active {
            ctx.scene.stroke(cell, with_alpha(t.border, 0.7), 1.0);
        }
        let text = if *id == "profile" && !s.power_profile.is_empty() {
            s.power_profile.to_ascii_uppercase()
        } else {
            label.to_ascii_uppercase()
        };
        ctx.scene.text_aligned(
            Rect::new(cell.x, cell.y + 2.0, cell.w, line),
            ctx.font(),
            if active { t.border } else { t.text_secondary },
            Align::Center,
            g.to_string(),
        );
        ctx.scene.text_aligned(
            Rect::new(cell.x + 2.0, cell.y + line, cell.w - 4.0, line),
            (ctx.small() * 0.85).round(),
            if active { t.text_primary } else { t.text_dim },
            Align::Center,
            text,
        );
        ctx.hits
            .push(cell, HitTarget::Sidebar(SidebarItem::Toggle(i)));
    }
    // Sliders.
    let sy = r.y + 2.0 * (ch + gap) + 4.0;
    let sh = line * 1.1;
    let rows = [
        (
            glyph::VOLUME,
            s.volume.map(|v| v as f32 / 100.0),
            SidebarItem::VolumeSlider,
        ),
        (
            glyph::BRIGHTNESS,
            s.brightness.map(|v| v as f32 / 100.0),
            SidebarItem::BrightnessSlider,
        ),
    ];
    for (i, (g, frac, item)) in rows.iter().enumerate() {
        let y = sy + i as f32 * (sh + 4.0);
        ctx.label(Rect::new(r.x, y, line * 1.5, sh), g, t.text_secondary);
        let track = Rect::new(r.x + line * 1.6, y + sh * 0.3, r.w - line * 1.6, sh * 0.4);
        let f = frac.unwrap_or(0.0).clamp(0.0, 1.0);
        ctx.scene.bar(
            track,
            f,
            with_alpha(t.border, 0.15),
            if frac.is_some() { t.border } else { t.text_dim },
        );
        ctx.hits.push(
            Rect::new(track.x, y, track.w, sh),
            HitTarget::Sidebar(*item),
        );
    }
}

/// The active media player with its controls (nothing without a player).
pub fn media(ctx: &mut Ctx, r: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let Some(m) = &state.media else {
        return;
    };
    ctx.scene
        .fill_rounded(r, with_alpha(t.border, 0.06), state.look.radius);
    // Album art on the left when the player provides it; the text moves over.
    let art = m.art.as_ref().and_then(|k| state.icons.get(k));
    let side = (r.h - 8.0).min(line * 3.6).max(0.0);
    let tx = if let Some(img) = art {
        let ar = Rect::new(r.x + 4.0, r.y + 4.0, side, side);
        ctx.scene.image(
            ar,
            img,
            crate::scene::ImageOptions::icon().radius(state.look.radius.min(6.0)),
        );
        r.x + side + 12.0
    } else {
        r.x + 8.0
    };
    let tw = r.right() - 8.0 - tx;
    let title = ctx.fit_text(&m.title, tw, ctx.font());
    ctx.scene.text_bold(
        Rect::new(tx, r.y + 4.0, tw, line),
        ctx.font(),
        t.text_primary,
        Align::Left,
        title,
    );
    let sub = ctx.fit_text(&format!("{}  ·  {}", m.artist, m.player), tw, ctx.small());
    ctx.label_small(
        Rect::new(tx, r.y + 4.0 + line, tw, line),
        &sub,
        t.text_secondary,
    );
    if let (Some(p), Some(len)) = (m.position, m.length) {
        if len > 0.0 {
            let fmt = |s: f64| format!("{}:{:02}", (s / 60.0) as u32, (s % 60.0) as u32);
            ctx.scene.text_aligned(
                Rect::new(tx, r.y + line * 1.9, tw, line),
                ctx.small(),
                t.text_dim,
                Align::Right,
                format!("{} / {}", fmt(p), fmt(len)),
            );
            ctx.scene.bar(
                Rect::new(tx, r.y + line * 2.2, tw * 0.7, 3.0),
                (p / len) as f32,
                with_alpha(t.border, 0.15),
                t.border,
            );
        }
    }
    let bw = line * 2.0;
    let by = r.y + line * 2.6;
    let bx = tx + (r.right() - tx - bw * 3.0 - 16.0) / 2.0;
    // Buttons the player does not support stay in place (stable layout) but are dimmed and
    // not clickable.
    for (i, (g, item, enabled)) in [
        (glyph::PREV, SidebarItem::MediaPrev, m.can_prev),
        (
            if m.playing { glyph::PAUSE } else { glyph::PLAY },
            SidebarItem::MediaToggle,
            m.can_toggle,
        ),
        (glyph::NEXT, SidebarItem::MediaNext, m.can_next),
    ]
    .into_iter()
    .enumerate()
    {
        let b = Rect::new(bx + i as f32 * (bw + 8.0), by, bw, line * 1.2);
        let color = if enabled {
            t.border
        } else {
            with_alpha(t.text_dim, 0.4)
        };
        ctx.scene
            .text_aligned(b, ctx.font(), color, Align::Center, g.to_string());
        if enabled {
            ctx.hits.push(b, HitTarget::Sidebar(item));
        }
    }
}

/// Month grid (Monday first) for `offset` months from today.
pub fn month_grid(today: NaiveDate, offset: i32) -> (String, Vec<Option<u32>>) {
    let total = today.year() * 12 + today.month0() as i32 + offset;
    let (y, m) = (total.div_euclid(12), total.rem_euclid(12) as u32 + 1);
    let first = NaiveDate::from_ymd_opt(y, m, 1).unwrap_or(today);
    let next = if m == 12 {
        NaiveDate::from_ymd_opt(y + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(y, m + 1, 1)
    }
    .unwrap_or(first);
    let days = (next - first).num_days() as u32;
    let lead = first.weekday().num_days_from_monday() as usize;
    let mut cells = vec![None; lead];
    cells.extend((1..=days).map(Some));
    (
        first.format("%B %Y").to_string().to_ascii_uppercase(),
        cells,
    )
}

/// Month calendar with previous / next buttons.
pub fn calendar(ctx: &mut Ctx, r: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    let today = Local::now().date_naive();
    let (title, cells) = month_grid(today, state.calendar_offset);
    let head = Rect::new(r.x, r.y, r.w, line * 1.2);
    ctx.scene
        .text_bold(head, ctx.small(), t.border, Align::Center, title);
    let prev = Rect::new(r.x, r.y, line * 1.5, line * 1.2);
    let next = Rect::new(r.right() - line * 1.5, r.y, line * 1.5, line * 1.2);
    ctx.scene
        .text_aligned(prev, ctx.small(), t.text_secondary, Align::Center, "‹");
    ctx.scene
        .text_aligned(next, ctx.small(), t.text_secondary, Align::Center, "›");
    ctx.hits
        .push(prev, HitTarget::Sidebar(SidebarItem::CalendarPrev));
    ctx.hits
        .push(next, HitTarget::Sidebar(SidebarItem::CalendarNext));
    let cw = r.w / 7.0;
    let ch = ((r.h - line * 2.4) / 6.0).min(line * 1.2);
    for (i, d) in ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        .iter()
        .enumerate()
    {
        ctx.scene.text_aligned(
            Rect::new(r.x + i as f32 * cw, r.y + line * 1.2, cw, line),
            (ctx.small() * 0.85).round(),
            t.text_dim,
            Align::Center,
            d.to_string(),
        );
    }
    let is_this_month = state.calendar_offset == 0;
    for (i, c) in cells.iter().enumerate() {
        let Some(day) = c else {
            continue;
        };
        let (col, row) = ((i % 7) as f32, (i / 7) as f32);
        let cell = Rect::new(r.x + col * cw, r.y + line * 2.3 + row * ch, cw, ch);
        let today_cell = is_this_month && *day == today.day();
        if today_cell {
            let d = ch.min(cw) * 0.95;
            ctx.scene.shape(
                RectKind::Hexagon,
                cell.centered(d, d),
                with_alpha(t.border, 0.85),
                t.border,
                1.0,
            );
        }
        ctx.scene.text_aligned(
            Rect::new(cell.x, cell.y + (ch - line) / 2.0, cell.w, line),
            ctx.small(),
            if today_cell {
                t.background
            } else if col >= 5.0 {
                t.text_secondary
            } else {
                t.text_primary
            },
            Align::Center,
            day.to_string(),
        );
    }
}

/// The drop-down terminal (desktop mode), under the bar.
pub fn draw_terminal(ctx: &mut Ctx, screen: Rect, state: &ShellState, rect: Rect) {
    ctx.hits.push(screen, HitTarget::OverlayClose);
    ctx.hits.push(rect, HitTarget::OverlayPanel);
    let t = ctx.theme;
    if state.look.radius >= 4.0 {
        ctx.scene
            .fill_rounded(rect, with_alpha(t.background, 0.96), state.look.radius);
    } else {
        ctx.scene.fill(rect, t.background);
    }
    terminal_view::draw(ctx, rect, state);
}

/// Keybind cheatsheet (SUPER+/).
pub const CHEATSHEET: [(&str, &str); 30] = [
    ("SUPER", "Launcher (tap)"),
    ("SUPER+Space", "Launcher"),
    ("SUPER+A", "Left sidebar: Aetheris, system, files"),
    ("SUPER+N", "Right sidebar: toggles, notifications, calendar"),
    ("SUPER+`", "Drop-down terminal"),
    ("SUPER+Tab", "Overview (ALT+Tab: cycle windows)"),
    ("SUPER+/", "This cheatsheet"),
    ("SUPER+,", "Settings"),
    ("SUPER+P", "Privacy panel"),
    ("SUPER+Escape", "Power menu"),
    ("SUPER+SHIFT+L", "Lock"),
    ("SUPER+Return", "eDEX terminal"),
    ("SUPER+E", "Files (Dolphin)"),
    ("SUPER+ALT+E", "ranger in a terminal tab"),
    ("SUPER+B", "Browser"),
    ("SUPER+Q", "Close window"),
    ("SUPER+V", "Float / tile window"),
    ("SUPER+F", "Maximize"),
    ("SUPER+SHIFT+F", "Fullscreen"),
    ("SUPER+M", "Minimize"),
    ("SUPER+H/J/K/L", "Focus (SHIFT: move, CTRL: resize)"),
    ("SUPER+1..0", "Workspace (SHIFT: move window)"),
    ("SUPER+S", "Scratchpad (ALT+S: send window)"),
    ("SUPER+SHIFT+V", "Clipboard history"),
    ("SUPER+.", "Emoji picker"),
    ("SUPER+SHIFT+S", "Region screenshot to clipboard"),
    ("Print", "Screenshot to ~/Pictures/Screenshots"),
    ("SUPER+SHIFT+R", "Start / stop screen recording"),
    ("SUPER+CTRL+P", "Next look preset"),
    ("SUPER+SHIFT+D", "Dictate to Aetheris (push again to stop)"),
];

pub fn draw_cheatsheet(ctx: &mut Ctx, screen: Rect, _state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.backdrop(screen);
    let rows = CHEATSHEET.len().div_ceil(2);
    let w = (screen.w * 0.7).clamp(600.0, 1100.0);
    let h = line * 1.25 * rows as f32 + line * 3.0;
    let panel = screen.centered(w, h.min(screen.h - 40.0)).round();
    let inner = ctx.frame(panel, Some("KEYS  //  SUPER+/ or Escape to close"));
    ctx.hits.push(screen, HitTarget::OverlayClose);
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    let colw = inner.w / 2.0;
    for (i, (k, d)) in CHEATSHEET.iter().enumerate() {
        let (col, row) = ((i / rows) as f32, (i % rows) as f32);
        let y = inner.y + row * line * 1.25;
        let x = inner.x + col * colw;
        ctx.scene.text_bold(
            Rect::new(x, y, colw * 0.38, line),
            ctx.small(),
            t.border,
            Align::Left,
            k.to_string(),
        );
        ctx.label_small(
            Rect::new(x + colw * 0.38, y, colw * 0.6, line),
            d,
            t.text_secondary,
        );
    }
}

/// Popup for a tray item's menu, under the bar at the right.
pub fn draw_tray_menu(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.hits.push(screen, HitTarget::OverlayClose);
    let Some(menu) = &state.tray_menu else {
        return;
    };
    let row_h = (line * 1.35).round();
    let rows = menu.rows.len() + usize::from(menu.nested);
    let w = (ctx.metrics.cell_w * 34.0).clamp(220.0, 420.0);
    let h = row_h * rows as f32 + line * 1.6 + 12.0;
    let (bar_y, _) = bar_offset(state, screen);
    let y = if state.look.bar_bottom {
        screen.bottom() - crate::panels::bar::height(state) - h - 6.0
    } else {
        bar_y + 6.0
    };
    let panel = match menu.anchor {
        Some((ax, top)) => {
            let y = if top >= 0.0 {
                top + 6.0
            } else {
                screen.bottom() + top - 6.0 - h
            };
            let x = (ax - w / 2.0).clamp(screen.x + 8.0, screen.right() - w - 8.0);
            Rect::new(x, y.max(screen.y + 4.0), w, h.min(screen.h - 20.0))
        }
        None => Rect::new(screen.right() - w - 12.0, y, w, h.min(screen.h - 20.0)),
    }
    .round();
    ctx.hits.push(panel, HitTarget::OverlayPanel);
    let inner = panel_frame(ctx, state, panel, &menu.title.to_ascii_uppercase());
    let mut ry = inner.y;
    if menu.nested {
        let r = Rect::new(inner.x, ry, inner.w, row_h);
        ctx.row(r, false, HitTarget::OverlayItem(u32::MAX));
        ctx.label(
            Rect::new(r.x + 6.0, r.y + (row_h - line) / 2.0, r.w, line),
            "‹ back",
            t.text_secondary,
        );
        ry += row_h;
    }
    for (i, row) in menu.rows.iter().enumerate() {
        let r = Rect::new(inner.x, ry, inner.w, row_h);
        ry += row_h;
        if row.separator {
            ctx.scene.hline(
                r.x + 4.0,
                r.y + row_h / 2.0,
                r.w - 8.0,
                with_alpha(t.border, 0.3),
            );
            continue;
        }
        if row.enabled {
            ctx.row(r, false, HitTarget::OverlayItem(i as u32));
        }
        let mark = match row.toggle {
            Some(true) => "■ ",
            Some(false) => "□ ",
            None => "",
        };
        let color = if row.enabled {
            t.text_primary
        } else {
            t.text_dim
        };
        ctx.label(
            Rect::new(r.x + 6.0, r.y + (row_h - line) / 2.0, r.w - 24.0, line),
            &format!("{mark}{}", row.label),
            color,
        );
        if row.submenu {
            ctx.label_right(
                Rect::new(r.x, r.y + (row_h - line) / 2.0, r.w - 6.0, line),
                "›",
                t.text_dim,
            );
        }
    }
}

fn panel_frame(ctx: &mut Ctx, state: &ShellState, rect: Rect, title: &str) -> Rect {
    panel(ctx, state, rect, title)
}

/// The look-preset gallery: a card per preset with a thumbnail rendered by the shell.
pub fn draw_gallery(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.backdrop(screen);
    ctx.hits.push(screen, HitTarget::OverlayClose);
    let n = state.gallery.len().max(1);
    let cols = n.min(4);
    let rows = n.div_ceil(cols);
    let gap = line;
    let w = (screen.w * 0.86).min(1600.0);
    // Narrower cards when the rows would not fit the screen's height (many saved presets, a
    // short screen): cards below the bottom edge could not be reached.
    let max_ch = (screen.h - line * 4.0 - gap * (rows as f32 - 1.0)) / rows as f32;
    let cw = ((w - gap * (cols as f32 - 1.0)) / cols as f32)
        .min((max_ch - line * 3.6) * 16.0 / 10.0)
        .max(line * 4.0);
    let w = cw * cols as f32 + gap * (cols as f32 - 1.0);
    let img_h = cw * 10.0 / 16.0;
    let ch = img_h + line * 3.6;
    let h = ch * rows as f32 + gap * (rows as f32 - 1.0) + line * 2.0;
    let x0 = (screen.w - w) / 2.0;
    let y0 = ((screen.h - h) / 2.0).max(line);
    ctx.scene.text_bold(
        Rect::new(x0, y0, w, line),
        ctx.small(),
        t.border,
        Align::Center,
        "LOOK  //  click a preset to apply it live  //  Settings → Look to customise",
    );
    for (i, item) in state.gallery.iter().enumerate() {
        let (c, r) = ((i % cols) as f32, (i / cols) as f32);
        let card = Rect::new(
            x0 + c * (cw + gap),
            y0 + line * 2.0 + r * (ch + gap),
            cw,
            ch,
        )
        .round();
        ctx.scene
            .fill_rounded(card, with_alpha(t.panel_bg, 0.95), 6.0);
        ctx.scene.panel(
            card,
            [0.0; 4],
            with_alpha(t.border, if item.active { 1.0 } else { 0.4 }),
            if item.active { 2.0 } else { 1.0 },
            if item.active { 0.6 } else { 0.0 },
        );
        let img = Rect::new(card.x + 6.0, card.y + 6.0, card.w - 12.0, img_h - 6.0);
        match &item.image {
            Some(im) => ctx.scene.image(
                img,
                im,
                crate::scene::ImageOptions::icon()
                    .fit(crate::scene::ImageFit::Cover)
                    .radius(4.0),
            ),
            None => ctx.scene.fill(img, with_alpha(t.border, 0.08)),
        }
        ctx.scene.text_bold(
            Rect::new(card.x + 10.0, img.bottom() + 6.0, card.w - 20.0, line),
            ctx.font(),
            if item.active {
                t.border
            } else {
                t.text_primary
            },
            Align::Left,
            if item.active {
                format!("{}  ✓", item.name)
            } else {
                item.name.clone()
            },
        );
        ctx.scene.paragraph(
            Rect::new(
                card.x + 10.0,
                img.bottom() + 6.0 + line * 1.2,
                card.w - 20.0,
                line * 2.2,
            ),
            (ctx.small() * 0.9).round(),
            t.text_secondary,
            item.description.clone(),
        );
        ctx.hits.push(card, HitTarget::OverlayItem(i as u32));
    }
}

/// Overview hit ids: windows are their flat index, workspaces `OVERVIEW_WS | id`.
pub const OVERVIEW_WS: u32 = 0x4000_0000;

/// Workspace overview: a grid of workspace tiles with their windows drawn to scale.
pub fn draw_overview(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let line = ctx.line();
    ctx.backdrop(screen);
    ctx.hits.push(screen, HitTarget::OverlayClose);
    let ov = &state.overview;
    let n = ov.workspaces.len().max(1);
    let cols = n.min(5);
    let rows = n.div_ceil(cols);
    let aspect = if ov.aspect > 0.1 {
        ov.aspect
    } else {
        16.0 / 10.0
    };
    let margin = line * 2.0;
    let gap = line;
    let avail_w = screen.w - 2.0 * margin;
    let avail_h = screen.h - 2.0 * margin - line * 2.0;
    let mut tw = (avail_w - gap * (cols as f32 - 1.0)) / cols as f32;
    let mut th = tw / aspect;
    // Each row is a tile plus its workspace label line below it.
    let max_th = (avail_h - (gap + line) * rows as f32 + gap) / rows as f32;
    if th > max_th {
        th = max_th;
        tw = th * aspect;
    }
    let grid_w = tw * cols as f32 + gap * (cols as f32 - 1.0);
    let x0 = screen.x + (screen.w - grid_w) / 2.0;
    let y0 = screen.y + margin + line * 2.0;
    ctx.scene.text_bold(
        Rect::new(screen.x, screen.y + margin, screen.w, line),
        ctx.small(),
        t.border,
        Align::Center,
        "OVERVIEW  //  click a window to focus, a workspace to switch; type to search",
    );
    let mut flat = 0u32;
    for (i, ws) in ov.workspaces.iter().enumerate() {
        let (c, r) = ((i % cols) as f32, (i / cols) as f32);
        let tile = Rect::new(x0 + c * (tw + gap), y0 + r * (th + gap + line), tw, th).round();
        let radius = state.look.radius.min(12.0);
        ctx.scene
            .fill_rounded(tile, with_alpha(t.panel_bg, 0.92), radius);
        ctx.scene.panel(
            tile,
            [0.0; 4],
            with_alpha(t.border, if ws.active { 0.95 } else { 0.35 }),
            if ws.active { 2.0 } else { 1.0 },
            if ws.active { state.look.glow } else { 0.0 },
        );
        ctx.hits
            .push(tile, HitTarget::OverlayItem(OVERVIEW_WS | ws.id as u32));
        ctx.scene.text_aligned(
            Rect::new(tile.x, tile.bottom() + 2.0, tile.w, line),
            ctx.small(),
            if ws.active {
                t.border
            } else {
                t.text_secondary
            },
            Align::Center,
            format!("{} {}", crate::panels::bar::glyph::HEX, ws.id),
        );
        for w in &ws.windows {
            let wr = Rect::new(
                tile.x + w.rect[0] * tile.w,
                tile.y + w.rect[1] * tile.h,
                (w.rect[2] * tile.w).max(8.0),
                (w.rect[3] * tile.h).max(8.0),
            )
            .inset(1.5);
            ctx.scene.fill_rounded(
                wr,
                with_alpha(t.border, if w.focused { 0.22 } else { 0.1 }),
                radius * 0.5,
            );
            ctx.scene.stroke(
                wr,
                with_alpha(t.border, if w.focused { 0.9 } else { 0.5 }),
                1.0,
            );
            let icon = w.icon.as_ref().and_then(|k| state.icons.get(k));
            let d = (wr.w.min(wr.h) * 0.4).min(48.0);
            if let (Some(img), true) = (icon, d >= 12.0) {
                ctx.scene
                    .image(wr.centered(d, d), img, crate::scene::ImageOptions::icon());
            }
            if wr.h > line * 1.2 {
                ctx.label_small(
                    Rect::new(wr.x + 4.0, wr.y + 2.0, wr.w - 8.0, line),
                    &if wr.w > 160.0 {
                        w.title.clone()
                    } else {
                        w.class.clone()
                    },
                    t.text_primary,
                );
            }
            ctx.hits.push(wr, HitTarget::OverlayItem(flat));
            flat += 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state() -> ShellState {
        ShellState::new(
            crate::theme::builtin_tron(),
            crate::layout::Metrics::default(),
        )
    }

    #[test]
    fn gallery_cards_fit_a_short_screen() {
        let mut s = state();
        s.overlay = Some(crate::state::OverlayKind::Gallery);
        s.gallery = (0..10)
            .map(|i| crate::state::GalleryItem {
                id: format!("p{i}"),
                name: format!("Preset {i}"),
                description: "d".into(),
                active: false,
                image: None,
            })
            .collect();
        let r = crate::shell::render_overlay(&s, 1366.0, 768.0).unwrap();
        for i in 0..10 {
            let card = r.hits.rect_of(HitTarget::OverlayItem(i)).unwrap();
            assert!(
                card.y >= 0.0 && card.bottom() <= 768.0,
                "card {i}: {card:?}"
            );
            assert!(
                card.x >= 0.0 && card.right() <= 1366.0,
                "card {i}: {card:?}"
            );
        }
    }

    #[test]
    fn overview_labels_fit_a_short_screen() {
        let mut s = state();
        s.overlay = Some(crate::state::OverlayKind::Overview);
        s.overview.aspect = 16.0 / 9.0;
        s.overview.workspaces = (1..=10)
            .map(|id| crate::state::OverviewWorkspace {
                id,
                active: id == 1,
                windows: Vec::new(),
            })
            .collect();
        let line = s.metrics.line;
        // Wide and short (a rotated or stacked monitor): the height limits the tiles.
        let r = crate::shell::render_overlay(&s, 1920.0, 400.0).unwrap();
        let last = r
            .hits
            .rect_of(HitTarget::OverlayItem(OVERVIEW_WS | 10))
            .unwrap();
        assert!(last.bottom() + 2.0 + line <= 400.0, "{last:?}");
    }

    #[test]
    fn month_grid_starts_on_monday() {
        // 1 December 2026 is a Tuesday.
        let d = NaiveDate::from_ymd_opt(2026, 12, 17).unwrap();
        let (title, cells) = month_grid(d, 0);
        assert_eq!(title, "DECEMBER 2026");
        assert_eq!(cells[0], None);
        assert_eq!(cells[1], Some(1));
        assert_eq!(cells.iter().flatten().count(), 31);
        let (title, cells) = month_grid(d, 2);
        assert_eq!(title, "FEBRUARY 2027");
        assert_eq!(cells.iter().flatten().count(), 28);
        assert_eq!(month_grid(d, -12).0, "DECEMBER 2025");
    }

    /// Draw the media card and return the clickable control targets plus the glyph colours of
    /// the three buttons (prev, toggle, next).
    fn draw_media(m: crate::state::MediaView) -> (Vec<SidebarItem>, Vec<crate::geometry::Color>) {
        let theme = crate::theme::builtin_tron();
        let metrics = crate::layout::Metrics::default();
        let mut scene = crate::scene::Scene::new(800.0, 600.0, [0.0; 4]);
        let mut hits = crate::hit::HitMap::default();
        let mut state = ShellState::new(theme.clone(), metrics);
        state.media = Some(m);
        let r = Rect::new(0.0, 0.0, 400.0, 120.0);
        {
            let mut ctx = Ctx {
                scene: &mut scene,
                hits: &mut hits,
                theme: &theme,
                metrics: &metrics,
                pulse: 0.0,
            };
            media(&mut ctx, r, &state);
        }
        let items = [
            SidebarItem::MediaPrev,
            SidebarItem::MediaToggle,
            SidebarItem::MediaNext,
        ]
        .into_iter()
        .filter(|i| hits.rect_of(HitTarget::Sidebar(*i)).is_some())
        .collect();
        let glyphs = [glyph::PREV, glyph::PAUSE, glyph::NEXT];
        let colors = glyphs
            .iter()
            .map(|g| {
                scene
                    .texts
                    .iter()
                    .find(|t| t.spans.iter().any(|s| s.text == *g))
                    .map(|t| t.spans[0].color)
                    .expect("button glyph drawn")
            })
            .collect();
        (items, colors)
    }

    #[test]
    fn unsupported_media_buttons_are_dimmed_and_not_clickable() {
        let base = crate::state::MediaView {
            player: "radio".into(),
            title: "Live".into(),
            playing: true,
            ..Default::default()
        };
        let all = crate::state::MediaView {
            can_prev: true,
            can_next: true,
            can_toggle: true,
            ..base.clone()
        };
        let (items, on) = draw_media(all);
        assert_eq!(
            items,
            vec![
                SidebarItem::MediaPrev,
                SidebarItem::MediaToggle,
                SidebarItem::MediaNext
            ]
        );
        // A live stream that can only pause: prev/next stay drawn (stable layout) but dimmed.
        let (items, off) = draw_media(crate::state::MediaView {
            can_toggle: true,
            ..base
        });
        assert_eq!(items, vec![SidebarItem::MediaToggle]);
        assert_eq!(off[1], on[1]);
        assert_ne!(off[0], on[0]);
        assert_ne!(off[2], on[2]);
    }
}
