//! The owner's Settings, from a desktop holding the `admin` ("Owner settings") scope: the very
//! endpoints the website's Settings pages call (devices and pairing, guests, groups, agent tokens,
//! permissions, the audit log, the app settings and the instance facts).
//!
//! Admin state comes back as JSON (the pages render whatever the server sends); the typed helpers
//! below read the parts eDEX shows. A server without the scope answers 403 `{scope: "admin"}`
//! ([`crate::Error::Forbidden`]) or, older ones, 401 for these routes ([`needs_grant`]).

use serde_json::{json, Value};

use crate::{client::read_json, Client, Error, Result};

/// The scope a desktop needs for these calls.
pub const ADMIN_SCOPE: &str = "admin";

/// Whether `e` means "grant Owner settings to this desktop on the website first".
pub fn needs_grant(e: &Error) -> bool {
    matches!(e, Error::Forbidden { scope: Some(s) } if s == ADMIN_SCOPE)
        || matches!(e, Error::Forbidden { scope: None })
        // Servers before the scope: owner routes take a browser session only.
        || matches!(e, Error::Unauthorized)
}

impl Client {
    /// `GET /api/devices` → `{devices: [...]}`.
    pub fn devices(&self) -> Result<Value> {
        self.get_json("/api/devices")
    }

    /// `POST /api/devices` with any of the page's actions (`pair`, `revoke`, `expiry`, `scopes`).
    pub fn devices_action(&self, body: &Value) -> Result<Value> {
        read_json(self.post_json("/api/devices", body)?)
    }

    /// A pairing code for a phone (`android`) or a desktop: `{code, expiresAt, link, svg}`.
    pub fn pair_code(&self, kind: &str, ttl_days: Option<u32>) -> Result<Value> {
        let name = if kind == "desktop" {
            "Desktop"
        } else {
            "Phone"
        };
        self.devices_action(
            &json!({"action": "pair", "name": name, "kind": kind, "ttlDays": ttl_days}),
        )
    }

    /// `GET /api/groups` / `GET /api/guests`: the Guests & groups page's whole state.
    pub fn admin_state(&self) -> Result<Value> {
        self.get_json("/api/guests")
    }

    /// `POST /api/groups` (create, rename, delete, agents, default, rules, parent, permission, sync).
    pub fn groups_action(&self, body: &Value) -> Result<Value> {
        read_json(self.post_json("/api/groups", body)?)
    }

    /// `POST /api/guests` (create, rename, groups, invite, revoke-invite, suspend, reactivate, revoke,
    /// token-create, token-groups, token-revoke). Invite links and tokens come back once.
    pub fn guests_action(&self, body: &Value) -> Result<Value> {
        read_json(self.post_json("/api/guests", body)?)
    }

    /// `GET /api/audit` (newest first): `{rows: [...]}`.
    pub fn audit(&self, guest: Option<u64>, group: Option<&str>, limit: u32) -> Result<Value> {
        self.audit_page(guest, group, None, limit)
    }

    /// `GET /api/audit` rows older than `before` (the last row's `ts`; the page's "Older").
    pub fn audit_page(
        &self,
        guest: Option<u64>,
        group: Option<&str>,
        before: Option<f64>,
        limit: u32,
    ) -> Result<Value> {
        let mut q = format!("/api/audit?limit={}", limit.clamp(1, 500));
        if let Some(b) = before {
            q.push_str(&format!("&before={b}"));
        }
        if let Some(g) = guest {
            q.push_str(&format!("&guest={g}"));
        }
        if let Some(g) = group {
            q.push_str(&format!("&group={}", crate::client::percent_encode(g)));
        }
        self.get_json(&q)
    }

    /// `PUT /api/settings` with the changed keys → the settings.
    pub fn put_settings(&self, patch: &Value) -> Result<Value> {
        read_json(self.put_json("/api/settings", patch)?)
    }

    /// `GET /api/owner/instance`: address, owner, versions, backend voice/discord, passkeys, 2FA.
    pub fn owner_instance(&self) -> Result<Value> {
        self.get_json("/api/owner/instance")
    }

