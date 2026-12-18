//! Input glue for the Aetheris chat and approval card (forwards to `aetheris` once the client
//! is linked in).

use platform::Platform;
use ui::hit::SidebarItem;

use crate::{app::App, events::AppEvent};

pub fn sidebar_click(app: &mut App, platform: &mut Platform<AppEvent>, item: SidebarItem) {
    let _ = (app, platform, item);
}

pub fn decide(app: &mut App, platform: &mut Platform<AppEvent>, choice: u8) {
    let _ = choice;
    app.close_overlay(platform);
}
