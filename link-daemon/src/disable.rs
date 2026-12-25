//! Advanced switches that turn a link type off (PLAN §1.6: there are no transport toggles, only
//! "disable" for experts). Read from the eDEX config file's `[link]` section
//! (`disable_bt = true`, …) and from `EDEX_LINK_DISABLE=bt,p2p,…`; the older `EDEX_LINK_BT=0` and
//! `EDEX_LINK_MDNS=0` still work. Anything set anywhere disables.

use std::path::PathBuf;

/// Which link types are switched off.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Disable {
    /// Bluetooth (RFCOMM, L2CAP and the BLE presence advert).
    pub bt: bool,
    /// Only the BLE presence advert and GATT service.
    pub ble: bool,
    /// Wi-Fi Direct / hotspot.
    pub p2p: bool,
    /// mDNS advertising.
    pub mdns: bool,
    pub relay: bool,
    pub tailnet: bool,
    pub lan: bool,
}

impl Disable {
    /// Set the flag called `name` (`bt`, `ble`, `p2p`, `mdns`, `relay`, `tailnet`, `lan`).
    pub fn set(&mut self, name: &str) {
        match name.trim().to_ascii_lowercase().as_str() {
            "bt" | "bluetooth" => self.bt = true,
            "ble" => self.ble = true,
            "p2p" | "wifi-direct" | "hotspot" => self.p2p = true,
            "mdns" => self.mdns = true,
            "relay" => self.relay = true,
            "tailnet" | "tailscale" => self.tailnet = true,
            "lan" => self.lan = true,
            "" => {}
            other => tracing::warn!("EDEX_LINK_DISABLE: unknown link type {other:?}"),
        }
    }

    /// From a comma-separated list (`EDEX_LINK_DISABLE`).
    pub fn parse_list(&mut self, list: &str) {
        for name in list.split([',', ' ']) {
            self.set(name);
        }
    }

    /// From the `[link]` table of the eDEX config file (`disable_<name> = true`).
    pub fn apply_toml(&mut self, text: &str) {
        let Ok(v) = text.parse::<toml::Table>() else {
            return;
        };
        let Some(link) = v.get("link").and_then(|l| l.as_table()) else {
            return;
        };
        for (k, val) in link {
            if let (Some(name), Some(true)) = (k.strip_prefix("disable_"), val.as_bool()) {
                self.set(name);
            }
        }
    }

    /// Whether links of `kind` are switched off.
    pub fn is_off(&self, kind: crate::LinkKind) -> bool {
        use crate::LinkKind::*;
        match kind {
            Lan => self.lan,
            Bt => self.bt,
            P2p => self.p2p,
            Tailnet => self.tailnet,
            Relay => self.relay,
        }
    }

    /// The bluetooth advert runs only with Bluetooth itself.
    pub fn ble_off(&self) -> bool {
        self.bt || self.ble
    }

    /// Everything the environment and the config file say.
    pub fn load() -> Disable {
        let mut d = Disable::default();
        if let Some(path) = config_path() {
            if let Ok(text) = std::fs::read_to_string(path) {
                d.apply_toml(&text);
            }
        }
        if let Ok(list) = std::env::var("EDEX_LINK_DISABLE") {
            d.parse_list(&list);
        }
        if std::env::var("EDEX_LINK_BT").is_ok_and(|v| v == "0") {
            d.bt = true;
        }
        if std::env::var("EDEX_LINK_MDNS").is_ok_and(|v| v == "0") {
            d.mdns = true;
        }
        d
    }
}

/// `~/.config/edex-de/config.toml` (the `settings` crate's file).
fn config_path() -> Option<PathBuf> {
    let base = std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))?;
    Some(base.join("edex-de").join("config.toml"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn list_and_toml() {
        let mut d = Disable::default();
        d.parse_list("bt, p2p,relay");
        assert!(d.bt && d.p2p && d.relay && !d.lan && d.ble_off());
        let mut d = Disable::default();
        d.apply_toml(
            "[bar]\nx=1\n[link]\ndisable_tailnet = true\ndisable_lan = false\ndisable_p2p = true\n",
        );
        assert_eq!(
            d,
            Disable {
                tailnet: true,
                p2p: true,
                ..Default::default()
            }
        );
        let mut d = Disable::default();
        d.apply_toml("not toml [");
        assert_eq!(d, Disable::default());
    }
}
