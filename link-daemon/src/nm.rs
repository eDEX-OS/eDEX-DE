//! The real [`p2p::Backend`](crate::p2p::Backend): NetworkManager over the system D-Bus, plus
//! `wpa_cli` for a Wi-Fi Direct group when the user may talk to wpa_supplicant.
//!
//! What NetworkManager offers (checked against NM 1.58): a `WifiP2P` device (`p2p-dev-<wlan>`)
//! whose `wifi-p2p` connections can only *join a peer* (`wifi-p2p.peer` is "the only way to create
//! or join a group"); there is no autonomous group-owner mode. So:
//! - **Group owner**: through `wpa_cli p2p_group_add` on the P2P device, only if `wpa_cli` reaches
//!   wpa_supplicant's control socket (root-only on a stock Arch install) and the group interface
//!   gets an IPv4 address. Otherwise not offered.
//! - **Joining the phone's hotspot**: a volatile NM Wi-Fi connection on a Wi-Fi device that is
//!   *not* busy (the station link is never touched). Laptops with a single Wi-Fi interface can't do
//!   this, so it is offered only when such a device exists.

use std::collections::HashMap;
use std::net::IpAddr;
use std::sync::Mutex;
use std::time::Duration;

use tokio::process::Command;
use tracing::{info, warn};
use zbus::zvariant::{OwnedObjectPath, OwnedValue, Value};

use crate::p2p::{Backend, BoxFut, Caps, GroupInfo};

const NM: &str = "org.freedesktop.NetworkManager";
const NM_PATH: &str = "/org/freedesktop/NetworkManager";
const DEV: &str = "org.freedesktop.NetworkManager.Device";
const NM_DEVICE_TYPE_WIFI: u32 = 2;
const NM_DEVICE_TYPE_WIFI_P2P: u32 = 30;
/// `NM_DEVICE_STATE_DISCONNECTED`: managed, available, not in use.
const NM_DEVICE_STATE_DISCONNECTED: u32 = 30;

#[derive(Default)]
struct Held {
    /// Active NM connection of a joined hotspot.
    active: Option<OwnedObjectPath>,
    /// `(p2p device, group interface)` of a wpa_cli group.
    group: Option<(String, String)>,
}

#[derive(Default)]
pub struct NmBackend {
    held: Mutex<Held>,
    warned: Mutex<bool>,
}

struct DevInfo {
    path: OwnedObjectPath,
    kind: u32,
    state: u32,
    iface: String,
}

async fn prop(
    conn: &zbus::Connection,
    path: &str,
    iface: &str,
    name: &str,
) -> zbus::Result<OwnedValue> {
    let reply = conn
        .call_method(
            Some(NM),
            path,
            Some("org.freedesktop.DBus.Properties"),
            "Get",
            &(iface, name),
        )
        .await?;
    let v: OwnedValue = reply.body().deserialize()?;
    Ok(v)
}

async fn prop_u32(
    conn: &zbus::Connection,
    path: &str,
    iface: &str,
    name: &str,
) -> zbus::Result<u32> {
    Ok(u32::try_from(prop(conn, path, iface, name).await?)?)
}

async fn prop_str(
    conn: &zbus::Connection,
    path: &str,
    iface: &str,
    name: &str,
) -> zbus::Result<String> {
    Ok(String::try_from(prop(conn, path, iface, name).await?)?)
}

async fn devices(conn: &zbus::Connection) -> zbus::Result<Vec<DevInfo>> {
    let reply = conn
        .call_method(Some(NM), NM_PATH, Some(NM), "GetDevices", &())
        .await?;
    let paths: Vec<OwnedObjectPath> = reply.body().deserialize()?;
    let mut out = Vec::new();
    for path in paths {
        let p = path.as_str();
        let (Ok(kind), Ok(state), Ok(iface)) = (
            prop_u32(conn, p, DEV, "DeviceType").await,
            prop_u32(conn, p, DEV, "State").await,
            prop_str(conn, p, DEV, "Interface").await,
        ) else {
            continue;
        };
        out.push(DevInfo {
            path,
            kind,
            state,
            iface,
        });
    }
    Ok(out)
}