    /// `POST /api/a/usage` (the usage panel's priorities and pacing actions).
    pub fn usage_action(&self, body: &Value) -> Result<Value> {
        read_json(self.post_json("/api/a/usage", body)?)
    }
}

/// A paired device as Settings → Devices lists it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DeviceRow {
    pub id: u64,
    pub name: String,
    /// `android`, `wear` or `desktop`.
    pub kind: String,
    pub scopes: Vec<String>,
    pub caps: Vec<String>,
    pub created_at: Option<f64>,
    pub last_seen: Option<f64>,
    pub expires_at: Option<f64>,
    pub online: bool,
}

fn strs(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|x| x.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// The rows of a `GET /api/devices` answer.
pub fn device_rows(v: &Value) -> Vec<DeviceRow> {
    v.get("devices")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|d| DeviceRow {
                    id: d.get("id").and_then(Value::as_u64).unwrap_or(0),
                    name: d
                        .get("name")
                        .and_then(Value::as_str)
                        .unwrap_or("device")
                        .to_string(),
                    kind: d
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("android")
                        .to_string(),
                    scopes: strs(d.get("scopes")),
                    caps: strs(d.get("caps")),
                    created_at: d.get("created_at").and_then(Value::as_f64),
                    last_seen: d.get("last_seen").and_then(Value::as_f64),
                    expires_at: d.get("expires_at").and_then(Value::as_f64),
                    online: d.get("online").and_then(Value::as_bool).unwrap_or(false),
                })
                .collect()
        })
        .unwrap_or_default()
}

/// "Phone", "Watch", "Desktop".
pub fn kind_label(kind: &str) -> &str {
    match kind {
        "android" => "Phone",
        "wear" => "Watch",
        "desktop" => "Desktop",
        k => k,
    }
}

/// The grants a device kind can get (scope, label, hint), as the website lists them.
pub fn grants_for(kind: &str) -> &'static [(&'static str, &'static str, &'static str)] {
    match kind {
        "desktop" => &[
            ("exec", "Run commands and open apps", "Aetheris may ask to run a command or open an app or link; each request is approved on the desktop."),
            ("context", "Screenshot and clipboard", "Aetheris may ask for a screenshot or the clipboard; each request is approved on the desktop."),
            ("ui", "Drive the interface", "Aetheris may operate eDEX-DE itself (open panels and settings, switch presets, read its state). Programs, power and quit are refused by the desktop."),
            ("admin", "Owner settings", "eDEX-DE's Aetheris app may manage devices and pairing, guests, groups, agent tokens and read the audit log, like the website's Settings. Signing-in changes stay on the website."),
        ],
        "android" => &[
            ("phone", "Phone actions for the voice assistant", "Aetheris may set timers and alarms, open apps, control media and navigation on this phone; calls and texts are read back and need your spoken yes and an unlocked phone."),
        ],
        _ => &[],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn device_rows_parse_and_grants_follow_the_kind() {
        let v = json!({"devices": [
            {"id": 3, "name": "nullsector", "kind": "desktop", "scopes": ["chat","exec"], "caps": ["notify"], "created_at": 1.0, "last_seen": null, "expires_at": null, "online": true},
            {"id": 4, "name": "Pixel", "kind": "android", "scopes": [], "caps": []}
        ]});
        let rows = device_rows(&v);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].scopes, vec!["chat", "exec"]);
        assert!(rows[0].online && !rows[1].online);
        assert_eq!(kind_label(&rows[1].kind), "Phone");
        assert_eq!(grants_for("desktop").len(), 4);
        assert_eq!(grants_for("wear").len(), 0);
    }

    #[test]
    fn needs_grant_reads_forbidden_and_old_servers() {
        assert!(needs_grant(&Error::Forbidden {
            scope: Some("admin".into())
        }));
        assert!(needs_grant(&Error::Unauthorized));
        assert!(!needs_grant(&Error::Forbidden {
            scope: Some("exec".into())
        }));
        assert!(!needs_grant(&Error::Network("x".into())));
    }
}
