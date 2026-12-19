//! Assembles scenes for the canvas, overlay and toast surfaces.

use std::time::Instant;

use crate::{
    geometry::{with_alpha, Rect},
    hit::{HitMap, HitTarget, ResizeHandle},
    layout::PanelLayout,
    overlays, panels,
    scene::{Align, RectKind, Scanlines, Scene},
    state::{OverlayKind, ShellState},
    widgets::Ctx,
};

pub struct Rendered {
    pub scene: Scene,
    pub hits: HitMap,
}

/// Layout config for an output: in classic mode only the primary output gets the eDEX panels;
/// the others get the desktop bar.
pub fn layout_cfg_for(state: &ShellState, primary: bool) -> crate::layout::LayoutConfig {
    let mut cfg = state.layout_cfg;
    if !primary && cfg.desktop_bar <= 0.0 {
        cfg.desktop_bar = crate::panels::bar::height(state);
        cfg.keyboard_visible = false;
    }
    cfg
}

/// Build the background canvas for the primary output.
pub fn render_canvas(state: &ShellState, width: f32, height: f32) -> (Rendered, PanelLayout) {
    render_canvas_for(state, width, height, true)
}

/// Build the background canvas for one output.
pub fn render_canvas_for(
    state: &ShellState,
    width: f32,
    height: f32,
    primary: bool,
) -> (Rendered, PanelLayout) {
    let layout = PanelLayout::compute(
        width,
        height,
        &state.metrics,
        &layout_cfg_for(state, primary),
    );
    let mut scene = Scene::new(width, height, state.theme.background);
    let mut hits = HitMap::default();
    let pulse = state.pulse();
    if layout.is_desktop() {
        {
            let mut ctx = Ctx {
                scene: &mut scene,
                hits: &mut hits,
                theme: &state.theme,
                metrics: &state.metrics,
                pulse,
            };
            draw_wallpaper(&mut ctx, Rect::new(0.0, 0.0, width, height), &layout, state);
            // The bar itself is a Top-layer surface (`render_bar`) so it stays clickable over
            // maximized windows.
            if !state.boot.done {
                draw_boot(&mut ctx, Rect::new(0.0, 0.0, width, height), state);
            }
        }
        if state.scanlines && state.look.scanlines > 0.0 {
            scene.scanlines = Some(Scanlines {
                color: state.theme.border,
                intensity: state.look.scanlines,
            });
        }
        return (Rendered { scene, hits }, layout);
    }
    {
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &state.theme,
            metrics: &state.metrics,
            pulse,
        };
        panels::statusbar::draw(&mut ctx, layout.status_bar, state);
        panels::topbar::draw(&mut ctx, layout.top_bar, state);
        // With the side panels given to applications they are entirely under windows; skip them
        // (text is composited above all fills, so it would show through the strip).
        if !state.wide_tab_strip {
            use crate::hit::PanelSide;
            panels::side::draw(&mut ctx, layout.filesystem, state, PanelSide::Left);
            panels::terminal_view::draw(&mut ctx, layout.terminal, state);
            panels::side::draw(&mut ctx, layout.sysinfo, state, PanelSide::Right);
        }
        panels::keyboard_view::draw(&mut ctx, layout.keyboard, layout.key_h, state);
        // The tab strip itself is drawn on its own Top-layer surface (`render_strip`).
        if !state.wide_tab_strip {
            draw_handles(&mut ctx, &layout, state);
        }
        if !state.boot.done {
            draw_boot(&mut ctx, Rect::new(0.0, 0.0, width, height), state);
        }
    }
    if state.scanlines {
        scene.scanlines = Some(Scanlines {
            color: state.theme.border,
            intensity: 0.18,
        });
    }
    (Rendered { scene, hits }, layout)
}