/// A Wi-Fi device NetworkManager manages that carries nothing now.
fn free_wifi(devs: &[DevInfo]) -> Option<&DevInfo> {
    devs.iter()
        .find(|d| d.kind == NM_DEVICE_TYPE_WIFI && d.state == NM_DEVICE_STATE_DISCONNECTED)
}

async fn wpa_cli(args: &[&str]) -> Option<String> {
    let out = tokio::time::timeout(
        Duration::from_secs(5),
        Command::new("wpa_cli").args(args).output(),
    )
    .await
    .ok()?
    .ok()?;
    out.status
        .success()
        .then(|| String::from_utf8_lossy(&out.stdout).trim().to_string())
}

/// Parse `key=value` lines (`wpa_cli status`).
fn kv(text: &str, key: &str) -> Option<String> {
    text.lines()
        .find_map(|l| l.strip_prefix(key)?.strip_prefix('=').map(str::to_string))
}

/// The first global IPv4 address of `iface` (`ip -j addr show dev`).
async fn iface_ipv4(iface: &str) -> Option<IpAddr> {
    let out = Command::new("ip")
        .args(["-j", "addr", "show", "dev", iface])
        .output()
        .await
        .ok()?;
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    v.as_array()?
        .iter()
        .flat_map(|i| i["addr_info"].as_array().cloned().unwrap_or_default())
        .find(|a| a["family"] == "inet")
        .and_then(|a| a["local"].as_str()?.parse().ok())
}

impl NmBackend {
    fn warn_once(&self, msg: &str) {
        let mut w = self.warned.lock().expect("lock");
        if !*w {
            *w = true;
            info!("p2p: {msg}");
        }
    }

    async fn p2p_device(conn: &zbus::Connection) -> Option<String> {
        devices(conn)
            .await
            .ok()?
            .into_iter()
            .find(|d| d.kind == NM_DEVICE_TYPE_WIFI_P2P)
            .map(|d| d.iface)
    }

    async fn caps_inner(&self) -> Caps {
        let conn = match zbus::Connection::system().await {
            Ok(c) => c,
            Err(e) => {
                self.warn_once(&format!("no system bus ({e}); Wi-Fi Direct not offered"));
                return Caps::default();
            }
        };
        let devs = match devices(&conn).await {
            Ok(d) => d,
            Err(e) => {
                self.warn_once(&format!(
                    "NetworkManager unavailable ({e}); Wi-Fi Direct not offered"
                ));
                return Caps::default();
            }
        };
        let join = free_wifi(&devs).is_some();
        let go = match devs.iter().find(|d| d.kind == NM_DEVICE_TYPE_WIFI_P2P) {
            Some(d) => wpa_cli(&["-i", &d.iface, "ping"])
                .await
                .is_some_and(|o| o.contains("PONG")),
            None => false,
        };
        if !go && !join {
            self.warn_once(
                "no group-owner access (NetworkManager has no GO mode; wpa_supplicant is root-only) \
                 and no free Wi-Fi interface for the phone's hotspot; big files use the relay or Bluetooth",
            );
        }
        Caps { go, join }
    }

