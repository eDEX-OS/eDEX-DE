//! Settings → Look: the preset gallery and the per-section "Customise" controls. Every edit
//! is saved as a custom preset (`<preset>-custom`, "<Name> (custom)") and applied live.

use platform::Platform;
use settings::preset::{Preset, BAR_SEGMENTS, CLASSIC_PANELS, SIDEBAR_WIDGETS};
use ui::form::Form;

use super::{build::*, Change};
use crate::{app::App, events::AppEvent};

pub const FIRST_ID: u32 = 2000;

mod id {
    pub const PRESET: u32 = 2000;
    pub const RESET: u32 = 2001;
    pub const EXPORT: u32 = 2002;
    pub const IMPORT_PATH: u32 = 2003;
    pub const IMPORT: u32 = 2004;
    pub const GALLERY: u32 = 2005;
    pub const THEME: u32 = 2010;
    pub const ACCENT: u32 = 2011;
    pub const ACCENT_WALL: u32 = 2012;
    pub const WALLPAPER: u32 = 2013;
    pub const UI_FONT: u32 = 2020;
    pub const MONO_FONT: u32 = 2021;
    pub const UI_SIZE: u32 = 2022;
    pub const MONO_SIZE: u32 = 2023;
    pub const OPACITY: u32 = 2030;
    pub const BLUR: u32 = 2031;
    pub const RADIUS: u32 = 2032;
    pub const BORDER: u32 = 2033;
    pub const GLOW: u32 = 2034;
    pub const SCANLINES: u32 = 2035;
    pub const SHADOWS: u32 = 2036;
    pub const MODE: u32 = 2040;
    pub const BAR_POS: u32 = 2041;
    pub const BAR_STYLE: u32 = 2042;
    pub const BAR_LEFT: u32 = 2043;
    pub const BAR_CENTER: u32 = 2044;
    pub const BAR_RIGHT: u32 = 2045;
    pub const LEFT_SB: u32 = 2046;
    pub const RIGHT_SB: u32 = 2047;
    pub const DOCK: u32 = 2048;
    pub const DOCK_AUTOHIDE: u32 = 2049;
    pub const DOCK_PINNED: u32 = 2050;
    pub const DROPDOWN: u32 = 2051;
    pub const LEFT_PANELS: u32 = 2052;
    pub const RIGHT_PANELS: u32 = 2053;
    pub const ANIM: u32 = 2060;
    pub const ANIM_SPEED: u32 = 2061;
    pub const ANIM_CURVE: u32 = 2062;
    pub const GAPS_IN: u32 = 2070;
    pub const GAPS_OUT: u32 = 2071;
    pub const WIN_BORDER: u32 = 2072;
    pub const ROUNDING: u32 = 2073;
    pub const WIN_BLUR: u32 = 2074;
    pub const WIN_SHADOW: u32 = 2075;
    pub const DIM: u32 = 2076;
    pub const SAVER: u32 = 2080;
    pub const SYS_SHOWN: u32 = 2090;
    pub const SYS_UP: u32 = 2091;
    pub const SYS_DOWN: u32 = 2092;
    pub const SYS_HIDDEN: u32 = 2093;
}

/// Title and description of a System panel section.
fn system_widget_info(id: &str) -> (&'static str, &'static str) {
    match id {
        "host" => ("HOST", "host name, uptime, kernel, load"),
        "cpu" => ("CPU", "model, frequency, per-core load"),
        "memory" => ("MEMORY", "the eDEX point grid and swap"),
        "gpu" => ("GPU", "load, VRAM, clock, power per card"),
        "temperatures" => ("TEMPERATURES", "hottest sensors"),
        "network" => ("NETWORK", "interface, address, traffic graphs"),
        "storage" => ("STORAGE", "every drive, mounted or not"),
        "processes" => ("PROCESSES", "top processes; fills the space left"),
        _ => ("?", ""),
    }
}