/// Desktop background: the theme colour with a faint eDEX hex lattice and the host name.
fn draw_wallpaper(ctx: &mut Ctx, screen: Rect, layout: &PanelLayout, state: &ShellState) {
    let t = ctx.theme;
    if let Some(img) = &state.wallpaper {
        ctx.scene
            .image(screen, img, crate::scene::ImageOptions::wallpaper());
        return;
    }
    let hs = (ctx.metrics.line * 3.2).round();
    let dx = hs * 0.87;
    let rows = (screen.h / (hs * 0.75)).ceil() as i32 + 1;
    let cols = (screen.w / dx).ceil() as i32 + 1;
    // Only a sparse diagonal band of hexes so the lattice stays a hint, not a pattern to read.
    for r in 0..rows {
        for c in 0..cols {
            let band = ((c - r).rem_euclid(9)) == 0 || ((c + r * 2).rem_euclid(23)) == 0;
            if !band {
                continue;
            }
            let x = c as f32 * dx + if r % 2 == 1 { dx / 2.0 } else { 0.0 } - dx / 2.0;
            let y = r as f32 * hs * 0.75 - hs / 2.0;
            ctx.scene.shape(
                RectKind::Hexagon,
                Rect::new(x, y, hs, hs),
                [0.0; 4],
                with_alpha(t.border, 0.05),
                1.0,
            );
        }
    }
    let line = ctx.line();
    let area_bottom = if state.look.bar_bottom {
        layout.status_bar.y
    } else {
        screen.bottom() - layout.keyboard.h
    };
    ctx.scene.text_aligned(
        Rect::new(line, area_bottom - line * 2.2, screen.w - line, line),
        ctx.small(),
        with_alpha(t.text_dim, 0.6),
        Align::Left,
        format!(
            "{}@{}  //  eDEX-DE {}  //  {}",
            state.username,
            state.hostname,
            state.version,
            state.look.preset_name.to_ascii_uppercase()
        ),
    );
}

/// The classic status bar and top bar, on their own Top-layer surface (`width`×`height` at the
/// layout's origin) so they stay clickable over maximized windows.
pub fn render_classic_bars(
    state: &ShellState,
    width: f32,
    height: f32,
    layout: &PanelLayout,
) -> Rendered {
    let mut scene = Scene::new(width, height, state.theme.background);
    let mut hits = HitMap::default();
    {
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &state.theme,
            metrics: &state.metrics,
            pulse: state.pulse(),
        };
        let origin = layout.status_bar.union(layout.top_bar);
        let shift = |r: Rect| Rect::new(r.x - origin.x, r.y - origin.y, r.w, r.h);
        panels::statusbar::draw(&mut ctx, shift(layout.status_bar), state);
        panels::topbar::draw(&mut ctx, shift(layout.top_bar), state);
    }
    Rendered { scene, hits }
}

/// One panel resize handle on its own Top-layer surface.
pub fn render_handle(
    state: &ShellState,
    width: f32,
    height: f32,
    handle: ResizeHandle,
) -> Rendered {
    // Transparent apart from the grip: the panel's own edge shows through.
    let mut scene = Scene::new(width, height, [0.0, 0.0, 0.0, 0.0]);
    let mut hits = HitMap::default();
    let t = &state.theme;
    // While this handle is dragged its surface stays where the drag began (moving it under
    // the pointer made the drag jitter); the canvas draws the grip at the live edge, so the
    // surface draws nothing, or a stuck bright grip is left behind until the button is released.
    if state.resize.dragging != Some(handle) {
        let active = state.resize.hover == Some(handle);
        let grip_h = 56.0f32.min(height);
        scene.fill(
            Rect::new(width / 2.0 - 1.5, (height - grip_h) / 2.0, 3.0, grip_h),
            with_alpha(t.border, if active { 1.0 } else { 0.45 }),
        );
    }
    hits.push(
        Rect::new(0.0, 0.0, width, height),
        HitTarget::ResizeHandle(handle),
    );
    Rendered { scene, hits }
}

fn draw_handles(ctx: &mut Ctx, layout: &PanelLayout, state: &ShellState) {
    let t = ctx.theme;
    for (rect, handle) in [
        (layout.fs_handle, ResizeHandle::FsTerminal),
        (layout.sysinfo_handle, ResizeHandle::TerminalSysinfo),
    ] {
        let active = state.resize.dragging == Some(handle) || state.resize.hover == Some(handle);
        let grip_h = 56.0f32.min(rect.h);
        let grip = Rect::new(
            rect.x + 1.0,
            rect.y + (rect.h - grip_h) / 2.0,
            rect.w - 2.0,
            grip_h,
        );
        ctx.scene
            .fill(grip, with_alpha(t.border, if active { 1.0 } else { 0.45 }));
        ctx.hits.push(rect, HitTarget::ResizeHandle(handle));
    }
}