    async fn start_group_inner(&self) -> anyhow::Result<GroupInfo> {
        let conn = zbus::Connection::system().await?;
        let dev = Self::p2p_device(&conn)
            .await
            .ok_or_else(|| anyhow::anyhow!("no Wi-Fi P2P device"))?;
        let before = group_ifaces(&dev).await;
        let r = wpa_cli(&["-i", &dev, "p2p_group_add", "freq=5"]).await;
        anyhow::ensure!(r.as_deref() == Some("OK"), "p2p_group_add: {r:?}");
        let base = dev.trim_start_matches("p2p-dev-").to_string();
        let mut group = None;
        for _ in 0..50 {
            tokio::time::sleep(Duration::from_millis(200)).await;
            group = group_ifaces(&dev)
                .await
                .into_iter()
                .find(|g| !before.contains(g) && g.starts_with(&format!("p2p-{base}")));
            if group.is_some() {
                break;
            }
        }
        let group = group.ok_or_else(|| anyhow::anyhow!("the group interface didn't appear"))?;
        self.held.lock().expect("lock").group = Some((dev.clone(), group.clone()));
        let status = wpa_cli(&["-i", &group, "status"]).await.unwrap_or_default();
        let ssid = kv(&status, "ssid").unwrap_or_default();
        let freq = kv(&status, "freq").and_then(|f| f.parse().ok());
        let passphrase = wpa_cli(&["-i", &group, "p2p_get_passphrase"])
            .await
            .unwrap_or_default();
        let mut host = None;
        for _ in 0..25 {
            host = iface_ipv4(&group).await;
            if host.is_some() {
                break;
            }
            tokio::time::sleep(Duration::from_millis(200)).await;
        }
        let host = host.ok_or_else(|| anyhow::anyhow!("no IPv4 address on {group}"))?;
        anyhow::ensure!(
            !ssid.is_empty() && passphrase.len() >= 8,
            "group credentials unreadable"
        );
        info!(%ssid, %host, "p2p: group up");
        Ok(GroupInfo {
            ssid,
            passphrase,
            freq,
            host,
        })
    }

    async fn join_inner(&self, ssid: String, passphrase: String) -> anyhow::Result<IpAddr> {
        let conn = zbus::Connection::system().await?;
        let devs = devices(&conn).await?;
        let dev = free_wifi(&devs)
            .ok_or_else(|| anyhow::anyhow!("no free Wi-Fi interface (the station link is kept)"))?;
        info!(iface = %dev.iface, %ssid, "p2p: joining the phone's hotspot");
        let mut settings: HashMap<&str, HashMap<&str, Value>> = HashMap::new();
        settings.insert(
            "connection",
            HashMap::from([
                ("id", Value::from("eDEX Link hotspot")),
                ("type", Value::from("802-11-wireless")),
                ("autoconnect", Value::from(false)),
            ]),
        );
        settings.insert(
            "802-11-wireless",
            HashMap::from([
                ("ssid", Value::from(ssid.as_bytes().to_vec())),
                ("mode", Value::from("infrastructure")),
            ]),
        );
        settings.insert(
            "802-11-wireless-security",
            HashMap::from([
                ("key-mgmt", Value::from("wpa-psk")),
                ("psk", Value::from(passphrase.as_str())),
            ]),
        );
        settings.insert(
            "ipv4",
            HashMap::from([
                ("method", Value::from("auto")),
                ("never-default", Value::from(true)),
            ]),
        );
        settings.insert("ipv6", HashMap::from([("method", Value::from("ignore"))]));
        let root = OwnedObjectPath::try_from("/")?;
        let opts: HashMap<&str, Value> = HashMap::from([("persist", Value::from("volatile"))]);
        let reply = conn
            .call_method(
                Some(NM),
                NM_PATH,
                Some(NM),
                "AddAndActivateConnection2",
                &(settings, &dev.path, &root, opts),
            )
            .await?;
        let (_conn_path, active, _): (
            OwnedObjectPath,
            OwnedObjectPath,
            HashMap<String, OwnedValue>,
        ) = reply.body().deserialize()?;
        self.held.lock().expect("lock").active = Some(active.clone());
        const ACTIVE: &str = "org.freedesktop.NetworkManager.Connection.Active";
        for _ in 0..60 {
            tokio::time::sleep(Duration::from_millis(500)).await;
            let state = prop_u32(&conn, active.as_str(), ACTIVE, "State").await?;
            match state {
                2 => {
                    // activated: the address from its IPv4 config
                    let ip4 = OwnedObjectPath::try_from(
                        prop(&conn, active.as_str(), ACTIVE, "Ip4Config").await?,
                    )?;
                    let data = prop(
                        &conn,
                        ip4.as_str(),
                        "org.freedesktop.NetworkManager.IP4Config",
                        "AddressData",
                    )
                    .await?;
                    let list: Vec<HashMap<String, OwnedValue>> = Vec::try_from(data)?;
                    let addr = list
                        .iter()
                        .find_map(|m| String::try_from(m.get("address")?.try_clone().ok()?).ok())
                        .and_then(|s| s.parse().ok())
                        .ok_or_else(|| anyhow::anyhow!("no address on the hotspot"))?;
                    return Ok(addr);
                }
                3 | 4 => anyhow::bail!("NetworkManager couldn't connect"),
                _ => {}
            }
        }
        anyhow::bail!("joining timed out")
    }

