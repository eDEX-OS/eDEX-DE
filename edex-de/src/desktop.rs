//! Look presets and desktop mode: preset resolution and live switching, the bar, sidebars,
//! quick toggles, the drop-down terminal and the battery-saver override.

use std::{
    path::PathBuf,
    process::{Child, Command, Stdio},
};

use platform::{button, Platform};
use settings::preset::{Preset, PresetStore};
use system::SysRequest;
use tracing::{info, warn};
use ui::{
    hit::{BarItem, SidebarItem},
    look::{BarStyle, LayoutMode, Look},
    overlays::sidebar::QUICK_TOGGLES,
    state::OverlayKind,
};

use crate::{app::App, events::AppEvent};

/// Desktop-mode runtime state kept on the app.
#[derive(Default)]
pub struct DesktopState {
    pub store: Option<PresetStore>,
    /// The resolved active preset (before the battery override).
    pub preset: Preset,
    pub on_battery: bool,
    /// Battery saver currently applied.
    pub saving: bool,
    pub idle_inhibitor: Option<std::os::fd::OwnedFd>,
    pub recorder: Option<(Child, PathBuf)>,
    pub mpris: Option<desktop_bus::MprisState>,
    pub tray: Vec<desktop_bus::TrayItem>,
    /// Open tray menu: service and the path of submenu ids from the root.
    pub menu: Option<(String, desktop_bus::MenuNode, Vec<i32>)>,
    /// Wallpaper path currently loaded (or loading).
    pub wallpaper_path: Option<PathBuf>,
    /// Gallery thumbnails by preset id + content.
    pub thumbs: std::collections::HashMap<String, std::sync::Arc<ui::scene::ImageData>>,
}

impl DesktopState {
    pub fn store(&mut self) -> &PresetStore {
        self.store.get_or_insert_with(PresetStore::default)
    }

    /// Recompute [`Self::saving`] from the active preset and the power source. True when it
    /// changed.
    pub fn update_saving(&mut self) -> bool {
        let saving = self.preset.power.battery_saver && self.on_battery;
        let changed = saving != self.saving;
        self.saving = saving;
        changed
    }
}

/// Resolve the configured preset and mirror it into the config (theme, fonts, WM look).
pub fn load_preset(app: &mut App) {
    let id = app.config.appearance.preset.clone();
    let preset = app.desktop.store().resolve_or_default(&id);
    info!(preset = %id, name = %preset.name, mode = %preset.layout.mode, "look preset");
    app.desktop.preset = preset.clone();
    // A different preset may turn the battery saver on or off while unplugged.
    app.desktop.update_saving();
    app.config.apply_preset(&effective(app));
}

/// The preset with the battery-saver override applied when it is active.
pub fn effective(app: &App) -> Preset {
    let p = &app.desktop.preset;
    if p.power.battery_saver && app.desktop.on_battery {
        p.for_battery()
    } else {
        p.clone()
    }
}

/// The shell look for a preset (pure; the preset name is the preset's own).
pub fn look_from_preset(p: &Preset) -> Look {
    let l = &p.layout;
    Look {
        mode: if p.is_desktop() {
            LayoutMode::Desktop
        } else {
            LayoutMode::Classic
        },
        bar_bottom: l.bar.position == "bottom",
        bar_height: l.bar.height,
        bar_style: match l.bar.style.as_str() {
            "pill" => BarStyle::Pill,
            "flat" => BarStyle::Flat,
            _ => BarStyle::Edex,
        },
        bar_left: l.bar.left.clone(),
        bar_center: l.bar.center.clone(),
        bar_right: l.bar.right.clone(),
        left_sidebar: l.left_sidebar.clone(),
        right_sidebar: l.right_sidebar.clone(),
        dock: l.dock.mode != "off",
        dock_autohide: l.dock.autohide,
        dock_pinned: l.dock.pinned.clone(),
        dropdown_terminal: l.dropdown_terminal,
        panel_opacity: p.surfaces.panel_opacity,
        radius: p.surfaces.radius,
        border_width: p.surfaces.border_width,
        glow: p.surfaces.glow,
        scanlines: p.surfaces.scanlines,
        shadows: p.surfaces.shadows,
        animations: p.animations.enabled,
        anim_speed: p.animations.speed,
        preset_name: p.name.clone(),
        left_panels: l.left_panels.clone(),
        right_panels: l.right_panels.clone(),
        left_active: l.left_active,
        right_active: l.right_active,
        system_widgets: l.system_widgets.clone(),
    }
}

/// Set the look-dependent parts of the layout config (desktop bar height and edge, dock
/// reserve) for a UI line height.
pub fn apply_look_layout(look: &Look, line: f32, cfg: &mut ui::LayoutConfig) {
    cfg.desktop_bar = if look.is_desktop() {
        look.bar_h(line)
    } else {
        0.0
    };
    cfg.bar_bottom = look.bar_bottom;
    cfg.dock_reserve = 0.0;
}

/// Fill `state.look` and the layout config from the effective preset.
pub fn apply_look(app: &mut App) {
    let p = effective(app);
    let mut look = look_from_preset(&p);
    if app.desktop.saving {
        look.preset_name = format!("{} · battery saver", p.name);
    }
    apply_look_layout(&look, app.state.metrics.line, &mut app.state.layout_cfg);
    if !look.left_sidebar.is_empty() {
        app.state.left_tab = app.state.left_tab.min(look.left_sidebar.len() - 1);
    }
    app.state.look = look;
    ensure_wallpaper(app);
}

/// The accent for the theme: the preset's `palette.accent`, or the wallpaper's when the preset
/// asks for that and one is loaded.
pub fn accent(app: &App) -> Option<ui::Color> {
    let p = &app.desktop.preset;
    if p.palette.accent_from_wallpaper {
        if let Some(c) = wallpaper_accent(app) {
            return Some(c);
        }
    }
    ui::geometry::parse_color(&p.palette.accent)
}

/// Hyprland look values for the export.
pub fn look_export(app: &App) -> settings::hypr_export::LookExport {
    let t = &app.state.theme;
    let hex = |c: ui::Color, a: u8| {
        let b = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
        format!(
            "rgba({:02x}{:02x}{:02x}{:02x})",
            b(c[0]),
            b(c[1]),
            b(c[2]),
            a
        )
    };
    settings::hypr_export::LookExport::from_preset(
        &effective(app),
        &hex(t.border, 0xee),
        &hex(t.border, 0x33),
    )
}