fn draw_boot(ctx: &mut Ctx, screen: Rect, state: &ShellState) {
    let t = ctx.theme;
    let alpha = state.boot.overlay_alpha(state.now);
    if alpha <= 0.0 {
        return;
    }
    ctx.scene.fill(screen, with_alpha(t.background, alpha));
    let lines = state.boot.lines();
    let line_h = ctx.metrics.line * 1.2;
    let x = (screen.w * 0.12).round();
    let mut y = (screen.h * 0.3).round();
    for (i, l) in lines.iter().enumerate() {
        let color = if i == 0 || l.starts_with("SYSTEM") {
            with_alpha(t.border, alpha)
        } else {
            with_alpha(t.text_secondary, alpha)
        };
        let size = if i == 0 {
            (ctx.metrics.ui_font * 1.5).round()
        } else {
            ctx.metrics.ui_font
        };
        ctx.scene.text_bold(
            Rect::new(x, y, screen.w - x * 2.0, line_h * 1.5),
            size,
            color,
            Align::Left,
            l.clone(),
        );
        y += if i == 0 { line_h * 2.0 } else { line_h };
    }
    let s = ctx.small();
    ctx.scene.text_aligned(
        Rect::new(0.0, screen.bottom() - line_h * 2.0, screen.w, line_h),
        s,
        with_alpha(t.text_dim, alpha),
        Align::Center,
        format!("eDEX-DE {}  //  press any key to skip", state.version),
    );
}

/// Build the desktop bar surface (Top layer over the bar area).
pub fn render_bar(state: &ShellState, width: f32, height: f32) -> Rendered {
    let mut scene = Scene::new(width, height, [0.0, 0.0, 0.0, 0.0]);
    let mut hits = HitMap::default();
    {
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &state.theme,
            metrics: &state.metrics,
            pulse: state.pulse(),
        };
        panels::bar::draw(&mut ctx, Rect::new(0.0, 0.0, width, height), state);
    }
    Rendered { scene, hits }
}

/// Build the tab strip surface (`width` × `height` logical pixels, placed over the strip).
pub fn render_strip(state: &ShellState, width: f32, height: f32) -> Rendered {
    let mut scene = Scene::new(width, height, state.theme.panel_bg);
    let mut hits = HitMap::default();
    {
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &state.theme,
            metrics: &state.metrics,
            pulse: state.pulse(),
        };
        panels::terminal_view::draw_tab_strip(&mut ctx, Rect::new(0.0, 0.0, width, height), state);
    }
    Rendered { scene, hits }
}

/// Dock geometry: (width, height) for the items; the icon cell is height - 2·pad.
pub fn dock_size(state: &ShellState) -> (f32, f32) {
    let h = (state.metrics.line * 2.8).round();
    let pad = (h * 0.14).round();
    let cell = h - 2.0 * pad;
    let n = state.dock_items.len().max(1) as f32;
    (n * (cell + pad) + pad, h)
}

/// Build the dock surface.
pub fn render_dock(state: &ShellState, width: f32, height: f32) -> Rendered {
    let mut scene = Scene::new(width, height, [0.0, 0.0, 0.0, 0.0]);
    let mut hits = HitMap::default();
    let t = &state.theme;
    let look = &state.look;
    let full = Rect::new(0.0, 0.0, width, height);
    if height < 8.0 {
        // Collapsed autohide strip: invisible hot zone.
        hits.push(full, HitTarget::None);
        return Rendered { scene, hits };
    }
    let radius = look.radius.max(4.0).min(height / 2.0);
    scene.fill_rounded(full, with_alpha(t.panel_bg, look.panel_opacity), radius);
    if look.border_width > 0.0 {
        scene.panel(
            full,
            [0.0; 4],
            with_alpha(t.border, 0.4),
            look.border_width,
            look.glow * 0.4,
        );
    }
    let pad = (height * 0.14).round();
    let cell = height - 2.0 * pad;
    for (i, item) in state.dock_items.iter().enumerate() {
        let r = Rect::new(pad + i as f32 * (cell + pad), pad, cell, cell);
        if item.focused {
            scene.fill_rounded(r.inset(-2.0), with_alpha(t.border, 0.18), radius * 0.6);
        }
        match item.icon.as_ref().and_then(|k| state.icons.get(k)) {
            Some(img) => scene.image(
                r.inset(cell * 0.08),
                img,
                crate::scene::ImageOptions::icon(),
            ),
            None => {
                scene.shape(
                    RectKind::Hexagon,
                    r.inset(cell * 0.1),
                    with_alpha(t.border, 0.12),
                    t.border,
                    1.0,
                );
                let initial: String = item.name.chars().take(1).collect::<String>().to_uppercase();
                scene.text_aligned(
                    Rect::new(
                        r.x,
                        r.y + (cell - state.metrics.line) / 2.0,
                        r.w,
                        state.metrics.line,
                    ),
                    state.metrics.ui_font,
                    t.text_primary,
                    Align::Center,
                    initial,
                );
            }
        }
        // Running indicator: one dot per window (up to 3).
        let n = item.windows.len().min(3);
        for d in 0..n {
            let dw = 4.0;
            let x = r.x + r.w / 2.0 - (n as f32 * (dw + 2.0)) / 2.0 + d as f32 * (dw + 2.0);
            scene.shape(
                RectKind::Circle,
                Rect::new(x, height - pad * 0.75, dw, dw),
                t.border,
                t.border,
                0.0,
            );
        }
        hits.push(r, HitTarget::Dock(i));
    }
    Rendered { scene, hits }
}

