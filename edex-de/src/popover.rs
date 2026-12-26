//! Bar popovers: the quick controls of one Settings/Privacy page (or the calendar) dropped
//! down under the clicked bar item, with a link to the full page.

use platform::{KeyInput, Platform};
use ui::{
    hit::HitTarget,
    state::{OverlayKind, PopoverSource, PopoverView},
};

use crate::{app::App, events::AppEvent, forms::Which};

/// What a bar item drops down.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pop {
    Settings(usize),
    Privacy(usize),
    Calendar,
    Notifications,
    System,
    Media,
    Capture,
    Clipboard,
}

/// Screenshot / recording actions of the capture popover: (label, shell command or "").
const CAPTURE: [(&str, &str); 6] = [
    ("Region → clipboard", "grim -g \"$(slurp)\" - | wl-copy && edex-de ipc notify 'Screenshot copied to clipboard'"),
    ("Region → file", "d=\"${XDG_PICTURES_DIR:-$HOME/Pictures}/Screenshots\"; mkdir -p \"$d\" && f=\"$d/$(date +%Y%m%d-%H%M%S).png\" && grim -g \"$(slurp)\" \"$f\" && wl-copy < \"$f\" && edex-de ipc notify \"Screenshot saved: $f\""),
    ("Window → file", "d=\"${XDG_PICTURES_DIR:-$HOME/Pictures}/Screenshots\"; mkdir -p \"$d\" && f=\"$d/$(date +%Y%m%d-%H%M%S).png\" && grim -g \"$(hyprctl activewindow -j | jq -r '\"\\(.at[0]),\\(.at[1]) \\(.size[0])x\\(.size[1])\"')\" \"$f\" && wl-copy < \"$f\" && edex-de ipc notify \"Screenshot saved: $f\""),
    ("Whole screen → file", "sleep 0.3; d=\"${XDG_PICTURES_DIR:-$HOME/Pictures}/Screenshots\"; mkdir -p \"$d\" && f=\"$d/$(date +%Y%m%d-%H%M%S).png\" && grim \"$f\" && wl-copy < \"$f\" && edex-de ipc notify \"Screenshot saved: $f\""),
    ("Start / stop screen recording", ""),
    ("Open the screenshots folder", "d=\"${XDG_PICTURES_DIR:-$HOME/Pictures}/Screenshots\"; mkdir -p \"$d\" && xdg-open \"$d\""),
];

fn title(pop: Pop) -> &'static str {
    use crate::forms::{privacy as p, settings as s};
    match pop {
        Pop::Settings(s::TAB_AUDIO) => "SOUND",
        Pop::Settings(s::TAB_NETWORK) => "NETWORK",
        Pop::Settings(s::TAB_BLUETOOTH) => "BLUETOOTH",
        Pop::Settings(s::TAB_POWER) => "POWER & BATTERY",
        Pop::Settings(s::TAB_DISPLAY) => "DISPLAY",
        Pop::Settings(s::TAB_NOTIFICATIONS) => "NOTIFICATIONS",
        Pop::Settings(_) => "SETTINGS",
        Pop::Privacy(p::TAB_TOR) => "TOR",
        Pop::Privacy(p::TAB_TAILSCALE) => "TAILSCALE",
        Pop::Privacy(p::TAB_VPN) => "VPN",
        Pop::Privacy(p::TAB_DNS) => "DNS & FIREWALL",
        Pop::Privacy(_) => "PRIVACY",
        Pop::Calendar => "CALENDAR",
        Pop::Notifications => "NOTIFICATIONS",
        Pop::System => "SYSTEM",
        Pop::Media => "NOW PLAYING",
        Pop::Capture => "CAPTURE",
        Pop::Clipboard => "CLIPBOARD",
    }
}

/// Open `pop` under the bar item centred at `anchor_x`, its top at `top` (logical px).
pub fn open(app: &mut App, platform: &mut Platform<AppEvent>, pop: Pop, anchor_x: f32, top: f32) {
    // Clicking the same item again closes it.
    if app.state.overlay == Some(OverlayKind::Popover) && app.popover == Some(pop) {
        app.close_overlay(platform);
        return;
    }
    if app
        .popover_just_closed
        .take()
        .is_some_and(|(p, at)| p == pop && at.elapsed().as_millis() < 500)
    {
        return;
    }
    if app.state.overlay.is_some() {
        app.close_overlay_now(platform);
    }
    // Set first: the forms build their compact popover variant.
    app.popover = Some(pop);
    let (source, more) = match pop {
        Pop::Settings(tab) => {
            crate::forms::settings::open(app);
            crate::forms::settings::select_tab(app, tab);
            (PopoverSource::Settings, Some("All settings".to_string()))
        }
        Pop::Privacy(tab) => {
            crate::forms::privacy::open(app);
            crate::forms::privacy::select_tab(app, tab);
            (
                PopoverSource::Privacy,
                Some("All privacy settings".to_string()),
            )
        }
        Pop::Calendar => {
            app.state.calendar_offset = 0;
            (PopoverSource::Calendar, None)
        }
        Pop::Notifications => {
            app.store.mark_read();
            crate::overlays::refresh_notifications(app);
            app.state.status.unread_notifications = 0;
            (PopoverSource::Notifications, None)
        }
        Pop::System => (PopoverSource::System, None),
        Pop::Media => (PopoverSource::Media, None),
        Pop::Capture => (PopoverSource::Capture, None),
        Pop::Clipboard => {
            app.providers.refresh_clipboard();
            (
                PopoverSource::Clipboard,
                Some("Search all (launcher ;)".to_string()),
            )
        }
    };
    // The page fade belongs to the full window, not the drop-down.
    app.state.motion.page = None;
    app.state.popover = Some(PopoverView {
        source,
        title: title(pop).to_string(),
        anchor_x,
        top,
        more,
        rows: Vec::new(),
    });
    sync_rows(app);
    app.open_overlay(platform, OverlayKind::Popover);
}

