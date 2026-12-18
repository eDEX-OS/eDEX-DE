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
}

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
    };
    // The page fade belongs to the full window, not the drop-down.
    app.state.motion.page = None;
    app.state.popover = Some(PopoverView {
        source,
        title: title(pop).to_string(),
        anchor_x,
        top,
        more,
    });
    app.open_overlay(platform, OverlayKind::Popover);
}

/// The forms a popover shows, if any.
pub fn which(app: &App) -> Option<Which> {
    match app.state.popover.as_ref()?.source {
        PopoverSource::Settings => Some(Which::Settings),
        PopoverSource::Privacy => Some(Which::Privacy),
        PopoverSource::Calendar => None,
    }
}

pub fn click(app: &mut App, platform: &mut Platform<AppEvent>, target: HitTarget, x: f64, y: f64) {
    if target == HitTarget::OverlayItem(ui::overlays::popover::HIT_MORE) {
        let pop = app.popover;
        app.close_overlay_now(platform);
        match pop {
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