/// Switch to preset `id` live: the shell re-layouts and Hyprland reloads the eDEX config.
pub fn set_preset(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    id: &str,
) -> Result<(), String> {
    let store = app.desktop.store().clone();
    store.resolve(id).map_err(|e| format!("{e:#}"))?;
    if app.state.overlay.is_some_and(is_desktop_overlay) {
        app.close_overlay(platform);
    }
    app.config.appearance.preset = id.to_string();
    load_preset(app);
    app.commit_config(platform, true);
    let label = format!("LOOK: {}", app.desktop.preset.name.to_ascii_uppercase());
    crate::ipc_handler::show_osd(app, platform, &label, -1.0, false);
    Ok(())
}

/// Cycle through the presets (SUPER+CTRL+P).
pub fn next_preset(app: &mut App, platform: &mut Platform<AppEvent>) {
    let list = app.desktop.store().list();
    if list.is_empty() {
        return;
    }
    let cur = list
        .iter()
        .position(|i| i.id == app.config.appearance.preset)
        .unwrap_or(0);
    let next = list[(cur + 1) % list.len()].id.clone();
    if let Err(e) = set_preset(app, platform, &next) {
        warn!("preset {next}: {e}");
    }
}

/// SUPER+Left Alt: switch between the two looks of Settings → Hotkeys → Theme switch. A
/// customised variant ("classic-custom") counts as its base and is preferred when switching to it.
pub fn toggle_theme_pair(app: &mut App, platform: &mut Platform<AppEvent>) {
    let pair = app.config.hotkeys.theme_pair.clone();
    let (a, b) = match pair.as_slice() {
        [a, b, ..] if !a.is_empty() && !b.is_empty() => (a.clone(), b.clone()),
        _ => ("classic".to_string(), "hybrid".to_string()),
    };
    let cur = app.config.appearance.preset.clone();
    let base = |id: &str| id.trim_end_matches("-custom").to_string();
    let target = if base(&cur) == base(&a) { b } else { a };
    let ids: Vec<String> = app
        .desktop
        .store()
        .list()
        .into_iter()
        .map(|i| i.id)
        .collect();
    let custom = format!("{}-custom", base(&target));
    let pick = if ids.contains(&custom) {
        custom
    } else {
        target
    };
    if let Err(e) = set_preset(app, platform, &pick) {
        warn!("theme switch to {pick}: {e}");
    }
}

/// Store edits made through the classic settings fields as a "(custom)" preset.
pub fn customise_from_config(app: &mut App) {
    let mut edited = app.desktop.preset.clone();
    app.config.edit_preset(&mut edited);
    if edited == app.desktop.preset {
        return;
    }
    let active = app.config.appearance.preset.clone();
    let store = app.desktop.store().clone();
    match store.customise(&active, &edited) {
        Ok(id) => {
            info!(preset = %id, "saved custom preset");
            app.config.appearance.preset = id;
            app.desktop.preset = store.resolve_or_default(&app.config.appearance.preset);
        }
        Err(e) => warn!("cannot save the custom preset: {e:#}"),
    }
}

/// Re-check the power source; switches the battery saver on or off. True when it changed.
pub fn poll_power_source(app: &mut App) -> bool {
    let on_battery = on_battery();
    if on_battery == app.desktop.on_battery {
        return false;
    }
    app.desktop.on_battery = on_battery;
    let changed = app.desktop.update_saving();
    if changed {
        info!(saving = app.desktop.saving, "battery saver");
    }
    changed
}

/// True when running on battery: a battery is present and no AC adapter is online.
pub fn on_battery() -> bool {
    let Ok(rd) = std::fs::read_dir("/sys/class/power_supply") else {
        return false;
    };
    let mut battery = false;
    for e in rd.flatten() {
        let p = e.path();
        let kind = std::fs::read_to_string(p.join("type")).unwrap_or_default();
        match kind.trim() {
            "Mains" | "USB" => {
                if std::fs::read_to_string(p.join("online")).is_ok_and(|s| s.trim() == "1") {
                    return false;
                }
            }
            "Battery" => {
                if std::fs::read_to_string(p.join("scope")).is_ok_and(|s| s.trim() == "Device") {
                    continue;
                }
                battery = true;
            }
            _ => {}
        }
    }
    battery
}

pub fn is_desktop_overlay(kind: OverlayKind) -> bool {
    matches!(
        kind,
        OverlayKind::LeftSidebar
            | OverlayKind::RightSidebar
            | OverlayKind::Terminal
            | OverlayKind::TrayMenu
    )
}

/// Status fields the bar and quick toggles show, from the backend caches.
pub fn sync_status(app: &mut App) {
    let s = &mut app.state.status;
    s.brightness = app
        .sys
        .brightness
        .available
        .then_some(app.sys.brightness.percent.min(100) as u8);
    s.wifi_on = app.sys.network.wifi_enabled;
    s.night_light = app.config.display.night_light;
    s.idle_inhibit = app.desktop.idle_inhibitor.is_some();
    s.recording = app.desktop.recorder.is_some();
    s.power_profile = if app.sys.power.profiles.is_empty() {
        String::new()
    } else {
        app.sys.power.profile.clone()
    };
}

fn media_cmd_on(app: &mut App, cmd: &str) {
    // A phone session in the MEDIA panel: the control goes to the phone.
    if let Some(id) = app.state.media.as_ref().and_then(|m| m.phone.clone()) {
        let action = match cmd {
            "next" => "next",
            "previous" => "prev",
            _ => "toggle",
        };
        crate::link::phone_media(app, &id, action, None);
        return;
    }
    if let Some(bus) = &app.bus {
        match cmd {
            "next" => bus.next(None),
            "previous" => bus.previous(None),
            _ => bus.play_pause(None),
        }
    } else {
        let _ = launcher::runner::spawn_detached(&format!("playerctl {cmd}"), false);
    }
}

