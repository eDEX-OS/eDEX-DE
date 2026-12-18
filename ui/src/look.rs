//! The look/layout parameters the scene builder needs from the active preset (the `settings`
//! crate owns presets; the app copies the resolved values here so `ui` stays dependency-free).

/// Overall layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum LayoutMode {
    /// The full eDEX canvas: file, system and terminal panels around the app slot.
    Classic,
    /// A bar and full-width apps; panels live in sidebars and the drop-down terminal.
    #[default]
    Desktop,
}

/// Bar drawing style.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub enum BarStyle {
    /// Hex workspace markers, mono labels and a glowing rule.
    #[default]
    Edex,
    /// A rounded floating pill.
    Pill,
    /// Flat and opaque.
    Flat,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Look {
    pub mode: LayoutMode,
    pub bar_bottom: bool,
    /// Logical pixels; 0 = from the font size.
    pub bar_height: f32,
    pub bar_style: BarStyle,
    pub bar_left: Vec<String>,
    pub bar_center: Vec<String>,
    pub bar_right: Vec<String>,
    pub left_sidebar: Vec<String>,
    pub right_sidebar: Vec<String>,
    pub dock: bool,
    pub dock_autohide: bool,
    pub dock_pinned: Vec<String>,
    pub dropdown_terminal: bool,
    pub panel_opacity: f32,
    pub radius: f32,
    pub border_width: f32,
    pub glow: f32,
    pub scanlines: f32,
    pub shadows: bool,
    pub animations: bool,
    /// Animation speed multiplier.
    pub anim_speed: f32,
    /// Preset display name (bar tooltip, settings).
    pub preset_name: String,
    /// Classic mode: tabs of the left and right side panels (the first is permanent) and the
    /// active tab of each.
    pub left_panels: Vec<String>,
    pub right_panels: Vec<String>,
    pub left_active: usize,
    pub right_active: usize,
    /// Classic mode: System panel sections, top to bottom.
    pub system_widgets: Vec<String>,
}

impl Default for Look {
    fn default() -> Self {
        let v = |s: &[&str]| s.iter().map(|x| x.to_string()).collect();
        Self {
            mode: LayoutMode::Desktop,
            bar_bottom: false,
            bar_height: 0.0,
            bar_style: BarStyle::Edex,
            bar_left: v(&["launcher", "workspaces", "window"]),
            bar_center: v(&["clock"]),
            bar_right: v(&[
                "media", "tray", "sysmon", "network", "volume", "battery", "aetheris",
            ]),
            left_sidebar: v(&["aetheris", "sysmon", "files"]),
            right_sidebar: v(&["quick-toggles", "notifications", "calendar", "media"]),
            dock: false,
            dock_autohide: true,
            dock_pinned: Vec::new(),
            dropdown_terminal: true,
            panel_opacity: 0.88,
            radius: 6.0,
            border_width: 1.0,
            glow: 0.5,
            scanlines: 0.06,
            shadows: false,
            animations: true,
            anim_speed: 1.0,
            preset_name: "Hybrid".into(),
            left_panels: v(&["filesystem"]),
            right_panels: v(&["system"]),
            left_active: 0,
            right_active: 0,
            system_widgets: v(&[
                "host",
                "cpu",
                "memory",
                "gpu",
                "temperatures",
                "network",
                "storage",
                "processes",
            ]),
        }
    }
}

impl Look {
    pub fn is_desktop(&self) -> bool {
        self.mode == LayoutMode::Desktop
    }

    /// Tabs of a classic side panel (`left` or right) and the active index (clamped).
    pub fn side_panels(&self, left: bool) -> (&[String], usize) {
        let (list, active) = if left {
            (&self.left_panels, self.left_active)
        } else {
            (&self.right_panels, self.right_active)
        };
        (list, active.min(list.len().saturating_sub(1)))
    }

    /// The panel id shown on a classic side (`filesystem` / `system` when the list is empty).
    pub fn active_panel(&self, left: bool) -> &str {
        let (list, active) = self.side_panels(left);
        list.get(active)
            .map(String::as_str)
            .unwrap_or(if left { "filesystem" } else { "system" })
    }

    /// Bar height for a UI line height.
    pub fn bar_h(&self, line: f32) -> f32 {
        if self.bar_height > 0.0 {
            self.bar_height
        } else {
            (line * 1.6).round()
        }
    }
}