/// Build the overlay surface contents, if an overlay is open.
pub fn render_overlay(state: &ShellState, width: f32, height: f32) -> Option<Rendered> {
    // While closing, the overlay that is going away keeps being drawn, fading out.
    let kind = state.overlay.or(state.motion.closing)?;
    let mut scene = Scene::new(width, height, [0.0, 0.0, 0.0, 0.0]);
    let mut hits = HitMap::default();
    let screen = Rect::new(0.0, 0.0, width, height);
    {
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &state.theme,
            metrics: &state.metrics,
            pulse: state.pulse(),
        };
        match kind {
            OverlayKind::LeftSidebar => overlays::sidebar::draw_left(&mut ctx, screen, state),
            OverlayKind::RightSidebar => overlays::sidebar::draw_right(&mut ctx, screen, state),
            OverlayKind::Terminal => {
                let layout = PanelLayout::compute(width, height, &state.metrics, &state.layout_cfg);
                overlays::sidebar::draw_terminal(&mut ctx, screen, state, layout.terminal)
            }
            OverlayKind::Cheatsheet => overlays::sidebar::draw_cheatsheet(&mut ctx, screen, state),
            OverlayKind::TrayMenu => overlays::sidebar::draw_tray_menu(&mut ctx, screen, state),
            OverlayKind::Overview => overlays::sidebar::draw_overview(&mut ctx, screen, state),
            OverlayKind::Approval => overlays::aetheris::draw_approval(&mut ctx, screen, state),
            OverlayKind::Gallery => overlays::sidebar::draw_gallery(&mut ctx, screen, state),
            OverlayKind::Launcher => overlays::launcher::draw(&mut ctx, screen, state),
            OverlayKind::Popover => overlays::popover::draw(&mut ctx, screen, state),
            OverlayKind::Power => overlays::power::draw(&mut ctx, screen, state),
            OverlayKind::Notifications => overlays::notifications::draw(&mut ctx, screen, state),
            OverlayKind::Settings => {
                overlays::form_view::draw(&mut ctx, screen, state, &state.settings)
            }
            OverlayKind::Privacy => {
                overlays::form_view::draw(&mut ctx, screen, state, &state.privacy)
            }
        }
    }
    if state.animations {
        let p = crate::motion::presence(state.motion.overlay, state.now);
        // Sidebars slide in from their edge; everything else rises a little while fading in.
        let travel = 28.0 * (1.0 - p);
        let (dx, dy) = match kind {
            OverlayKind::LeftSidebar => (-travel, 0.0),
            OverlayKind::RightSidebar | OverlayKind::Notifications => (travel, 0.0),
            OverlayKind::TrayMenu | OverlayKind::Popover => (0.0, -travel * 0.4),
            _ => (0.0, travel * 0.4),
        };
        scene.fade(p, dx, dy);
    }
    Some(Rendered { scene, hits })
}

/// Build the toast surface contents; `None` when there is nothing to show.
pub fn render_toasts(state: &ShellState, width: f32, height: f32) -> Option<Rendered> {
    if state.toasts.is_empty() && state.osd.is_none() {
        return None;
    }
    let mut scene = Scene::new(width, height, [0.0, 0.0, 0.0, 0.0]);
    let mut hits = HitMap::default();
    {
        let mut ctx = Ctx {
            scene: &mut scene,
            hits: &mut hits,
            theme: &state.theme,
            metrics: &state.metrics,
            pulse: state.pulse(),
        };
        overlays::toasts::draw(&mut ctx, Rect::new(0.0, 0.0, width, height), state);
    }
    Some(Rendered { scene, hits })
}

/// Whether an OSD has expired.
pub fn osd_expired(state: &ShellState, now: Instant) -> bool {
    state
        .osd
        .as_ref()
        .is_some_and(|o| now.duration_since(o.shown_at) >= overlays::toasts::OSD_DURATION)
}