const MODES: [&str; 2] = ["desktop", "classic"];
const BAR_POS: [&str; 2] = ["top", "bottom"];
const BAR_STYLES: [&str; 3] = ["edex", "pill", "flat"];
const DOCKS: [&str; 3] = ["off", "bottom", "left"];
const CURVES: [&str; 3] = ["edex", "spring", "linear"];

fn idx(options: &[&str], v: &str) -> usize {
    options.iter().position(|o| *o == v).unwrap_or(0)
}

fn join(v: &[String]) -> String {
    v.join(", ")
}

/// Parse a comma list, keeping only known names (in the given order).
fn parse_list(text: &str, allowed: &[&str]) -> Vec<String> {
    text.split([',', ' '])
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| allowed.contains(&s.as_str()))
        .fold(Vec::new(), |mut acc, s| {
            if !acc.contains(&s) {
                acc.push(s);
            }
            acc
        })
}

/// The System panel row the selection points at (it can outlive a removed last row).
fn selected_widget(sel: usize, len: usize) -> usize {
    sel.min(len.saturating_sub(1))
}

/// The accent field: empty (the theme's), or `#rrggbb` / `#rrggbbaa` (the `#` may be left out).
fn accent_colour(text: &str) -> Result<String, ()> {
    let t = text.trim();
    if t.is_empty() {
        return Ok(String::new());
    }
    let hex = t.strip_prefix('#').unwrap_or(t);
    if matches!(hex.len(), 6 | 8) && hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        Ok(format!("#{}", hex.to_ascii_lowercase()))
    } else {
        Err(())
    }
}