/// The forms a popover shows, if any.
pub fn which(app: &App) -> Option<Which> {
    match app.state.popover.as_ref()?.source {
        PopoverSource::Settings => Some(Which::Settings),
        PopoverSource::Privacy => Some(Which::Privacy),
        _ => None,
    }
}

/// Refresh the rows of a list popover (capture actions, clipboard entries).
pub fn sync_rows(app: &mut App) {
    let rows = match app.popover {
        Some(Pop::Capture) => CAPTURE
            .iter()
            .map(|(label, _)| {
                if label.starts_with("Start") && app.desktop.recorder.is_some() {
                    "■ Stop screen recording".to_string()
                } else {
                    label.to_string()
                }
            })
            .collect(),
        Some(Pop::Clipboard) => {
            let clip = app.providers.clipboard();
            match clip.status {
                launcher::clipboard::ClipStatus::Unavailable => {
                    vec!["Clipboard history needs cliphist (pacman -S cliphist)".to_string()]
                }
                _ => clip
                    .entries
                    .iter()
                    .take(12)
                    .map(|e| e.preview.clone())
                    .collect(),
            }
        }
        _ => return,
    };
    if let Some(p) = &mut app.state.popover {
        p.rows = rows;
    }
    app.mark_overlay_dirty();
}

pub fn click(app: &mut App, platform: &mut Platform<AppEvent>, target: HitTarget, x: f64, y: f64) {
    if let HitTarget::OverlayItem(raw) = target {
        if (ui::overlays::popover::HIT_ROW..ui::overlays::popover::HIT_ROW + 0x1000).contains(&raw)
        {
            row_click(
                app,
                platform,
                (raw - ui::overlays::popover::HIT_ROW) as usize,
            );
            return;
        }
    }
    if target == HitTarget::OverlayItem(ui::overlays::popover::HIT_MORE) {
        let pop = app.popover;
        app.close_overlay_now(platform);
        match pop {
            Some(Pop::Clipboard) => {
                app.open_overlay(platform, OverlayKind::Launcher);
                app.state.launcher.query = ";".into();
                app.state.launcher.caret = 1;
                crate::overlays::refresh_launcher(app);
            }
            Some(Pop::Settings(tab)) => {
                app.open_overlay(platform, OverlayKind::Settings);
                crate::forms::settings::select_tab(app, tab);
            }
            Some(Pop::Privacy(tab)) => {
                app.open_overlay(platform, OverlayKind::Privacy);
                crate::forms::privacy::select_tab(app, tab);
            }
            _ => {}
        }
        return;
    }
    if app.popover == Some(Pop::Notifications) {
        use ui::overlays::notifications::{
            HIT_CLEAR_ALL, HIT_DND_HOUR, HIT_DND_MORNING, HIT_TOGGLE_DND,
        };
        match target {
            HitTarget::OverlayItem(HIT_CLEAR_ALL) => {
                crate::overlays::clear_notifications(app, platform)
            }
            HitTarget::OverlayItem(HIT_TOGGLE_DND) => crate::overlays::toggle_dnd(app, platform),
            HitTarget::OverlayItem(HIT_DND_HOUR) => {
                crate::overlays::dnd_timed(app, platform, false)
            }
            HitTarget::OverlayItem(HIT_DND_MORNING) => {
                crate::overlays::dnd_timed(app, platform, true)
            }
            HitTarget::OverlayItem(id) => {
                if let Some(i) =
                    ui::overlays::notifications::row_of_hit(id, app.state.notifications.rows.len())
                {
                    app.state.notifications.selected = i;
                }
            }
            _ => {}
        }
        return;
    }
    if let HitTarget::Sidebar(item) = target {
        crate::desktop::sidebar_click(app, platform, item, x, None);
        return;
    }
    if let Some(w) = which(app) {
        crate::forms::click(app, platform, w, target, x, y);
    }
}

pub fn key(app: &mut App, platform: &mut Platform<AppEvent>, key: &KeyInput) {
    if let Some(w) = which(app) {
        crate::forms::key(app, platform, w, key);
    }
}

fn row_click(app: &mut App, platform: &mut Platform<AppEvent>, i: usize) {
    match app.popover {
        Some(Pop::Capture) => {
            let Some((label, cmd)) = CAPTURE.get(i) else {
                return;
            };
            // Close first so the popover is not in the picture or under the region picker.
            app.close_overlay_now(platform);
            if label.starts_with("Start") {
                crate::desktop::toggle_recording(app, platform);
            } else if let Err(e) = launcher::runner::spawn_detached(cmd, app.hypr.is_some()) {
                tracing::warn!("capture: {e:#}");
            }
        }
        Some(Pop::Clipboard) => {
            let id = app
                .providers
                .clipboard()
                .entries
                .get(i)
                .map(|e| e.id.clone());
            if let Some(cmd) = id.as_deref().and_then(launcher::clipboard::restore_command) {
                let _ = launcher::runner::spawn_detached(&cmd, false);
                app.close_overlay(platform);
                crate::status::push_local_notification(
                    app,
                    platform,
                    "Clipboard",
                    "Restored to the clipboard: paste it anywhere.",
                );
            }
        }
        _ => {}
    }
}