/// Media players / tray items changed.
pub fn on_bus(app: &mut App, ev: desktop_bus::BusEvent) {
    use desktop_bus::{BusEvent, ItemStatus, PlaybackStatus};
    match ev {
        BusEvent::MediaChanged(m) => {
            app.desktop.mpris = Some(m);
            sync_media(app);
            crate::link::laptop_media_changed(app);
            let _ = PlaybackStatus::Playing;
        }
        BusEvent::TrayChanged(t) => {
            // Passive items (idle apps) are kept but only listed in the overflow, after the
            // active ones (so bar hit indices of active items stay the item indices).
            let mut items = t.items;
            items.sort_by_key(|i| i.status == ItemStatus::Passive);
            app.desktop.tray = items;
            let mut views = Vec::new();
            for item in &app.desktop.tray {
                let attention = item.status == ItemStatus::NeedsAttention;
                let pix = if attention {
                    item.attention_icon.as_ref().or(item.icon.as_ref())
                } else {
                    item.icon.as_ref()
                };
                let name = if attention && !item.attention_icon_name.is_empty() {
                    &item.attention_icon_name
                } else {
                    &item.icon_name
                };
                let key = if let Some(p) = pix {
                    let key = format!(
                        "tray-pix:{}:{}x{}:{:x}",
                        item.service,
                        p.width,
                        p.height,
                        hash(&p.rgba)
                    );
                    if !app.state.icons.contains_key(&key) {
                        app.state.icons.insert(
                            key.clone(),
                            std::sync::Arc::new(ui::scene::ImageData::new(
                                p.width,
                                p.height,
                                p.rgba.clone(),
                            )),
                        );
                    }
                    Some(key)
                } else if !name.is_empty() {
                    let key = format!("icon:{name}");
                    let extra = if item.icon_theme_path.is_empty() {
                        Vec::new()
                    } else {
                        vec![PathBuf::from(&item.icon_theme_path)]
                    };
                    app.icons.request(
                        &key,
                        crate::icons::IconSource::Named {
                            name: name.clone(),
                            extra_dirs: extra,
                        },
                        tray_icon_px(app),
                    );
                    Some(key)
                } else {
                    None
                };
                views.push(ui::state::TrayView {
                    id: item.service.clone(),
                    title: if item.title.is_empty() {
                        item.id.clone()
                    } else {
                        item.title.clone()
                    },
                    needs_attention: attention,
                    passive: item.status == ItemStatus::Passive,
                    icon: key,
                });
            }
            app.state.tray = views;
        }
        BusEvent::MenuChanged { service, menu } => {
            match (menu, &mut app.desktop.menu) {
                (Some(root), Some((s, node, _))) if *s == service => *node = root,
                (None, Some((s, _, _))) if *s == service => app.desktop.menu = None,
                _ => {}
            }
            sync_tray_menu(app);
            app.mark_overlay_dirty();
        }
    }
    app.mark_canvas_dirty();
}

fn hash(data: &[u8]) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    data.hash(&mut h);
    h.finish()
}

fn tray_icon_px(app: &App) -> u32 {
    let scale = app.outputs.first().map(|_| 2).unwrap_or(1);
    ((app.state.metrics.line * 1.6 * 0.62).round() as u32 * scale).max(16)
}

/// Copy the active player into the UI state (also on the animation tick while playing).
pub fn sync_media(app: &mut App) {
    // Album art loads once per URL on the icon worker.
    let art_url = app
        .desktop
        .mpris
        .as_ref()
        .and_then(|m| m.active_player())
        .and_then(|p| p.art_url.clone());
    let art = art_url.and_then(|url| {
        let src = crate::icons::art_source(&url)?;
        let key = format!("art:{url}");
        app.icons.request(&key, src, 256);
        Some(key)
    });
    let view = app.desktop.mpris.as_ref().and_then(|m| {
        let p = m.active_player()?;
        if p.title.is_empty() && p.status == desktop_bus::PlaybackStatus::Stopped {
            return None;
        }
        Some(ui::state::MediaView {
            player: p.identity.clone(),
            title: p.title.clone(),
            artist: p.artist.clone(),
            playing: p.status == desktop_bus::PlaybackStatus::Playing,
            position: Some(p.position_now().as_secs_f64()),
            length: p.length.map(|l| l.as_secs_f64()),
            art: art.clone(),
            can_prev: p.can_go_previous,
            can_next: p.can_go_next,
            can_toggle: if p.status == desktop_bus::PlaybackStatus::Playing {
                p.can_pause
            } else {
                p.can_play
            },
            phone: None,
        })
    });
    // Phone media sessions (eDEX Link) are a source too: shown when no laptop player plays.
    let phone = crate::link::phone_media_view(app, view.as_ref().map(|v| v.playing));
    app.state.media = phone.or(view);
}

/// Left click on a tray icon: activate (or open its menu); right click: the menu.
pub fn tray_click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    index: usize,
    btn: u32,
    x: i32,
    y: i32,
    anchor: Option<(f32, f32)>,
) {
    if index == TRAY_OVERFLOW {
        // The "+N" chip: every tray item as a menu row.
        app.state.tray_menu = Some(ui::state::TrayMenuView {
            title: "Tray".into(),
            item: 0,
            rows: app
                .desktop
                .tray
                .iter()
                .enumerate()
                .map(|(i, t)| ui::state::TrayMenuRow {
                    id: i as i32,
                    label: format!(
                        "{}{}",
                        if t.title.is_empty() { &t.id } else { &t.title },
                        if t.status == desktop_bus::ItemStatus::Passive {
                            "  (idle)"
                        } else {
                            ""
                        }
                    ),
                    enabled: true,
                    separator: false,
                    toggle: None,
                    submenu: t.menu.is_some(),
                })
                .collect(),
            nested: false,
            anchor,
            overflow: true,
        });
        app.open_overlay(platform, OverlayKind::TrayMenu);
        return;
    }
    let Some(item) = app.desktop.tray.get(index).cloned() else {
        return;
    };
    let Some(bus) = &app.bus else {
        return;
    };
    let wants_menu = btn == button::RIGHT || item.item_is_menu;
    if wants_menu && item.menu.is_some() {
        bus.open_menu(&item.service);
        app.desktop.menu = Some((
            item.service.clone(),
            desktop_bus::MenuNode::new(0),
            Vec::new(),
        ));
        app.state.tray_menu = Some(ui::state::TrayMenuView {
            title: if item.title.is_empty() {
                item.id.clone()
            } else {
                item.title.clone()
            },
            item: index,
            rows: Vec::new(),
            nested: false,
            anchor,
            overflow: false,
        });
        app.open_overlay(platform, OverlayKind::TrayMenu);
    } else if btn == button::RIGHT {
        bus.context_menu(&item.service, x, y);
    } else if btn == button::MIDDLE {
        bus.tray(
            &item.service,
            desktop_bus::TrayCommand::SecondaryActivate { x, y },
        );
    } else {
        bus.activate(&item.service, x, y);
    }
}