/// The Look sections at the top of Settings.
pub fn sections(app: &App, form: Form) -> Form {
    let p = &app.desktop.preset;
    let list = app
        .desktop
        .store
        .as_ref()
        .map(|s| s.list())
        .unwrap_or_default();
    let names: Vec<String> = list
        .iter()
        .map(|i| {
            if i.builtin {
                i.name.clone()
            } else {
                format!("{} *", i.name)
            }
        })
        .collect();
    let sel = list
        .iter()
        .position(|i| i.id == app.config.appearance.preset)
        .unwrap_or(0);
    let custom = list.get(sel).is_some_and(|i| !i.builtin);
    let themes: Vec<String> = app.themes.keys().cloned().collect();
    let theme_sel = themes
        .iter()
        .position(|t| *t == p.palette.theme)
        .unwrap_or(0);
    let mut gallery = vec![
        button(id::GALLERY, "See every preset side by side", "GALLERY"),
        choice_owned(id::PRESET, "Preset (applies live)", names, sel),
        note(
            0,
            &format!(
                "{}{}",
                p.description,
                if app.desktop.saving {
                    "\nBattery saver is on: blur, scanlines and animations are off while unplugged."
                } else {
                    ""
                }
            ),
        ),
    ];
    if custom {
        gallery.push(button(
            id::RESET,
            "Your changes are stored as differences from the original preset",
            "RESET TO ORIGINAL",
        ));
    }
    gallery.push(button(
        id::EXPORT,
        "Export this preset to ~/eDEX-<preset>.toml",
        "EXPORT",
    ));
    gallery.push(text(
        id::IMPORT_PATH,
        "Import a preset file",
        &app.scratch.preset_import,
        "/path/to/look.toml",
    ));
    gallery.push(button(id::IMPORT, "", "IMPORT"));
    let s = &p.surfaces;
    let l = &p.layout;
    let a = &p.animations;
    let h = &p.hyprland;
    form.section("Look preset", gallery)
        .section(
            "Palette",
            vec![
                choice_owned(id::THEME, "Colour theme", themes, theme_sel),
                text(
                    id::ACCENT,
                    "Accent override",
                    &p.palette.accent,
                    "#00d4ff (empty = theme)",
                ),
                toggle(
                    id::ACCENT_WALL,
                    "Accent from the wallpaper",
                    p.palette.accent_from_wallpaper,
                ),
                text(
                    id::WALLPAPER,
                    "Wallpaper (desktop mode)",
                    &app.config.appearance.wallpaper,
                    "~/Pictures/wallpaper.jpg (empty = eDEX hex lattice)",
                ),
            ],
        )
        .section(
            "Typography",
            vec![
                text(id::UI_FONT, "UI font", &p.typography.ui_font, "Inter"),
                text(
                    id::MONO_FONT,
                    "Mono font",
                    &p.typography.mono_font,
                    "JetBrainsMono Nerd Font",
                ),
                slider(
                    id::UI_SIZE,
                    "UI size",
                    p.typography.ui_size,
                    8.0,
                    24.0,
                    1.0,
                    " px",
                ),
                slider(
                    id::MONO_SIZE,
                    "Terminal size",
                    p.typography.mono_size,
                    8.0,
                    24.0,
                    1.0,
                    " px",
                ),
            ],
        )
        .section(
            "Surfaces",
            vec![
                slider(
                    id::OPACITY,
                    "Panel opacity",
                    s.panel_opacity * 100.0,
                    20.0,
                    100.0,
                    5.0,
                    "%",
                ),
                toggle(id::BLUR, "Blur behind panels", s.blur),
                slider(id::RADIUS, "Corner radius", s.radius, 0.0, 24.0, 1.0, " px"),
                slider(
                    id::BORDER,
                    "Border width",
                    s.border_width,
                    0.0,
                    3.0,
                    1.0,
                    " px",
                ),
                slider(id::GLOW, "Glow", s.glow * 100.0, 0.0, 100.0, 10.0, "%"),
                slider(
                    id::SCANLINES,
                    "Scanlines",
                    s.scanlines * 100.0,
                    0.0,
                    40.0,
                    2.0,
                    "%",
                ),
                toggle(id::SHADOWS, "Shadows", s.shadows),
            ],
        )
        .section(
            "Layout",
            vec![
                choice(
                    id::MODE,
                    "Mode (desktop: bar + full-width apps; classic: the eDEX canvas)",
                    &MODES,
                    idx(&MODES, &l.mode),
                ),
                choice(
                    id::BAR_POS,
                    "Bar position",
                    &BAR_POS,
                    idx(&BAR_POS, &l.bar.position),
                ),
                choice(
                    id::BAR_STYLE,
                    "Bar style",
                    &BAR_STYLES,
                    idx(&BAR_STYLES, &l.bar.style),
                ),
                text(
                    id::BAR_LEFT,
                    "Bar left (in order)",
                    &join(&l.bar.left),
                    &BAR_SEGMENTS.join(", "),
                ),
                text(id::BAR_CENTER, "Bar centre", &join(&l.bar.center), "clock"),
                text(
                    id::BAR_RIGHT,
                    "Bar right",
                    &join(&l.bar.right),
                    "network, volume, battery",
                ),
                text(
                    id::LEFT_SB,
                    "Left sidebar tabs",
                    &join(&l.left_sidebar),
                    &SIDEBAR_WIDGETS.join(", "),
                ),
                text(
                    id::RIGHT_SB,
                    "Right sidebar widgets",
                    &join(&l.right_sidebar),
                    "quick-toggles, notifications, calendar, media",
                ),
                choice(
                    id::DOCK,
                    "Dock",
                    &DOCKS[..2],
                    idx(&DOCKS, &l.dock.mode).min(1),
                ),
                toggle(
                    id::DOCK_AUTOHIDE,
                    "Hide the dock until the pointer reaches it",
                    l.dock.autohide,
                ),
                text(
                    id::DOCK_PINNED,
                    "Pinned apps (desktop ids)",
                    &join(&l.dock.pinned),
                    "brave-browser, steam",
                ),
                toggle(
                    id::DROPDOWN,
                    "Drop-down terminal (SUPER+`)",
                    l.dropdown_terminal,
                ),
                text(
                    id::LEFT_PANELS,
                    "Classic left panel tabs (filesystem stays first; or use + in the panel)",
                    &join(&l.left_panels),
                    &CLASSIC_PANELS.join(", "),
                ),
                text(
                    id::RIGHT_PANELS,
                    "Classic right panel tabs (system stays first)",
                    &join(&l.right_panels),
                    "system, agents",
                ),
                note(0, &format!("Bar segments: {}.", BAR_SEGMENTS.join(", "))),
            ],
        )
        .section("System panel", system_panel(app))
        .section(
            "Animations",
            vec![
                toggle(id::ANIM, "Animations", a.enabled),
                slider(id::ANIM_SPEED, "Speed", a.speed, 0.25, 3.0, 0.25, "x"),
                choice(id::ANIM_CURVE, "Curve", &CURVES, idx(&CURVES, &a.curve)),
            ],
        )
        .section(
            "Windows (Hyprland)",
            vec![
                slider(
                    id::GAPS_IN,
                    "Inner gaps",
                    h.gaps_in as f32,
                    0.0,
                    32.0,
                    1.0,
                    " px",
                ),
                slider(
                    id::GAPS_OUT,
                    "Outer gaps",
                    h.gaps_out as f32,
                    0.0,
                    48.0,
                    1.0,
                    " px",
                ),
                slider(
                    id::WIN_BORDER,
                    "Border",
                    h.border_size as f32,
                    0.0,
                    6.0,
                    1.0,
                    " px",
                ),
                slider(
                    id::ROUNDING,
                    "Rounding",
                    h.rounding as f32,
                    0.0,
                    24.0,
                    1.0,
                    " px",
                ),
                toggle(id::WIN_BLUR, "Blur behind transparent windows", h.blur),
                toggle(id::WIN_SHADOW, "Window shadows", h.shadow),
                slider(
                    id::DIM,
                    "Dim inactive windows",
                    h.dim_inactive * 100.0,
                    0.0,
                    50.0,
                    5.0,
                    "%",
                ),
                toggle(
                    id::SAVER,
                    "Battery saver when unplugged (no blur, scanlines or animations)",
                    p.power.battery_saver,
                ),
            ],
        )
}

