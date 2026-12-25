//! The Aetheris app's Settings screen: the website's Settings (the app, devices and pairing,
//! guests and groups, permissions, the audit log, signing in, this instance) plus this desktop's
//! own Aetheris options, as a tabbed form inside the app.

use platform::Platform;

use crate::{app::App, events::AppEvent};

/// Results of owner-settings requests, back on the main thread.
#[derive(Debug)]
pub enum AdminResult {
    /// Placeholder until the settings screen lands.
    None,
}

pub fn on_result(app: &mut App, platform: &mut Platform<AppEvent>, r: AdminResult) {
    let _ = (app, platform, r);
}

/// Fill `app.state.ae.settings` (tabs and the active tab's form).
pub fn rebuild(app: &mut App) {
    let _ = app;
}

/// The settings screen opened: load what it shows.
pub fn open(app: &mut App) {
    rebuild(app);
}

/// The wheel over the settings form (`px` positive: down).
pub fn wheel(app: &mut App, platform: &mut Platform<AppEvent>, px: f32) {
    let _ = (app, platform, px);
}