/// Rebuild the menu rows from the open menu level.
pub fn sync_tray_menu(app: &mut App) {
    let Some((_, root, path)) = &app.desktop.menu else {
        app.state.tray_menu = None;
        return;
    };
    let mut node = root;
    for id in path {
        match node.children.iter().find(|c| c.id == *id) {
            Some(c) => node = c,
            None => break,
        }
    }
    let rows = node
        .children
        .iter()
        .filter(|c| c.visible)
        .map(|c| ui::state::TrayMenuRow {
            id: c.id,
            label: c.label.clone(),
            enabled: c.enabled,
            separator: c.kind == desktop_bus::MenuItemType::Separator,
            toggle: if c.toggle_type == desktop_bus::ToggleType::None {
                None
            } else {
                Some(c.toggle_state.unwrap_or(false))
            },
            submenu: c.submenu || !c.children.is_empty(),
        })
        .collect();
    if let Some(v) = &mut app.state.tray_menu {
        v.rows = rows;
        v.nested = !path.is_empty();
    }
}

/// Hit index of the tray overflow ("+N") chip.
pub const TRAY_OVERFLOW: usize = ui::hit::TRAY_OVERFLOW;

/// A row of the open tray menu was clicked (`u32::MAX` = back).
pub fn tray_menu_click(app: &mut App, platform: &mut Platform<AppEvent>, row: u32) {
    if let Some(m) = app.state.tray_menu.as_ref().filter(|m| m.overflow) {
        // Overflow list: the row is a tray item; items with a menu open it there.
        let anchor = m.anchor;
        let i = m.rows.get(row as usize).map(|r| r.id as usize);
        app.close_overlay_now(platform);
        if let Some(i) = i {
            tray_click(app, platform, i, button::LEFT, 0, 0, anchor);
        }
        return;
    }
    let Some((service, _, path)) = app.desktop.menu.as_mut() else {
        return;
    };
    let service = service.clone();
    if row == u32::MAX {
        path.pop();
        sync_tray_menu(app);
        return;
    }
    let Some(r) = app
        .state
        .tray_menu
        .as_ref()
        .and_then(|m| m.rows.get(row as usize))
        .cloned()
    else {
        return;
    };
    if r.submenu {
        if let Some(bus) = &app.bus {
            bus.tray(&service, desktop_bus::TrayCommand::MenuAboutToShow(r.id));
        }
        if let Some((_, _, path)) = app.desktop.menu.as_mut() {
            path.push(r.id);
        }
        sync_tray_menu(app);
        return;
    }
    if let Some(bus) = &app.bus {
        bus.menu_clicked(&service, r.id);
    }
    app.close_overlay(platform);
}

/// The tray menu overlay closed.
pub fn tray_menu_closed(app: &mut App) {
    if let Some((service, _, _)) = app.desktop.menu.take() {
        if let Some(bus) = &app.bus {
            bus.close_menu(&service);
        }
    }
    app.state.tray_menu = None;
}

/// Load the configured wallpaper (desktop mode) on a worker thread.
pub fn ensure_wallpaper(app: &mut App) {
    let path = app.config.appearance.wallpaper.trim().to_string();
    let want = (!path.is_empty() && app.state.look.is_desktop()).then(|| PathBuf::from(&path));
    if want == app.desktop.wallpaper_path {
        return;
    }
    app.desktop.wallpaper_path = want.clone();
    let Some(path) = want else {
        app.state.wallpaper = None;
        app.mark_canvas_dirty();
        return;
    };
    let (w, h) = app
        .outputs
        .iter()
        .map(|o| (o.size.0 * 2, o.size.1 * 2))
        .max()
        .unwrap_or((3840, 2400));
    let tx = app.tx.clone();
    std::thread::spawn(move || {
        let img = match raster::load_wallpaper(&path, w, h) {
            Ok(i) => Some(std::sync::Arc::new(i)),
            Err(e) => {
                warn!("wallpaper {}: {e:#}", path.display());
                None
            }
        };
        if let Ok(t) = tx.lock() {
            let _ = t.send(AppEvent::Wallpaper(img));
        }
    });
}

/// Wallpaper loaded: draw it and, when the preset asks, take the accent from it.
pub fn on_wallpaper(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    img: Option<std::sync::Arc<ui::scene::ImageData>>,
) {
    app.state.wallpaper = img;
    if app.desktop.preset.palette.accent_from_wallpaper {
        app.apply_config_to_state();
        app.export_hypr();
    }
    let _ = platform;
    app.mark_all_dirty();
}

/// The accent colour from the wallpaper, contrast-clamped against the theme background.
pub fn wallpaper_accent(app: &App) -> Option<ui::Color> {
    let img = app.state.wallpaper.as_ref()?;
    let [r, g, b] = raster::accent_color(img)?;
    let bg = app.state.theme.background;
    Some(raster::ensure_contrast([r, g, b, 1.0], bg, 4.5))
}