/// Settings → Look → System panel: the classic System panel's sections in order, with move
/// and remove, and the hidden ones to add back.
fn system_panel(app: &App) -> Vec<ui::form::Control> {
    let l = &app.desktop.preset.layout;
    let sel = selected_widget(app.scratch.sys_widget, l.system_widgets.len());
    let shown = l
        .system_widgets
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let (title, detail) = system_widget_info(w);
            item(format!("{}. {title}", i + 1), detail, i == sel, None)
        })
        .collect();
    let hidden = l
        .hidden_system_widgets()
        .into_iter()
        .map(|w| {
            let (title, detail) = system_widget_info(w);
            item(title, detail, false, None)
        })
        .collect();
    let mut up = button(id::SYS_UP, "Move the selected section", "MOVE UP");
    let mut down = button(id::SYS_DOWN, "", "MOVE DOWN");
    if sel == 0 || l.system_widgets.is_empty() {
        up = up.disabled();
    }
    if sel + 1 >= l.system_widgets.len() {
        down = down.disabled();
    }
    vec![
        list(
            id::SYS_SHOWN,
            "Sections, top to bottom (click to select)",
            shown,
            Some("REMOVE"),
            "no sections: the panel is empty",
        ),
        up,
        down,
        list(
            id::SYS_HIDDEN,
            "Hidden sections",
            hidden,
            Some("ADD"),
            "every section is shown",
        ),
        note(
            0,
            "Classic layout. In the panel, right click a section header: ▲ ▼ move it, + adds a section below it, ✕ removes it, ⚙ opens these settings.",
        ),
    ]
}

