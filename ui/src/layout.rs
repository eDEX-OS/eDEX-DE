//! Panel layout in logical pixels, derived from font metrics and the user's split ratios.

use crate::geometry::Rect;

/// Font metrics measured by the renderer for the current font size (logical pixels).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    /// UI font size.
    pub ui_font: f32,
    /// UI line height.
    pub line: f32,
    /// Terminal cell width.
    pub cell_w: f32,
    /// Terminal cell height.
    pub cell_h: f32,
    /// Terminal font size.
    pub term_font: f32,
    /// Upper-bound advance of a lowercase / uppercase (and digit) character at `ui_font`, for
    /// layout estimates (equal for monospace fonts).
    pub ui_lower_w: f32,
    pub ui_upper_w: f32,
}

impl Default for Metrics {
    fn default() -> Self {
        Self {
            ui_font: 14.0,
            line: 20.0,
            cell_w: 8.4,
            cell_h: 18.0,
            term_font: 13.0,
            ui_lower_w: 9.05,
            ui_upper_w: 9.05,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutConfig {
    /// Fraction of the width taken by the filesystem panel.
    pub fs_split: f32,
    /// Fraction of the width where the sysinfo panel starts.
    pub sysinfo_split: f32,
    pub keyboard_visible: bool,
    /// Desktop mode: bar height (0 = classic layout) and edge.
    pub desktop_bar: f32,
    pub bar_bottom: bool,
    /// Desktop mode: dock height reserved at the bottom (0 = none or autohide).
    pub dock_reserve: f32,
}

impl Default for LayoutConfig {
    fn default() -> Self {
        Self {
            fs_split: 0.20,
            sysinfo_split: 0.78,
            keyboard_visible: false,
            desktop_bar: 0.0,
            bar_bottom: false,
            dock_reserve: 0.0,
        }
    }
}

/// Height fraction of the screen the drop-down terminal takes in desktop mode.
pub const DROPDOWN_FRACTION: f32 = 0.45;

pub const KEYBOARD_ROWS: usize = 5;
pub const KEY_GAP: f32 = 6.0;
pub const KEYBOARD_PAD: f32 = 10.0;
/// Padding inside the terminal panel frame.
pub const PANEL_INSET: f32 = 8.0;

/// Height of the centre panel's tab strip for the given line height.
pub fn tab_bar_height(line: f32) -> f32 {
    (line * 1.3).round()
}

/// The tab strip across the whole width (side panels hidden while apps are open).
pub fn wide_tab_strip(layout: &PanelLayout) -> Rect {
    Rect::new(
        PANEL_INSET,
        layout.tab_strip.y,
        (layout.width - PANEL_INSET * 2.0).max(0.0),
        layout.tab_strip.h,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PanelLayout {
    pub width: f32,
    pub height: f32,
    pub status_bar: Rect,
    pub top_bar: Rect,
    pub filesystem: Rect,
    pub terminal: Rect,
    pub sysinfo: Rect,
    pub keyboard: Rect,
    /// Tab strip at the top of the terminal panel (terminal tabs, app windows, window
    /// controls). It stays above application windows: the top reservation ends below it.
    pub tab_strip: Rect,
    pub fs_handle: Rect,
    pub sysinfo_handle: Rect,
    /// Height of one keyboard key.
    pub key_h: f32,
}

impl PanelLayout {
    pub fn compute(width: f32, height: f32, metrics: &Metrics, cfg: &LayoutConfig) -> Self {
        if cfg.desktop_bar > 0.0 {
            return Self::desktop(width, height, metrics, cfg);
        }
        let status_h = (metrics.line * 1.4).round();
        let top_h = (metrics.line * 2.0).round();
        let key_h = (metrics.line * 1.8).round().max(28.0);
        let keyboard_h = if cfg.keyboard_visible {
            (KEYBOARD_ROWS as f32 * key_h
                + (KEYBOARD_ROWS as f32 - 1.0) * KEY_GAP
                + KEYBOARD_PAD * 2.0)
                .round()
        } else {
            0.0
        };
        let panel_y = status_h + top_h;
        let panel_h = (height - panel_y - keyboard_h).max(0.0);

        let min_fs = (metrics.cell_w * 16.0).round();
        let min_term = (metrics.cell_w * 40.0).round();
        let min_sys = (metrics.cell_w * 24.0).round();
        let max_fs = (width - min_term - min_sys).max(min_fs);
        let fs_w = (width * cfg.fs_split).round().clamp(min_fs, max_fs);
        let min_sys_x = fs_w + min_term;
        let max_sys_x = (width - min_sys).max(min_sys_x);
        let sys_x = (width * cfg.sysinfo_split)
            .round()
            .clamp(min_sys_x, max_sys_x);

        let handle_w = 8.0;
        let terminal = Rect::new(fs_w, panel_y, (sys_x - fs_w).max(0.0), panel_h);
        let strip = terminal.inset(PANEL_INSET);
        let tab_strip = Rect::new(strip.x, strip.y, strip.w, tab_bar_height(metrics.line));
        Self {
            width,
            height,
            status_bar: Rect::new(0.0, 0.0, width, status_h),
            top_bar: Rect::new(0.0, status_h, width, top_h),
            filesystem: Rect::new(0.0, panel_y, fs_w, panel_h),
            terminal,
            tab_strip,
            sysinfo: Rect::new(sys_x, panel_y, (width - sys_x).max(0.0), panel_h),
            keyboard: Rect::new(0.0, height - keyboard_h, width, keyboard_h),
            // Inside the panels' own edges: windows tile from those edges, so a handle across
            // the boundary would be half under the window.
            fs_handle: Rect::new(fs_w - handle_w, panel_y, handle_w, panel_h),
            sysinfo_handle: Rect::new(sys_x, panel_y, handle_w, panel_h),
            key_h,
        }
    }

    /// Desktop mode: the bar (`status_bar`), the dock area (`keyboard`) and the drop-down
    /// terminal (`terminal`, under the bar); there are no side panels or tab strip.
    fn desktop(width: f32, height: f32, metrics: &Metrics, cfg: &LayoutConfig) -> Self {
        let bar_h = cfg.desktop_bar.round();
        let dock_h = cfg.dock_reserve.round();
        let (bar, dock) = if cfg.bar_bottom {
            (
                Rect::new(0.0, height - bar_h, width, bar_h),
                Rect::new(0.0, height - bar_h - dock_h, width, dock_h),
            )
        } else {
            (
                Rect::new(0.0, 0.0, width, bar_h),
                Rect::new(0.0, height - dock_h, width, dock_h),
            )
        };
        let margin = (metrics.line * 0.6).round();
        let term_y = if cfg.bar_bottom {
            margin
        } else {
            bar_h + margin
        };
        let term_h = ((height - bar_h - dock_h) * DROPDOWN_FRACTION).round();
        let terminal = Rect::new(
            margin * 2.0,
            term_y,
            (width - margin * 4.0).max(0.0),
            term_h,
        );
        let empty_x = |x: f32| Rect::new(x, bar.bottom(), 0.0, 0.0);
        Self {
            width,
            height,
            status_bar: bar,
            top_bar: Rect::new(0.0, bar.y, 0.0, 0.0),
            filesystem: empty_x(0.0),
            terminal,
            tab_strip: Rect::new(terminal.x, terminal.y, 0.0, 0.0),
            sysinfo: empty_x(width),
            keyboard: dock,
            fs_handle: empty_x(0.0),
            sysinfo_handle: empty_x(width),
            key_h: 0.0,
        }
    }

    pub fn is_desktop(&self) -> bool {
        self.top_bar.h == 0.0 && self.tab_strip.h == 0.0 && self.status_bar.h > 0.0
    }

    /// Exclusive zones (top, bottom, left, right) the reservers should claim. The top zone
    /// includes the tab strip so application windows never cover it.
    pub fn reserved_zones(&self) -> (u32, u32, u32, u32) {
        if self.is_desktop() {
            let bar = self.status_bar.h.round() as u32;
            let dock = self.keyboard.h.round() as u32;
            return if self.status_bar.y > 0.0 {
                (0, bar + dock, 0, 0)
            } else {
                (bar, dock, 0, 0)
            };
        }
        (
            self.tab_strip.bottom().round() as u32,
            self.keyboard.h.round() as u32,
            self.filesystem.w.round() as u32,
            self.sysinfo.w.round() as u32,
        )
    }

    /// Terminal grid dimensions that fit the terminal panel's content area.
    pub fn terminal_grid(&self, metrics: &Metrics, tab_bar_h: f32) -> (usize, usize) {
        let inner = self.terminal.inset(PANEL_INSET).below(tab_bar_h);
        let cols = (inner.w / metrics.cell_w).floor().max(20.0) as usize;
        let rows = (inner.h / metrics.cell_h).floor().max(5.0) as usize;
        (cols, rows)
    }

    /// Convert a pointer x position into an fs split ratio.
    pub fn split_from_x(&self, x: f32) -> f32 {
        (x / self.width.max(1.0)).clamp(0.05, 0.95)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn layout_snapshots() {
        let m = Metrics::default();
        // With the (optional) on-screen keyboard, the fullest layout.
        let cfg = LayoutConfig {
            keyboard_visible: true,
            ..LayoutConfig::default()
        };
        for (w, h) in [
            (1280.0, 720.0),
            (1920.0, 1080.0),
            (2560.0, 1440.0),
            (3840.0, 2160.0),
        ] {
            let l = PanelLayout::compute(w, h, &m, &cfg);
            insta::assert_debug_snapshot!(format!("layout_{}x{}", w as u32, h as u32), l);
        }
    }

    #[test]
    fn panels_tile_the_full_area() {
        let l = PanelLayout::compute(
            1920.0,
            1080.0,
            &Metrics::default(),
            &LayoutConfig::default(),
        );
        assert_eq!(l.filesystem.w + l.terminal.w + l.sysinfo.w, 1920.0);
        assert_eq!(l.filesystem.y, l.status_bar.h + l.top_bar.h);
        assert_eq!(l.filesystem.bottom(), l.keyboard.y);
        let (top, bottom, left, right) = l.reserved_zones();
        assert_eq!(top as f32, l.tab_strip.bottom());
        assert!(l.tab_strip.y > l.top_bar.bottom());
        assert_eq!(bottom as f32, l.keyboard.h);
        assert_eq!(left as f32, l.filesystem.w);
        assert_eq!(right as f32, l.sysinfo.w);
    }

    #[test]
    fn hidden_keyboard_frees_space() {
        let cfg = LayoutConfig {
            keyboard_visible: false,
            ..Default::default()
        };
        let l = PanelLayout::compute(1920.0, 1080.0, &Metrics::default(), &cfg);
        assert_eq!(l.keyboard.h, 0.0);
        assert_eq!(l.terminal.bottom(), 1080.0);
    }

    #[test]
    fn desktop_mode_reserves_only_the_bar_and_dock() {
        let cfg = LayoutConfig {
            desktop_bar: 30.0,
            dock_reserve: 56.0,
            ..Default::default()
        };
        let l = PanelLayout::compute(1920.0, 1200.0, &Metrics::default(), &cfg);
        assert!(l.is_desktop());
        assert_eq!(l.reserved_zones(), (30, 56, 0, 0));
        assert_eq!(l.status_bar, Rect::new(0.0, 0.0, 1920.0, 30.0));
        assert!(l.terminal.y >= 30.0 && l.terminal.w > 1800.0);
        let bottom = LayoutConfig {
            bar_bottom: true,
            dock_reserve: 0.0,
            ..cfg
        };
        let l = PanelLayout::compute(1920.0, 1200.0, &Metrics::default(), &bottom);
        assert_eq!(l.reserved_zones(), (0, 30, 0, 0));
        assert_eq!(l.status_bar.y, 1170.0);
    }

    #[test]
    fn narrow_screens_respect_minimums() {
        let l = PanelLayout::compute(800.0, 600.0, &Metrics::default(), &LayoutConfig::default());
        assert!(l.terminal.w >= 8.4 * 40.0 - 1.0);
        assert!(l.filesystem.w >= 8.4 * 16.0 - 1.0);
    }
}