/// Clicks on desktop bar segments.
pub fn bar_click(app: &mut App, platform: &mut Platform<AppEvent>, item: BarItem, btn: u32) {
    match item {
        BarItem::Media | BarItem::MediaToggle => {
            if btn == button::RIGHT {
                app.toggle_overlay(platform, OverlayKind::RightSidebar);
            } else {
                media_cmd_on(app, "play-pause");
            }
        }
        BarItem::MediaPrev => media_cmd_on(app, "previous"),
        BarItem::MediaNext => media_cmd_on(app, "next"),
        BarItem::Sysmon => {
            if let Some(i) = app
                .state
                .look
                .left_sidebar
                .iter()
                .position(|w| w == "sysmon")
            {
                app.state.left_tab = i;
            }
            app.toggle_overlay(platform, OverlayKind::LeftSidebar);
        }
        BarItem::Aetheris if app.state.aetheris == ui::state::AetherisStatus::Unpaired => {
            app.open_overlay(platform, OverlayKind::Settings);
            crate::forms::settings::select_tab(app, crate::forms::settings::TAB_AETHERIS);
        }
        BarItem::Aetheris => {
            if let Some(i) = app
                .state
                .look
                .left_sidebar
                .iter()
                .position(|w| w == "aetheris")
            {
                app.state.left_tab = i;
            }
            app.toggle_overlay(platform, OverlayKind::LeftSidebar);
        }
        BarItem::Link => {
            // Classic: the PHONE side panel (added on the right when missing); desktop mode
            // has no side panels, so the full Link app.
            if app.state.look.is_desktop() {
                app.toggle_overlay(platform, OverlayKind::LinkApp);
            } else {
                crate::panels::edit_layout(app, platform, |l| {
                    l.show_panel("link", false).is_some()
                });
                crate::link::opened(app);
            }
        }
        BarItem::Window => app.open_overlay(platform, OverlayKind::Launcher),
        BarItem::Exclusive => app.toggle_exclusive(platform),
    }
}

/// The x range of the right sidebar's volume / brightness slider on an overlay `surface_w`
/// wide (for `sidebar_click`).
pub fn sidebar_slider_track(app: &App, surface_w: f32) -> ui::Rect {
    let screen = ui::Rect::new(0.0, 0.0, surface_w, 1.0);
    let panel = ui::overlays::sidebar::panel_rect(&app.state, screen, false);
    let pad = app.state.look.radius.max(10.0);
    let line = app.state.metrics.line;
    ui::Rect::new(
        panel.x + pad + line * 1.6,
        0.0,
        (panel.w - 2.0 * pad - line * 1.6).max(1.0),
        1.0,
    )
}

/// Clicks inside the sidebars (and on the same widgets in classic panel tabs). `track` is the
/// clicked slider's rect (its x range), when the click hit a slider.
pub fn sidebar_click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    item: SidebarItem,
    x: f64,
    track: Option<ui::Rect>,
) {
    match item {
        SidebarItem::Tab(i) => app.state.left_tab = i,
        SidebarItem::Toggle(i) => toggle(
            app,
            platform,
            QUICK_TOGGLES[i.min(QUICK_TOGGLES.len() - 1)].0,
        ),
        SidebarItem::VolumeSlider | SidebarItem::BrightnessSlider => {
            let Some(track) = track else {
                return;
            };
            let w = track.w.max(1.0);
            let pct = (((x as f32 - track.x) / w).clamp(0.0, 1.0) * 100.0).round() as u32;
            if item == SidebarItem::VolumeSlider {
                crate::status::audio_request(app, SysRequest::AudioSetVolume(pct));
                app.state.status.volume = Some(pct as u8);
            } else {
                app.system.send(SysRequest::BrightnessSet(pct.max(1)));
                app.state.status.brightness = Some(pct.max(1) as u8);
            }
        }
        SidebarItem::MediaPrev => media_cmd_on(app, "previous"),
        SidebarItem::MediaToggle => media_cmd_on(app, "play-pause"),
        SidebarItem::MediaNext => media_cmd_on(app, "next"),
        SidebarItem::CalendarPrev => app.state.calendar_offset -= 1,
        SidebarItem::CalendarNext => app.state.calendar_offset += 1,
        SidebarItem::Notification(_)
        | SidebarItem::NotificationAction(..)
        | SidebarItem::ClearNotifications
        | SidebarItem::FsEntry(_)
        | SidebarItem::FsParent
        | SidebarItem::Panel
        | SidebarItem::NotesArea => {}
        SidebarItem::AeThread(_)
        | SidebarItem::AeInput
        | SidebarItem::AeSend
        | SidebarItem::AeStop
        | SidebarItem::AeShare(_)
        | SidebarItem::AeMic
        | SidebarItem::AeItem(_)
        | SidebarItem::AeOption(..)
        | SidebarItem::AeScrollUp
        | SidebarItem::AeScrollDown
        | SidebarItem::Ae(_) => crate::aetheris_ui::sidebar_click(app, platform, item),
    }
    app.mark_overlay_dirty();
}

/// Quick toggle actions.
pub fn toggle(app: &mut App, platform: &mut Platform<AppEvent>, id: &str) {
    match id {
        "wifi" => {
            let on = !app.sys.network.wifi_enabled;
            app.system.send(SysRequest::WifiRadio(on));
            app.sys.network.wifi_enabled = on;
        }
        "bluetooth" => {
            let on = !app.state.status.bluetooth_on;
            app.system.send(SysRequest::BluetoothPower(on));
            app.state.status.bluetooth_on = on;
        }
        "dnd" => crate::overlays::toggle_dnd(app, platform),
        "night" => {
            app.config.display.night_light = !app.config.display.night_light;
            app.system.send(SysRequest::NightLight {
                on: app.config.display.night_light,
                temp: app.config.display.night_temp,
            });
            app.commit_config(platform, false);
        }
        "idle" => {
            if app.desktop.idle_inhibitor.take().is_none() {
                match system::power::inhibit("idle", "Keep awake (quick toggle)") {
                    Ok(fd) => app.desktop.idle_inhibitor = Some(fd),
                    Err(e) => warn!("idle inhibitor: {e:#}"),
                }
            }
        }
        "airplane" => {
            let on = !app.state.status.airplane;
            app.state.status.airplane = on;
            app.system.send(SysRequest::Airplane(on));
        }
        "profile" => {
            let profiles = &app.sys.power.profiles;
            if !profiles.is_empty() {
                let cur = profiles
                    .iter()
                    .position(|p| *p == app.sys.power.profile)
                    .unwrap_or(0);
                let next = profiles[(cur + 1) % profiles.len()].clone();
                app.sys.power.profile = next.clone();
                app.config.power.profile = next.clone();
                app.system.send(SysRequest::SetPowerProfile(next));
            }
        }
        "record" => toggle_recording(app, platform),
        _ => {}
    }
    sync_status(app);
    app.mark_all_dirty();
}