/// Apply a change from the Look controls.
pub fn on_change(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, ch: Change) {
    let num = |ch: &Change| match ch {
        Change::Slider(v) => Some(*v),
        _ => None,
    };
    let flag = |ch: &Change| match ch {
        Change::Toggle(v) => Some(*v),
        _ => None,
    };
    let pick = |ch: &Change| match ch {
        Change::Choice(i) => Some(*i),
        _ => None,
    };
    let txt = |ch: &Change| match ch {
        Change::Text(t) => Some(t.clone()),
        _ => None,
    };
    match id {
        id::PRESET => {
            if let Some(i) = pick(&ch) {
                let list = app.desktop.store().list();
                if let Some(info) = list.get(i) {
                    let id = info.id.clone();
                    if let Err(e) = crate::desktop::set_preset(app, platform, &id) {
                        app.state.settings.status = Some(e);
                    }
                }
            }
            return;
        }
        id::GALLERY => {
            app.close_overlay(platform);
            app.open_overlay(platform, ui::state::OverlayKind::Gallery);
            return;
        }
        id::RESET => {
            let active = app.config.appearance.preset.clone();
            let parent = app.desktop.preset.extends.clone();
            let store = app.desktop.store().clone();
            if !parent.is_empty() && store.delete(&active).is_ok() {
                let _ = crate::desktop::set_preset(app, platform, &parent);
            }
            return;
        }
        id::EXPORT => {
            let active = app.config.appearance.preset.clone();
            let file = std::env::var_os("HOME")
                .map(std::path::PathBuf::from)
                .unwrap_or_default()
                .join(format!("eDEX-{active}.toml"));
            let store = app.desktop.store().clone();
            app.state.settings.status = Some(match store.export(&active, &file) {
                Ok(()) => format!("exported to {}", file.display()),
                Err(e) => format!("export failed: {e:#}"),
            });
            return;
        }
        id::IMPORT_PATH => {
            if let Some(t) = txt(&ch) {
                app.scratch.preset_import = t;
            }
            return;
        }
        id::IMPORT => {
            let path = shellexpand(&app.scratch.preset_import);
            let store = app.desktop.store().clone();
            match store.import(std::path::Path::new(&path)) {
                Ok(new_id) => {
                    let _ = crate::desktop::set_preset(app, platform, &new_id);
                    app.state.settings.status = Some(format!("imported as {new_id}"));
                }
                Err(e) => app.state.settings.status = Some(format!("import failed: {e:#}")),
            }
            return;
        }
        id::WALLPAPER => {
            if let Some(t) = txt(&ch) {
                app.config.appearance.wallpaper = shellexpand(t.trim());
                app.commit_config(platform, false);
            }
            return;
        }
        _ => {}
    }
    let mut p: Preset = app.desktop.preset.clone();
    let themes: Vec<String> = app.themes.keys().cloned().collect();
    let changed = match id {
        id::THEME => pick(&ch)
            .and_then(|i| themes.get(i))
            .map(|t| p.palette.theme = t.clone()),
        id::ACCENT => match txt(&ch).map(|t| accent_colour(&t)) {
            Some(Ok(a)) => {
                p.palette.accent = a;
                Some(())
            }
            Some(Err(())) => {
                app.state.settings.status =
                    Some("accent not understood: use #rrggbb, for example #00d4ff".into());
                None
            }
            None => None,
        },
        id::ACCENT_WALL => flag(&ch).map(|v| p.palette.accent_from_wallpaper = v),
        id::UI_FONT => txt(&ch).map(|t| p.typography.ui_font = t.trim().to_string()),
        id::MONO_FONT => txt(&ch).map(|t| p.typography.mono_font = t.trim().to_string()),
        id::UI_SIZE => num(&ch).map(|v| p.typography.ui_size = v),
        id::MONO_SIZE => num(&ch).map(|v| p.typography.mono_size = v),
        id::OPACITY => num(&ch).map(|v| p.surfaces.panel_opacity = v / 100.0),
        id::BLUR => flag(&ch).map(|v| p.surfaces.blur = v),
        id::RADIUS => num(&ch).map(|v| p.surfaces.radius = v),
        id::BORDER => num(&ch).map(|v| p.surfaces.border_width = v),
        id::GLOW => num(&ch).map(|v| p.surfaces.glow = v / 100.0),
        id::SCANLINES => num(&ch).map(|v| p.surfaces.scanlines = v / 100.0),
        id::SHADOWS => flag(&ch).map(|v| p.surfaces.shadows = v),
        id::MODE => pick(&ch).map(|i| p.layout.mode = MODES[i.min(1)].into()),
        id::BAR_POS => pick(&ch).map(|i| p.layout.bar.position = BAR_POS[i.min(1)].into()),
        id::BAR_STYLE => pick(&ch).map(|i| p.layout.bar.style = BAR_STYLES[i.min(2)].into()),
        id::BAR_LEFT => txt(&ch).map(|t| p.layout.bar.left = parse_list(&t, &BAR_SEGMENTS)),
        id::BAR_CENTER => txt(&ch).map(|t| p.layout.bar.center = parse_list(&t, &BAR_SEGMENTS)),
        id::BAR_RIGHT => txt(&ch).map(|t| p.layout.bar.right = parse_list(&t, &BAR_SEGMENTS)),
        id::LEFT_SB => txt(&ch).map(|t| p.layout.left_sidebar = parse_list(&t, &SIDEBAR_WIDGETS)),
        id::RIGHT_SB => txt(&ch).map(|t| p.layout.right_sidebar = parse_list(&t, &SIDEBAR_WIDGETS)),
        id::DOCK => pick(&ch).map(|i| p.layout.dock.mode = DOCKS[i.min(1)].into()),
        id::DOCK_AUTOHIDE => flag(&ch).map(|v| p.layout.dock.autohide = v),
        id::DOCK_PINNED => txt(&ch).map(|t| {
            p.layout.dock.pinned = t
                .split(',')
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .collect()
        }),
        id::DROPDOWN => flag(&ch).map(|v| p.layout.dropdown_terminal = v),
        id::LEFT_PANELS => txt(&ch).map(|t| p.layout.left_panels = parse_list(&t, &CLASSIC_PANELS)),
        id::RIGHT_PANELS => {
            txt(&ch).map(|t| p.layout.right_panels = parse_list(&t, &CLASSIC_PANELS))
        }
        id::SYS_SHOWN => match ch {
            Change::ListSelect(i) => {
                app.scratch.sys_widget = i;
                None
            }
            Change::ListAction(i) => p.layout.remove_system_widget(i).then_some(()),
            _ => None,
        },
        id::SYS_UP | id::SYS_DOWN => {
            // The highlighted row (the selection may point past a removed last section).
            let sel = selected_widget(app.scratch.sys_widget, p.layout.system_widgets.len());
            let delta = if id == id::SYS_UP { -1 } else { 1 };
            p.layout.move_system_widget(sel, delta).then(|| {
                app.scratch.sys_widget = (sel as i32 + delta).max(0) as usize;
            })
        }
        id::SYS_HIDDEN => match ch {
            Change::ListAction(i) | Change::ListSelect(i) => {
                let hidden = p.layout.hidden_system_widgets();
                hidden
                    .get(i)
                    .is_some_and(|w| p.layout.add_system_widget(w))
                    .then_some(())
            }
            _ => None,
        },
        id::ANIM => flag(&ch).map(|v| p.animations.enabled = v),
        id::ANIM_SPEED => num(&ch).map(|v| p.animations.speed = v),
        id::ANIM_CURVE => pick(&ch).map(|i| p.animations.curve = CURVES[i.min(2)].into()),
        id::GAPS_IN => num(&ch).map(|v| p.hyprland.gaps_in = v as u32),
        id::GAPS_OUT => num(&ch).map(|v| p.hyprland.gaps_out = v as u32),
        id::WIN_BORDER => num(&ch).map(|v| p.hyprland.border_size = v as u32),
        id::ROUNDING => num(&ch).map(|v| p.hyprland.rounding = v as u32),
        id::WIN_BLUR => flag(&ch).map(|v| p.hyprland.blur = v),
        id::WIN_SHADOW => flag(&ch).map(|v| p.hyprland.shadow = v),
        id::DIM => num(&ch).map(|v| p.hyprland.dim_inactive = v / 100.0),
        id::SAVER => flag(&ch).map(|v| p.power.battery_saver = v),
        _ => None,
    };
    if changed.is_none() {
        return;
    }
    p.sanitize();
    if p == app.desktop.preset {
        return;
    }
    let active = app.config.appearance.preset.clone();
    let store = app.desktop.store().clone();
    match store.customise(&active, &p) {
        Ok(new_id) => {
            app.config.appearance.preset = new_id;
            crate::desktop::load_preset(app);
            app.commit_config(platform, true);
            crate::desktop::sync_dock(app, platform);
        }
        Err(e) => app.state.settings.status = Some(format!("cannot save: {e:#}")),
    }
}

