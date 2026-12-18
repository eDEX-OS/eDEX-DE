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
}

impl DesktopState {
    pub fn store(&mut self) -> &PresetStore {
        self.store.get_or_insert_with(PresetStore::default)
    }
}

/// Resolve the configured preset and mirror it into the config (theme, fonts, WM look).
pub fn load_preset(app: &mut App) {
    let id = app.config.appearance.preset.clone();
    let preset = app.desktop.store().resolve_or_default(&id);
    info!(preset = %id, name = %preset.name, mode = %preset.layout.mode, "look preset");
    app.desktop.preset = preset.clone();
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

/// Fill `state.look` and the layout config from the effective preset.
pub fn apply_look(app: &mut App) {
    let p = effective(app);
    let l = &p.layout;
    let look = Look {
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
        preset_name: if app.desktop.saving {
            format!("{} · battery saver", p.name)
        } else {
            p.name.clone()
        },
    };
    let line = app.state.metrics.line;
    app.state.layout_cfg.desktop_bar = if look.is_desktop() {
        look.bar_h(line)
    } else {
        0.0
    };
    app.state.layout_cfg.bar_bottom = look.bar_bottom;
    app.state.layout_cfg.dock_reserve = 0.0;
    if !look.left_sidebar.is_empty() {
        app.state.left_tab = app.state.left_tab.min(look.left_sidebar.len() - 1);
    }
    app.state.look = look;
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
    crate::ipc_handler::show_osd(app, platform, &label, 1.0, false);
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
    let saving = app.desktop.preset.power.battery_saver && on_battery;
    let changed = saving != app.desktop.saving;
    app.desktop.saving = saving;
    if changed {
        info!(saving, "battery saver");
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
        OverlayKind::LeftSidebar | OverlayKind::RightSidebar | OverlayKind::Terminal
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

fn media_cmd(cmd: &str) {
    let _ = launcher::runner::spawn_detached(&format!("playerctl {cmd}"), false);
}

/// Clicks on desktop bar segments.
pub fn bar_click(app: &mut App, platform: &mut Platform<AppEvent>, item: BarItem, btn: u32) {
    match item {
        BarItem::Media | BarItem::MediaToggle => {
            if btn == button::RIGHT {
                app.toggle_overlay(platform, OverlayKind::RightSidebar);
            } else {
                media_cmd("play-pause");
            }
        }
        BarItem::MediaPrev => media_cmd("previous"),
        BarItem::MediaNext => media_cmd("next"),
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
        BarItem::Window => app.open_overlay(platform, OverlayKind::Launcher),
    }
}

/// Clicks inside the sidebars.
pub fn sidebar_click(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    item: SidebarItem,
    x: f64,
    surface_w: f32,
) {
    match item {
        SidebarItem::Tab(i) => app.state.left_tab = i,
        SidebarItem::Toggle(i) => toggle(
            app,
            platform,
            QUICK_TOGGLES[i.min(QUICK_TOGGLES.len() - 1)].0,
        ),
        SidebarItem::VolumeSlider | SidebarItem::BrightnessSlider => {
            let screen = ui::Rect::new(0.0, 0.0, surface_w, 1.0);
            let panel = ui::overlays::sidebar::panel_rect(&app.state, screen, false);
            let pad = app.state.look.radius.max(10.0);
            let line = app.state.metrics.line;
            let x0 = panel.x + pad + line * 1.6;
            let w = (panel.w - 2.0 * pad - line * 1.6).max(1.0);
            let pct = (((x as f32 - x0) / w).clamp(0.0, 1.0) * 100.0).round() as u32;
            if item == SidebarItem::VolumeSlider {
                crate::status::audio_request(app, SysRequest::AudioSetVolume(pct));
                app.state.status.volume = Some(pct as u8);
            } else {
                app.system.send(SysRequest::BrightnessSet(pct.max(1)));
                app.state.status.brightness = Some(pct.max(1) as u8);
            }
        }
        SidebarItem::MediaPrev => media_cmd("previous"),
        SidebarItem::MediaToggle => media_cmd("play-pause"),
        SidebarItem::MediaNext => media_cmd("next"),
        SidebarItem::CalendarPrev => app.state.calendar_offset -= 1,
        SidebarItem::CalendarNext => app.state.calendar_offset += 1,
        SidebarItem::Notification(_)
        | SidebarItem::NotificationAction(..)
        | SidebarItem::ClearNotifications
        | SidebarItem::FsEntry(_)
        | SidebarItem::FsParent
        | SidebarItem::Panel => {}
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
        "dnd" => {
            app.store.dnd = !app.store.dnd;
            app.config.notifications.dnd = app.store.dnd;
            app.commit_config(platform, false);
            crate::status::sync_toasts(app);
        }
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
                1.0,
                false,
            );
        }
        Err(e) => warn!("cannot start the recorder: {e}"),
    }
    sync_status(app);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn desktop_overlays() {
        assert!(is_desktop_overlay(OverlayKind::Terminal));
        assert!(!is_desktop_overlay(OverlayKind::Settings));
    }
}