/// Start or stop a screen recording (gpu-screen-recorder, else wf-recorder) into
/// ~/Videos/Recordings.
pub fn toggle_recording(app: &mut App, platform: &mut Platform<AppEvent>) {
    if let Some((mut child, path)) = app.desktop.recorder.take() {
        // Both recorders finish the file on SIGINT.
        let _ = Command::new("kill")
            .args(["-INT", &child.id().to_string()])
            .status();
        std::thread::spawn(move || {
            let _ = child.wait();
        });
        crate::status::push_local_notification(
            app,
            platform,
            "Screen recording",
            &format!("Saved {}", path.display()),
        );
        sync_status(app);
        return;
    }
    let dir = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("Videos/Recordings");
    let _ = std::fs::create_dir_all(&dir);
    let file = dir.join(format!(
        "{}.mp4",
        chrono::Local::now().format("%Y%m%d-%H%M%S")
    ));
    let mut cmd = if launcher::desktop::executable_exists("gpu-screen-recorder") {
        let mut c = Command::new("gpu-screen-recorder");
        c.args(["-w", "screen", "-f", "60", "-a", "default_output", "-o"])
            .arg(&file);
        c
    } else if launcher::desktop::executable_exists("wf-recorder") {
        let mut c = Command::new("wf-recorder");
        c.arg("-f").arg(&file);
        c
    } else {
        crate::status::push_local_notification(
            app,
            platform,
            "Screen recording",
            "Install gpu-screen-recorder or wf-recorder to record the screen.",
        );
        return;
    };
    match cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    {
        Ok(child) => {
            info!(file = %file.display(), "recording started");
            app.desktop.recorder = Some((child, file));
            crate::ipc_handler::show_osd(
                app,
                platform,
                "RECORDING  //  SUPER+SHIFT+R TO STOP",
                -1.0,
                false,
            );
        }
        Err(e) => warn!("cannot start the recorder: {e}"),
    }
    sync_status(app);
}

// ─── Dock ────────────────────────────────────────────────────────────────────

fn find_entry<'a>(apps: &'a [launcher::AppEntry], key: &str) -> Option<&'a launcher::AppEntry> {
    let k = key.to_ascii_lowercase();
    apps.iter().find(|a| {
        let id = a.id.to_ascii_lowercase();
        id == k
            || id.rsplit('.').next() == Some(k.as_str())
            || a.startup_wm_class
                .as_deref()
                .is_some_and(|c| c.eq_ignore_ascii_case(key))
            || a.name.eq_ignore_ascii_case(key)
    })
}

/// Pinned apps plus running windows grouped by app.
pub fn refresh_dock_items(app: &mut App) {
    if !(app.state.look.is_desktop() && app.state.look.dock) {
        app.state.dock_items.clear();
        return;
    }
    if app.apps.is_empty() {
        app.apps = launcher::scan_applications();
    }
    let mut items: Vec<ui::state::DockItemView> = Vec::new();
    let mut icon_requests = Vec::new();
    for pin in &app.state.look.dock_pinned {
        let entry = find_entry(&app.apps, pin);
        if entry.is_none() && !launcher::desktop::executable_exists(pin) {
            continue;
        }
        let icon = entry.and_then(|e| e.icon.clone());
        items.push(ui::state::DockItemView {
            id: entry.map(|e| e.id.clone()).unwrap_or_else(|| pin.clone()),
            name: entry.map(|e| e.name.clone()).unwrap_or_else(|| pin.clone()),
            icon: icon.as_ref().map(|i| format!("icon:{i}")),
            pinned: true,
            windows: Vec::new(),
            focused: false,
        });
        if let Some(i) = icon {
            icon_requests.push(i);
        }
    }
    let active = app.hypr_state.active_address.clone();
    for c in &app.hypr_state.clients {
        if c.class.is_empty() || c.workspace.starts_with("special") && !c.minimized() {
            continue;
        }
        let entry = find_entry(&app.apps, &c.class);
        let id = entry
            .map(|e| e.id.clone())
            .unwrap_or_else(|| c.class.clone());
        let slot = match items.iter().position(|i| i.id == id) {
            Some(p) => p,
            None => {
                let icon = entry
                    .and_then(|e| e.icon.clone())
                    .unwrap_or_else(|| c.class.to_ascii_lowercase());
                icon_requests.push(icon.clone());
                items.push(ui::state::DockItemView {
                    id,
                    name: entry
                        .map(|e| e.name.clone())
                        .unwrap_or_else(|| c.class.clone()),
                    icon: Some(format!("icon:{icon}")),
                    pinned: false,
                    windows: Vec::new(),
                    focused: false,
                });
                items.len() - 1
            }
        };
        items[slot].windows.push(c.address.clone());
        if active.as_deref() == Some(c.address.as_str()) {
            items[slot].focused = true;
        }
    }
    let px = ((app.state.metrics.line * 2.8 * 0.72).round() as u32 * 2).max(32);
    for name in icon_requests {
        app.icons.request(
            &format!("icon:{name}"),
            crate::icons::IconSource::Named {
                name: name.clone(),
                extra_dirs: Vec::new(),
            },
            px,
        );
    }
    app.state.dock_items = items;
}

/// Create, resize or remove the dock surface on the primary output.
pub fn sync_dock(app: &mut App, platform: &mut Platform<AppEvent>) {
    refresh_dock_items(app);
    let want =
        app.state.look.is_desktop() && app.state.look.dock && !app.state.dock_items.is_empty();
    let autohide = app.state.look.dock_autohide;
    let (w, h) = ui::shell::dock_size(&app.state);
    let shown = !autohide || app.state.dock_shown;
    let (sw, sh) = if shown {
        (w as u32, h as u32)
    } else {
        (w as u32, 4)
    };
    let exclusive = if autohide { 0 } else { h as i32 };
    for i in 0..app.outputs.len() {
        let primary = i == 0;
        let shell = &mut app.outputs[i];
        match (shell.dock, want && primary) {
            (Some(id), false) => {
                platform.destroy_surface(id);
                shell.dock = None;
                app.renderers.remove(&id);
                app.dirty.remove(&id);
                app.hits.remove(&id);
            }
            (Some(id), true) => {
                platform.set_layer_size(id, sw, sh);
                platform.set_exclusive_zone(id, exclusive);
                app.dirty.insert(id);
            }
            (None, true) => match platform.create_layer_surface(platform::LayerSpec::dock(
                shell.output,
                sw,
                sh,
                exclusive,
            )) {
                Ok(id) => {
                    shell.dock = Some(id);
                    app.dirty.insert(id);
                }
                Err(e) => warn!("cannot create the dock: {e:#}"),
            },
            (None, false) => {}
        }
    }
}