fn shellexpand(p: &str) -> String {
    match p.strip_prefix("~/") {
        Some(rest) => std::env::var("HOME")
            .map(|h| format!("{h}/{rest}"))
            .unwrap_or_else(|_| p.to_string()),
        None => p.to_string(),
    }
}

/// Settings → Look, scrolled to the System panel section (from the panel's ⚙ button).
pub fn open_system_section(app: &mut App, platform: &mut Platform<AppEvent>) {
    app.open_overlay(platform, ui::state::OverlayKind::Settings);
    crate::forms::settings::select_tab(app, crate::forms::settings::TAB_APPEARANCE);
    // The form area of the last frame gives the value column width; before the first frame of
    // the overlay a typical width is close enough to land on the heading.
    let line = app.state.metrics.line;
    let width = app
        .hits
        .values()
        .find_map(|h| h.rect_of(ui::hit::HitTarget::FormArea))
        .map(|a| a.w)
        .unwrap_or(900.0);
    let value_w = width - (width * 0.42).round() - 16.0;
    if let Some(y) = ui::overlays::form_view::section_y(
        &app.state.settings,
        "System panel",
        line,
        value_w,
        ui::overlays::form_view::chip_unit(&app.state.metrics),
    ) {
        app.state.settings.form_state.scroll_target = Some((y - line * 2.0).max(0.0));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_keep_known_names_in_order() {
        assert_eq!(
            parse_list("clock, Battery,bogus, clock tray", &BAR_SEGMENTS),
            ["clock", "battery", "tray"]
        );
        assert!(parse_list("", &SIDEBAR_WIDGETS).is_empty());
    }

    #[test]
    fn move_buttons_use_the_highlighted_section() {
        // Seven sections left after removing the eighth: the highlight (and MOVE UP) is on 6.
        assert_eq!(selected_widget(7, 7), 6);
        assert_eq!(selected_widget(2, 7), 2);
        assert_eq!(selected_widget(3, 0), 0);
    }

    #[test]
    fn accent_is_a_colour_or_empty() {
        assert_eq!(accent_colour("  ").as_deref(), Ok(""));
        assert_eq!(accent_colour("#00D4FF").as_deref(), Ok("#00d4ff"));
        assert_eq!(accent_colour("00d4ff").as_deref(), Ok("#00d4ff"));
        assert_eq!(accent_colour("#00d4ff80").as_deref(), Ok("#00d4ff80"));
        assert!(accent_colour("red").is_err());
        assert!(accent_colour("#00d4f").is_err());
        // Multi-byte text of a hex length never reaches the byte-slicing colour parser.
        assert!(accent_colour("#aéééb").is_err());
    }
}
