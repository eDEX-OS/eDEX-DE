//! Settings → Aetheris: pairing, what this desktop shares, and dictation.

use platform::Platform;
use ui::form::Form;

use super::{build::*, Change};
use crate::{app::App, events::AppEvent};

pub const FIRST_ID: u32 = 3000;

mod id {
    pub const URL: u32 = 3000;
    pub const CODE: u32 = 3001;
    pub const PAIR: u32 = 3002;
    pub const UNPAIR: u32 = 3003;
    pub const THINKING: u32 = 3010;
    pub const ACTIONS: u32 = 3011;
    pub const CONTEXT: u32 = 3012;
    pub const DICTATION: u32 = 3013;
    pub const ALLOWED: u32 = 3014;
    pub const CLEAR_ALLOWED: u32 = 3015;
    pub const UI: u32 = 3016;
    pub const SYSTEM: u32 = 3017;
}

pub fn form(app: &App) -> Form {
    let c = &app.config.aetheris;
    let ae = &app.state.ae;
    let mut pairing = Vec::new();
    if ae.paired {
        pairing.push(info(
            0,
            "Instance",
            format!(
                "{}  ({})",
                c.url,
                if ae.connected { "connected" } else { "offline" }
            ),
        ));
        pairing.push(button(
            id::UNPAIR,
            "Forget the token here (then remove the device in the web app to revoke it)",
            "UNPAIR",
        ));
    } else {
        let url = if app.scratch.ae_url.is_empty() {
            c.url.clone()
        } else {
            app.scratch.ae_url.clone()
        };
        pairing.push(text(id::URL, "Instance URL", &url, "aetheris.example.com"));
        pairing.push(text(
            id::CODE,
            "Pairing code (web app → Settings → Devices → Desktop)",
            &app.scratch.ae_code,
            "8 characters",
        ));
        pairing.push(button(
            id::PAIR,
            "The token is kept in the Secret Service (KWallet / GNOME Keyring)",
            "PAIR",
        ));
    }
    let allowed = std::fs::read_to_string(settings::paths::config_dir().join("aetheris-allow.txt"))
        .map(|s| s.lines().filter(|l| !l.trim().is_empty()).count())
        .unwrap_or(0);
    Form::default()
        .section("Pairing", pairing)
        .section(
            "Chat",
            vec![
                toggle(id::THINKING, "Show thinking while a turn runs", c.show_thinking),
                toggle(id::SYSTEM, "Show background system messages (worker events, audits) and their turns", c.show_system),
                toggle(id::DICTATION, "Push-to-talk dictation (MIC button; audio goes to your instance)", c.dictation),
            ],
        )
        .section(
            "This desktop",
            vec![
                toggle(
                    id::ACTIONS,
                    "Aetheris may ask to run commands and open links or apps (each request shows an approval card)",
                    c.desktop_actions,
                ),
                toggle(
                    id::CONTEXT,
                    "Aetheris may ask for a screenshot or the clipboard (each request shows an approval card)",
                    c.context_requests,
                ),
                toggle(
                    id::UI,
                    "Aetheris may drive the eDEX interface (open panels and settings, switch tabs and looks, read what is on screen). Also needs \"Drive the interface\" granted to this desktop in the web app's Settings → Devices",
                    c.ui_control,
                ),
                info(id::ALLOWED, "\"Always allow\" rules", format!("{allowed}")),
                button(id::CLEAR_ALLOWED, "Forget every always-allow rule", "CLEAR"),
                note(
                    0,
                    "Nothing leaves this desktop without a click: the share buttons under the chat attach a screenshot, region, window or clipboard to your next message only when you press them. Each switch here also needs its grant in the web app (Settings → Devices): commands and links need \"exec\", screenshots and the clipboard need \"context\", interface control needs \"Drive the interface\". Every request and result is logged to ~/.local/state/edex-de/aetheris-actions.log.",
                ),
            ],
        )
}

pub fn on_change(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, ch: Change) {
    let _ = &platform;
    match (id, ch) {
        (id::URL, Change::Text(t)) => app.scratch.ae_url = t,
        (id::CODE, Change::Text(t)) => app.scratch.ae_code = t.trim().to_ascii_uppercase(),
        (id::PAIR, _) => {
            let url = if app.scratch.ae_url.is_empty() {
                app.config.aetheris.url.clone()
            } else {
                app.scratch.ae_url.clone()
            };
            let code = app.scratch.ae_code.clone();
            crate::aetheris::pair(app, &url, &code);
            app.commit_config(platform, false);
        }
        (id::UNPAIR, _) => {
            crate::aetheris::unpair(app);
            app.commit_config(platform, false);
        }
        (id::THINKING, Change::Toggle(v)) => {
            app.config.aetheris.show_thinking = v;
            app.state.ae.show_thinking = v;
            app.commit_config(platform, false);
        }
        (id::SYSTEM, Change::Toggle(v)) => {
            app.config.aetheris.show_system = v;
            app.state.ae.show_system = v;
            app.commit_config(platform, false);
        }
        (id::DICTATION, Change::Toggle(v)) => {
            app.config.aetheris.dictation = v;
            app.commit_config(platform, false);
        }
        (id::ACTIONS, Change::Toggle(v)) => {
            app.config.aetheris.desktop_actions = v;
            app.commit_config(platform, false);
            crate::aetheris::reconnect(app);
        }
        (id::CONTEXT, Change::Toggle(v)) => {
            app.config.aetheris.context_requests = v;
            app.commit_config(platform, false);
            crate::aetheris::reconnect(app);
        }
        (id::UI, Change::Toggle(v)) => {
            app.config.aetheris.ui_control = v;
            app.commit_config(platform, false);
            crate::aetheris::reconnect(app);
        }
        (id::CLEAR_ALLOWED, _) => {
            let _ = std::fs::remove_file(settings::paths::config_dir().join("aetheris-allow.txt"));
            crate::aetheris::reload_allow(app);
        }
        _ => {}
    }
}