/// Pointer entered/left the dock: expand or collapse an autohide dock.
pub fn dock_hover(app: &mut App, platform: &mut Platform<AppEvent>, inside: bool) {
    if !app.state.look.dock_autohide || app.state.dock_shown == inside {
        return;
    }
    app.state.dock_shown = inside;
    sync_dock(app, platform);
}

/// Click on a dock item: focus (cycling through its windows) or launch; middle click launches
/// a new instance.
pub fn dock_click(app: &mut App, platform: &mut Platform<AppEvent>, index: usize, btn: u32) {
    let Some(item) = app.state.dock_items.get(index).cloned() else {
        return;
    };
    if btn != button::MIDDLE && !item.windows.is_empty() {
        let active = app.hypr_state.active_address.clone();
        let next = match active.and_then(|a| item.windows.iter().position(|w| *w == a)) {
            Some(i) => item.windows[(i + 1) % item.windows.len()].clone(),
            None => item.windows[0].clone(),
        };
        if let Some(h) = &app.hypr {
            if let Err(e) = h.focus_window(&next) {
                warn!("focus {next}: {e:#}");
            }
        }
        return;
    }
    let entry = app.apps.iter().find(|a| a.id == item.id).cloned();
    let res = match entry {
        Some(e) => {
            let opts = launcher::LaunchOptions {
                terminal_command: app.config.launcher.terminal_command.clone(),
                via_hyprland: app.hypr.is_some(),
                force_terminal: false,
                dgpu: launcher::runner::wants_dgpu(&e, &app.config.display.dgpu_apps),
            };
            app.launch_history.record(&e.id);
            launcher::launch(&e, &opts)
        }
        None => launcher::runner::spawn_detached(&item.id, app.hypr.is_some()),
    };
    if let Err(e) = res {
        warn!("dock launch {}: {e:#}", item.id);
    }
    let _ = platform;
}

// ─── Gallery ─────────────────────────────────────────────────────────────────

/// Fill the gallery: every preset with a thumbnail rendered offscreen (cached per preset).
pub fn prepare_gallery(app: &mut App) {
    let store = app.desktop.store().clone();
    let active = app.config.appearance.preset.clone();
    let mut items = Vec::new();
    for info in store.list() {
        let Ok(preset) = store.resolve(&info.id) else {
            continue;
        };
        let key = format!("{}:{:x}", info.id, hash(format!("{preset:?}").as_bytes()));
        let image = match app.desktop.thumbs.get(&key) {
            Some(img) => Some(img.clone()),
            None => match crate::preview::thumbnail(&mut app.gpu, &preset, &app.themes, 480, 300) {
                Ok(img) => {
                    let img = std::sync::Arc::new(img);
                    app.desktop.thumbs.insert(key, img.clone());
                    Some(img)
                }
                Err(e) => {
                    warn!("thumbnail {}: {e:#}", info.id);
                    None
                }
            },
        };
        items.push(ui::state::GalleryItem {
            active: info.id == active,
            id: info.id,
            name: info.name,
            description: info.description,
            image,
        });
    }
    // Thumbnails reset the shared font family's metrics: restore the shell's own.
    let c = &app.config;
    app.state.metrics = app
        .gpu
        .metrics(c.appearance.font_size, c.terminal.font_size);
    app.state.gallery = items;
}

pub fn gallery_click(app: &mut App, platform: &mut Platform<AppEvent>, i: u32) {
    let Some(id) = app.state.gallery.get(i as usize).map(|g| g.id.clone()) else {
        return;
    };
    app.close_overlay(platform);
    if let Err(e) = set_preset(app, platform, &id) {
        warn!("preset {id}: {e}");
    }
}

// ─── Overview ────────────────────────────────────────────────────────────────

/// Fill the overview from a fresh client list.
pub fn prepare_overview(app: &mut App) {
    if let Some(sock) = &app.hypr {
        app.hypr_state.resync(sock);
    }
    if app.apps.is_empty() {
        app.apps = launcher::scan_applications();
    }
    let hs = &app.hypr_state;
    let mon = hs
        .monitors
        .iter()
        .find(|m| m.focused)
        .or(hs.monitors.first());
    let (_, _, mw, mh) = mon.map(monitor_box).unwrap_or(DEFAULT_BOX);
    let active_ws = mon.map(|m| m.active_workspace).unwrap_or(1);
    let highest = hs
        .clients
        .iter()
        .map(|c| c.workspace_id)
        .filter(|id| *id > 0)
        .max()
        .unwrap_or(1)
        .max(active_ws);
    let count = highest.clamp(5, 10);
    let mut requests = Vec::new();
    let workspaces = (1..=count)
        .map(|id| ui::state::OverviewWorkspace {
            id,
            active: id == active_ws,
            windows: hs
                .clients
                .iter()
                .filter(|c| c.workspace_id == id)
                .map(|c| {
                    let icon = find_entry(&app.apps, &c.class)
                        .and_then(|e| e.icon.clone())
                        .unwrap_or_else(|| c.class.to_ascii_lowercase());
                    requests.push(icon.clone());
                    ui::state::OverviewWindow {
                        address: c.address.clone(),
                        class: c.class.clone(),
                        title: c.title.clone(),
                        rect: overview_rect(c, &hs.monitors, mon),
                        focused: hs.active_address.as_deref() == Some(c.address.as_str()),
                        icon: Some(format!("icon:{icon}")),
                    }
                })
                .collect(),
        })
        .collect();
    let px = 96;
    for name in requests {
        app.icons.request(
            &format!("icon:{name}"),
            crate::icons::IconSource::Named {
                name: name.clone(),
                extra_dirs: Vec::new(),
            },
            px,
        );
    }
    app.state.overview = ui::state::OverviewView {
        workspaces,
        aspect: mw / mh.max(1.0),
    };
}