    async fn teardown_inner(&self) {
        let (active, group) = {
            let mut h = self.held.lock().expect("lock");
            (h.active.take(), h.group.take())
        };
        if let Some(active) = active {
            if let Ok(conn) = zbus::Connection::system().await {
                if let Err(e) = conn
                    .call_method(
                        Some(NM),
                        NM_PATH,
                        Some(NM),
                        "DeactivateConnection",
                        &(&active,),
                    )
                    .await
                {
                    warn!("p2p: leaving the hotspot: {e}");
                }
            }
        }
        if let Some((dev, group)) = group {
            let _ = wpa_cli(&["-i", &dev, "p2p_group_remove", &group]).await;
        }
    }
}

async fn group_ifaces(dev: &str) -> Vec<String> {
    let base = dev.trim_start_matches("p2p-dev-");
    let Ok(out) = Command::new("ip").args(["-j", "link"]).output().await else {
        return vec![];
    };
    serde_json::from_slice::<serde_json::Value>(&out.stdout)
        .ok()
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter_map(|i| i["ifname"].as_str().map(str::to_string))
        .filter(|n| n.starts_with(&format!("p2p-{base}")))
        .collect()
}

impl Backend for NmBackend {
    fn caps(&self) -> BoxFut<'_, Caps> {
        Box::pin(self.caps_inner())
    }
    fn start_group(&self) -> BoxFut<'_, anyhow::Result<GroupInfo>> {
        Box::pin(self.start_group_inner())
    }
    fn join(&self, ssid: String, passphrase: String) -> BoxFut<'_, anyhow::Result<IpAddr>> {
        Box::pin(self.join_inner(ssid, passphrase))
    }
    fn teardown(&self) -> BoxFut<'_, ()> {
        Box::pin(self.teardown_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_wpa_status_and_picks_a_free_radio() {
        let s = "bssid=aa\nfreq=5180\nssid=DIRECT-xy-eDEX\nmode=P2P GO\n";
        assert_eq!(kv(s, "ssid").as_deref(), Some("DIRECT-xy-eDEX"));
        assert_eq!(kv(s, "freq").as_deref(), Some("5180"));
        assert_eq!(kv(s, "bss"), None);
        let dev = |kind, state, iface: &str| DevInfo {
            path: OwnedObjectPath::try_from("/x").unwrap(),
            kind,
            state,
            iface: iface.into(),
        };
        // The station link (activated) is never picked; nor the P2P device.
        let devs = vec![dev(2, 100, "wlp195s0"), dev(30, 30, "p2p-dev-wlp195s0")];
        assert!(free_wifi(&devs).is_none());
        let devs = vec![dev(2, 100, "wlp195s0"), dev(2, 30, "wlan1")];
        assert_eq!(free_wifi(&devs).unwrap().iface, "wlan1");
    }

    /// Talks to the real NetworkManager (read-only): `EDEX_LINK_HW_TESTS=1 cargo test`.
    #[tokio::test]
    async fn real_caps_probe() {
        if std::env::var("EDEX_LINK_HW_TESTS").is_err() {
            return;
        }
        let caps = NmBackend::default().caps().await;
        eprintln!("caps: {caps:?}");
    }
}