/// Fallback monitor box (x, y, logical width, logical height).
const DEFAULT_BOX: (f32, f32, f32, f32) = (0.0, 0.0, 1920.0, 1080.0);

/// A monitor's position and logical size (scale and rotation applied).
fn monitor_box(m: &hypr::model::MonitorInfo) -> (f32, f32, f32, f32) {
    let s = if m.scale > 0.0 { m.scale } else { 1.0 };
    let (w, h) = if m.transform % 2 == 1 {
        (m.height, m.width)
    } else {
        (m.width, m.height)
    };
    (
        m.x as f32,
        m.y as f32,
        (w as f32 / s).max(1.0),
        (h as f32 / s).max(1.0),
    )
}

/// A window's place in its workspace tile as fractions of the tile, relative to the monitor
/// the window is on (not the focused one: windows of another monitor's workspaces all landed
/// on the tile's edge), and kept inside the tile so it does not cover the next one.
fn overview_rect(
    c: &hypr::model::ClientInfo,
    monitors: &[hypr::model::MonitorInfo],
    focused: Option<&hypr::model::MonitorInfo>,
) -> [f32; 4] {
    let (mx, my, mw, mh) = monitors
        .iter()
        .find(|m| m.id == c.monitor)
        .or(focused)
        .map(monitor_box)
        .unwrap_or(DEFAULT_BOX);
    let w = (c.size[0] as f32 / mw).clamp(0.02, 1.0);
    let h = (c.size[1] as f32 / mh).clamp(0.02, 1.0);
    [
        ((c.at[0] as f32 - mx) / mw).clamp(0.0, 1.0 - w),
        ((c.at[1] as f32 - my) / mh).clamp(0.0, 1.0 - h),
        w,
        h,
    ]
}

pub fn overview_click(app: &mut App, platform: &mut Platform<AppEvent>, id: u32) {
    use ui::overlays::sidebar::OVERVIEW_WS;
    if id & OVERVIEW_WS != 0 {
        let ws = (id & !OVERVIEW_WS) as i32;
        if let Some(h) = &app.hypr {
            let _ = h.focus_workspace(ws);
        }
    } else {
        let addr = app
            .state
            .overview
            .workspaces
            .iter()
            .flat_map(|w| w.windows.iter())
            .nth(id as usize)
            .map(|w| w.address.clone());
        if let (Some(addr), Some(h)) = (addr, &app.hypr) {
            let _ = h.focus_window(&addr);
        }
    }
    app.close_overlay(platform);
}

/// A look change queued for the next start (`~/.config/edex-de/pending-look`, lines
/// `theme = NAME` and `accent = #RRGGBB`): applied to the active preset once, then the file is
/// removed. Used when a theme ships in an update that the running eDEX can't load yet.
pub fn apply_pending_look(app: &mut App, platform: &mut Platform<AppEvent>) {
    let path = settings::paths::config_dir().join("pending-look");
    let Ok(text) = std::fs::read_to_string(&path) else {
        return;
    };
    let _ = std::fs::remove_file(&path);
    let mut p = app.desktop.preset.clone();
    for line in text.lines() {
        let Some((k, v)) = line.split_once('=') else {
            continue;
        };
        let v = v.trim().trim_matches('"').to_string();
        match k.trim() {
            "theme" if app.themes.contains_key(&v) => p.palette.theme = v,
            "accent" => p.palette.accent = v,
            _ => {}
        }
    }
    p.sanitize();
    if p == app.desktop.preset {
        return;
    }
    let active = app.config.appearance.preset.clone();
    let store = app.desktop.store().clone();
    match store.customise(&active, &p) {
        Ok(id) => {
            tracing::info!(theme = %p.palette.theme, "applied the look queued for this start");
            app.config.appearance.preset = id;
            load_preset(app);
            app.apply_config_to_state();
            app.commit_config(platform, true);
            app.mark_all_dirty();
        }
        Err(e) => tracing::warn!("pending look: {e:#}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn overview_windows_sit_on_their_own_monitor_inside_the_tile() {
        let mon = |id, x, focused| hypr::model::MonitorInfo {
            id,
            x,
            width: 1920,
            height: 1080,
            scale: 1.0,
            focused,
            ..Default::default()
        };
        let monitors = [mon(0, 0, true), mon(1, 1920, false)];
        let client = |at: [i32; 2], size: [i32; 2], monitor| hypr::model::ClientInfo {
            address: "0x1".into(),
            class: "c".into(),
            title: "t".into(),
            workspace_id: 6,
            workspace: "6".into(),
            floating: false,
            fullscreen: 0,
            at,
            size,
            monitor,
        };
        // Left half of the second monitor.
        let r = overview_rect(
            &client([1920, 0], [960, 1080], 1),
            &monitors,
            Some(&monitors[0]),
        );
        assert_eq!(r, [0.0, 0.0, 0.5, 1.0]);
        // A window hanging off the right edge stays inside its tile.
        let r = overview_rect(
            &client([1500, 100], [960, 540], 0),
            &monitors,
            Some(&monitors[0]),
        );
        assert!(r[0] + r[2] <= 1.0 && r[1] + r[3] <= 1.0, "{r:?}");
    }

    #[test]
    fn desktop_overlays() {
        assert!(is_desktop_overlay(OverlayKind::Terminal));
        assert!(!is_desktop_overlay(OverlayKind::Settings));
    }

    #[test]
    fn switching_presets_unplugged_updates_the_battery_saver() {
        let mut d = DesktopState {
            on_battery: true,
            ..Default::default()
        };
        d.preset.power.battery_saver = false;
        assert!(!d.update_saving());
        assert!(!d.saving);
        // A preset with the saver while unplugged: saving must turn on, or committing the
        // config would bake the stripped effects into a "(custom)" preset.
        d.preset.power.battery_saver = true;
        assert!(d.update_saving());
        assert!(d.saving);
        // Back to a preset without the saver: off again (classic edits customise again).
        d.preset.power.battery_saver = false;
        assert!(d.update_saving());
        assert!(!d.saving);
        // Plugged in: never saving.
        d.on_battery = false;
        d.preset.power.battery_saver = true;
        assert!(!d.update_saving());
        assert!(!d.saving);
    }
}
