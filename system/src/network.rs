//! NetworkManager via `nmcli` (terse, machine-readable output).

use anyhow::{anyhow, Result};

use crate::runner::CommandRunner;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct WifiNetwork {
    pub ssid: String,
    pub signal: u8,
    pub security: String,
    pub in_use: bool,
    pub bssid: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Connection {
    pub name: String,
    /// NetworkManager's id for the profile (names can repeat; the UUID can't).
    pub uuid: String,
    pub kind: String,
    pub device: String,
    pub active: bool,
    /// NetworkManager brings it up by itself (at boot, when the network appears).
    pub autoconnect: bool,
    /// WireGuard only: this tunnel's public key, to give to the server/peer.
    pub wg_public_key: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct NetworkState {
    pub available: bool,
    pub connectivity: String,
    pub wifi_enabled: bool,
    pub wifi_hardware: bool,
    pub networks: Vec<WifiNetwork>,
    pub connections: Vec<Connection>,
    pub vpn_connections: Vec<Connection>,
    pub active_ssid: Option<String>,
    pub ethernet_connected: bool,
}

/// nmcli terse output escapes `:` as `\:`; split on unescaped colons.
pub fn split_terse(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = line.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            ':' => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

pub fn query(r: &dyn CommandRunner, rescan: bool) -> NetworkState {
    let mut st = NetworkState::default();
    let Ok(general) = r.run(
        "nmcli",
        &["-t", "-f", "STATE,CONNECTIVITY,WIFI-HW,WIFI", "general"],
    ) else {
        return st;
    };
    if !general.ok() {
        return st;
    }
    st.available = true;
    let f = split_terse(general.stdout.trim());
    st.connectivity = f.get(1).cloned().unwrap_or_default();
    st.wifi_hardware = f.get(2).map(|s| s == "enabled").unwrap_or(false);
    st.wifi_enabled = f.get(3).map(|s| s == "enabled").unwrap_or(false);

    if let Ok(out) = r.run(
        "nmcli",
        &[
            "-t",
            "-f",
            "NAME,UUID,TYPE,DEVICE,ACTIVE,AUTOCONNECT",
            "connection",
            "show",
        ],
    ) {
        for line in out.stdout.lines() {
            let f = split_terse(line);
            if f.len() < 5 {
                continue;
            }
            let c = Connection {
                name: f[0].clone(),
                uuid: f[1].clone(),
                kind: f[2].clone(),
                device: f[3].clone(),
                active: f[4] == "yes",
                autoconnect: f.get(5).is_some_and(|a| a == "yes"),
                wg_public_key: String::new(),
            };
            if c.kind == "vpn" || c.kind == "wireguard" {
                let mut c = c;
                if c.kind == "wireguard" {
                    c.wg_public_key = wireguard_public_key(r, &c.key()).unwrap_or_default();
                }
                st.vpn_connections.push(c);
            } else {
                if c.active && c.kind.contains("ethernet") {
                    st.ethernet_connected = true;
                }
                st.connections.push(c);
            }
        }
    }
    // nmcli lists active connections first; a stable order keeps the next click on the
    // tunnel the user aimed at when one connects.
    st.vpn_connections
        .sort_by_key(|c| (c.name.to_lowercase(), c.name.clone()));
    if st.wifi_enabled {
        let mut args = vec![
            "-t",
            "-f",
            "IN-USE,SSID,SIGNAL,SECURITY,BSSID",
            "device",
            "wifi",
            "list",
        ];
        if rescan {
            args.extend(["--rescan", "yes"]);
        }
        if let Ok(out) = r.run("nmcli", &args) {
            for line in out.stdout.lines() {
                let f = split_terse(line);
                if f.len() < 5 || f[1].is_empty() {
                    continue;
                }
                let net = WifiNetwork {
                    in_use: f[0] == "*",
                    ssid: f[1].clone(),
                    signal: f[2].parse().unwrap_or(0),
                    security: f[3].clone(),
                    bssid: f[4].clone(),
                };
                if net.in_use {
                    st.active_ssid = Some(net.ssid.clone());
                }
                // One row per SSID. nmcli sorts by signal, so the access point actually in use
                // (roaming, mesh, a weaker band) can come after a stronger one of the same
                // network; keep the row marked in use so it offers DISCONNECT, not CONNECT.
                match st.networks.iter_mut().find(|n| n.ssid == net.ssid) {
                    Some(n) if net.in_use && !n.in_use => *n = net,
                    Some(_) => {}
                    None => st.networks.push(net),
                }
            }
            st.networks
                .sort_by(|a, b| b.in_use.cmp(&a.in_use).then(b.signal.cmp(&a.signal)));
        }
    }
    st
}

pub fn wifi_connect(r: &dyn CommandRunner, ssid: &str, password: Option<&str>) -> Result<()> {
    connect(r, ssid, password, false)
}

/// Join a network that does not broadcast its name; nmcli works out the security itself.
pub fn wifi_connect_hidden(
    r: &dyn CommandRunner,
    ssid: &str,
    password: Option<&str>,
) -> Result<()> {
    connect(r, ssid, password, true)
}

fn connect(r: &dyn CommandRunner, ssid: &str, password: Option<&str>, hidden: bool) -> Result<()> {
    let mut args = vec!["device", "wifi", "connect", ssid];
    if hidden {
        args.extend(["hidden", "yes"]);
    }
    let Some(p) = password.filter(|p| !p.is_empty()) else {
        return r.run_ok("nmcli", &args).map(|_| ());
    };
    // The password never goes on the command line, where any local user can read it in the
    // process list: `--ask` makes nmcli prompt for it, and the prompt reads our stdin.
    args.insert(0, "--ask");
    let out = r.run_with_stdin("nmcli", &args, &format!("{p}\n"))?;
    if out.ok() {
        return Ok(());
    }
    let msg = if out.stderr.trim().is_empty() {
        out.stdout.trim()
    } else {
        out.stderr.trim()
    };
    // The error is shown on screen, and nmcli may echo what it read at its prompt.
    Err(anyhow!(
        "nmcli {}: {}",
        args.join(" "),
        msg.replace(p, "********")
    ))
}

impl Connection {
    /// What to hand nmcli for this profile: the UUID (two profiles may share a name, and
    /// `nmcli connection down id NAME` then picked the inactive one), else the name.
    pub fn key(&self) -> String {
        if self.uuid.is_empty() {
            self.name.clone()
        } else {
            self.uuid.clone()
        }
    }
}

/// `uuid X` for a UUID, `id X` for a name.
fn selector(key: &str) -> &'static str {
    let is_uuid = key.len() == 36
        && key.chars().enumerate().all(|(i, c)| {
            matches!(i, 8 | 13 | 18 | 23) == (c == '-') && (c == '-' || c.is_ascii_hexdigit())
        });
    if is_uuid {
        "uuid"
    } else {
        "id"
    }
}

pub fn connection_up(r: &dyn CommandRunner, key: &str) -> Result<()> {
    r.run_ok("nmcli", &["connection", "up", selector(key), key])
        .map(|_| ())
}

pub fn connection_down(r: &dyn CommandRunner, key: &str) -> Result<()> {
    r.run_ok("nmcli", &["connection", "down", selector(key), key])
        .map(|_| ())
}

pub fn connection_delete(r: &dyn CommandRunner, key: &str) -> Result<()> {
    r.run_ok("nmcli", &["connection", "delete", selector(key), key])
        .map(|_| ())
}

pub fn wifi_radio(r: &dyn CommandRunner, on: bool) -> Result<()> {
    r.run_ok("nmcli", &["radio", "wifi", if on { "on" } else { "off" }])
        .map(|_| ())
}

pub fn airplane(r: &dyn CommandRunner, on: bool) -> Result<()> {
    r.run_ok("rfkill", &[if on { "block" } else { "unblock" }, "all"])
        .map(|_| ())
}

/// Public key of a WireGuard connection (derived from its private key, which stays in NM).
/// `key` is the profile's UUID or name: by name, two tunnels with one name printed both private
/// keys and the public key came out empty.
pub fn wireguard_public_key(r: &dyn CommandRunner, key: &str) -> Option<String> {
    let private = r
        .run_ok(
            "nmcli",
            &[
                "-s",
                "-g",
                "wireguard.private-key",
                "connection",
                "show",
                selector(key),
                key,
            ],
        )
        .ok()?;
    let private = private.trim();
    if private.is_empty() {
        return None;
    }
    let out = r
        .run_with_stdin("wg", &["pubkey"], &format!("{private}\n"))
        .ok()?;
    out.ok().then(|| out.stdout.trim().to_string())
}

/// What the user fills in to create a WireGuard tunnel; the key pair is generated here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct WireguardSpec {
    pub name: String,
    pub address: String,
    pub dns: String,
    pub peer_public_key: String,
    pub endpoint: String,
    pub allowed_ips: String,
    pub keepalive: u16,
}

impl WireguardSpec {
    /// The wg-quick style config NetworkManager imports.
    pub fn validate(&self) -> Result<()> {
        let name_ok = !self.name.is_empty()
            && self.name.len() <= 15
            && self
                .name
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || "_=+.-".contains(c));
        if !name_ok {
            return Err(anyhow!(
                "name: 1-15 letters, digits or _=+.- (it becomes the interface name)"
            ));
        }
        if self.address.trim().is_empty() || !self.address.contains('/') {
            return Err(anyhow!("address: e.g. 10.0.0.2/32"));
        }
        let key = self.peer_public_key.trim();
        if key.len() != 44 || !key.ends_with('=') {
            return Err(anyhow!(
                "peer public key: the 44-character base64 key from the server"
            ));
        }
        if !self.endpoint.contains(':') {
            return Err(anyhow!("endpoint: host:port, e.g. vpn.example.com:51820"));
        }
        Ok(())
    }

    pub fn to_conf(&self, private_key: &str) -> String {
        let mut c = format!(
            "[Interface]\nPrivateKey = {private_key}\nAddress = {}\n",
            self.address.trim()
        );
        if !self.dns.trim().is_empty() {
            c.push_str(&format!("DNS = {}\n", self.dns.trim()));
        }
        let allowed = if self.allowed_ips.trim().is_empty() {
            "0.0.0.0/0, ::/0"
        } else {
            self.allowed_ips.trim()
        };
        c.push_str(&format!(
            "\n[Peer]\nPublicKey = {}\nEndpoint = {}\nAllowedIPs = {allowed}\n",
            self.peer_public_key.trim(),
            self.endpoint.trim()
        ));
        if self.keepalive > 0 {
            c.push_str(&format!("PersistentKeepalive = {}\n", self.keepalive));
        }
        c
    }
}

/// Create a WireGuard tunnel in NetworkManager with a freshly generated key pair. Returns the
/// tunnel's public key for the server side.
pub fn wireguard_create(r: &dyn CommandRunner, spec: &WireguardSpec) -> Result<String> {
    spec.validate()?;
    let private = r.run_ok("wg", &["genkey"])?.trim().to_string();
    let dir = std::env::var_os("XDG_RUNTIME_DIR")
        .map(std::path::PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join(format!("edex-wg-{}", std::process::id()));
    std::fs::create_dir_all(&dir)?;
    // NetworkManager names the connection (and interface) after the file.
    let path = dir.join(format!("{}.conf", spec.name));
    {
        use std::{io::Write, os::unix::fs::OpenOptionsExt};
        let mut f = std::fs::OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(true)
            .mode(0o600)
            .open(&path)?;
        f.write_all(spec.to_conf(&private).as_bytes())?;
    }
    let path_str = path.to_string_lossy().to_string();
    let imported = r.run_ok(
        "nmcli",
        &[
            "connection",
            "import",
            "type",
            "wireguard",
            "file",
            &path_str,
        ],
    );
    let _ = std::fs::remove_dir_all(&dir);
    imported?;
    // Connect on request only: importing activates the connection right away, which with
    // AllowedIPs 0.0.0.0/0 would send all traffic to a server that may not know this key yet.
    let _ = r.run(
        "nmcli",
        &[
            "connection",
            "modify",
            &spec.name,
            "connection.autoconnect",
            "no",
        ],
    );
    let _ = r.run("nmcli", &["connection", "down", &spec.name]);
    let out = r.run_with_stdin("wg", &["pubkey"], &format!("{private}\n"))?;
    Ok(out.stdout.trim().to_string())
}

/// Turn NetworkManager's automatic activation of a connection on or off. `key` is a UUID
/// (preferred: names can repeat) or a name.
pub fn connection_autoconnect(r: &dyn CommandRunner, key: &str, on: bool) -> Result<()> {
    r.run_ok(
        "nmcli",
        &[
            "connection",
            "modify",
            selector(key),
            key,
            "connection.autoconnect",
            if on { "yes" } else { "no" },
        ],
    )
    .map(|_| ())
}

/// A valid Linux interface name (at most 15 bytes, no spaces or slashes) derived from a
/// tunnel's display name, avoiding the names in `taken`.
pub fn interface_name(display: &str, taken: &[String]) -> String {
    let clean: String = display
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || "_-.=+".contains(c) {
                c
            } else {
                '-'
            }
        })
        .collect();
    let clean = clean.trim_matches(|c| c == '-' || c == '.').to_string();
    let base: String = if clean.is_empty() {
        "wg0".into()
    } else {
        clean.chars().take(15).collect()
    };
    if !taken.iter().any(|t| t == &base) {
        return base;
    }
    for n in 2..100 {
        let suffix = n.to_string();
        let head: String = base.chars().take(15 - suffix.len()).collect();
        let cand = format!("{head}{suffix}");
        if !taken.iter().any(|t| t == &cand) {
            return cand;
        }
    }
    base
}

/// The name nmcli reports in "Connection 'NAME' (uuid) successfully added."
fn added_name(out: &str) -> Option<String> {
    let start = out.find("Connection '")? + "Connection '".len();
    let rest = &out[start..];
    let end = rest.rfind("' (")?;
    Some(rest[..end].to_string())
}

/// Import a WireGuard (`.conf`) or OpenVPN (`.ovpn`) profile. The tunnel is left disconnected
/// with autoconnect off: a full-tunnel profile would otherwise take over all traffic right away
/// and on every boot. WireGuard interface names are limited to 15 characters, so a longer file
/// name becomes the display name and the interface gets a shortened one. Returns the name.
pub fn vpn_import(r: &dyn CommandRunner, path: &str) -> Result<String> {
    let src = std::path::Path::new(path);
    let display = src
        .file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default();
    let name = if path.ends_with(".ovpn") {
        let out = r.run_ok(
            "nmcli",
            &["connection", "import", "type", "openvpn", "file", path],
        )?;
        added_name(&out).unwrap_or(display)
    } else {
        let taken: Vec<String> = r
            .run("nmcli", &["-t", "-f", "NAME", "connection", "show"])
            .map(|o| o.stdout.lines().map(|l| split_terse(l).join(":")).collect())
            .unwrap_or_default();
        let iface = interface_name(&display, &taken);
        let conf = std::fs::read_to_string(src)?;
        let dir = std::env::var_os("XDG_RUNTIME_DIR")
            .map(std::path::PathBuf::from)
            .unwrap_or_else(std::env::temp_dir)
            .join(format!("edex-wg-import-{}", std::process::id()));
        std::fs::create_dir_all(&dir)?;
        // NetworkManager names the connection and the interface after the file.
        let copy = dir.join(format!("{iface}.conf"));
        let written = {
            use std::{io::Write, os::unix::fs::OpenOptionsExt};
            std::fs::OpenOptions::new()
                .write(true)
                .create(true)
                .truncate(true)
                .mode(0o600)
                .open(&copy)
                .and_then(|mut f| f.write_all(conf.as_bytes()))
        };
        let copy_str = copy.to_string_lossy().to_string();
        let imported = written.map_err(anyhow::Error::from).and_then(|_| {
            r.run_ok(
                "nmcli",
                &[
                    "connection",
                    "import",
                    "type",
                    "wireguard",
                    "file",
                    &copy_str,
                ],
            )
        });
        let _ = std::fs::remove_dir_all(&dir);
        let out = imported?;
        let added = added_name(&out).unwrap_or_else(|| iface.clone());
        if !display.is_empty() && display != added && !taken.iter().any(|t| t == &display) {
            if r.run_ok(
                "nmcli",
                &[
                    "connection",
                    "modify",
                    "id",
                    &added,
                    "connection.id",
                    &display,
                ],
            )
            .is_ok()
            {
                display
            } else {
                added
            }
        } else {
            added
        }
    };
    connection_autoconnect(r, &name, false)?;
    let _ = r.run("nmcli", &["connection", "down", "id", &name]);
    Ok(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    fn spec() -> WireguardSpec {
        WireguardSpec {
            name: "wg-home".into(),
            address: "10.8.0.2/32".into(),
            dns: "10.8.0.1".into(),
            peer_public_key: "xTIBA5rboUvnH4htodjb6e697QjLERt1NAB4mZqp8Dg=".into(),
            endpoint: "vpn.example.com:51820".into(),
            allowed_ips: String::new(),
            keepalive: 25,
        }
    }

    #[test]
    fn wireguard_spec_validation_and_conf() {
        assert!(spec().validate().is_ok());
        let bad = |f: fn(&mut WireguardSpec)| {
            let mut s = spec();
            f(&mut s);
            s.validate().is_err()
        };
        assert!(bad(|s| s.name = "this-name-is-too-long".into()));
        assert!(bad(|s| s.name = "has space".into()));
        assert!(bad(|s| s.address = "10.8.0.2".into()));
        assert!(bad(|s| s.peer_public_key = "short".into()));
        assert!(bad(|s| s.endpoint = "vpn.example.com".into()));
        let conf = spec().to_conf("PRIVATEKEY=");
        assert!(conf.contains("PrivateKey = PRIVATEKEY=\nAddress = 10.8.0.2/32\nDNS = 10.8.0.1\n"));
        assert!(conf.contains("AllowedIPs = 0.0.0.0/0, ::/0\n"));
        assert!(conf.contains("PersistentKeepalive = 25\n"));
    }

    #[test]
    fn wireguard_create_imports_and_returns_public_key() {
        let r = FakeRunner::default()
            .with("wg genkey", "PRIVATEKEY=\n")
            .with("wg pubkey", "PUBLICKEY=\n")
            .with("nmcli", "Connection 'wg-home' successfully added.\n");
        let public = wireguard_create(&r, &spec()).unwrap();
        assert_eq!(public, "PUBLICKEY=");
        let calls = r.calls();
        assert!(
            calls.iter().any(
                |c| c.starts_with("nmcli connection import type wireguard file ")
                    && c.ends_with("/wg-home.conf")
            ),
            "{calls:?}"
        );
        assert!(calls
            .contains(&"nmcli connection modify wg-home connection.autoconnect no".to_string()));
        assert!(calls.contains(&"nmcli connection down wg-home".to_string()));
    }

    #[test]
    fn parses_nmcli() {
        let r = FakeRunner::default()
            .with("nmcli -t -f STATE,CONNECTIVITY,WIFI-HW,WIFI general", "connected:full:enabled:enabled\n")
            .with("nmcli -t -f NAME,UUID,TYPE,DEVICE,ACTIVE,AUTOCONNECT connection show", "Home\\:5G:11111111-2222-3333-4444-555555555555:802-11-wireless:wlan0:yes:yes\nwg0:u2:wireguard:wg0:yes:no\nWork VPN:u3:vpn::no:no\nWired:u4:802-3-ethernet:eth0:yes:yes\n")
            .with("nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY,BSSID device wifi list", "*:Home\\:5G:88:WPA2:AA\\:BB\n :Cafe:40:--:CC\\:DD\n :Home\\:5G:70:WPA2:EE\\:FF\n");
        let s = query(&r, false);
        assert!(s.available && s.wifi_enabled && s.ethernet_connected);
        assert_eq!(s.active_ssid.as_deref(), Some("Home:5G"));
        assert_eq!(s.networks.len(), 2);
        assert_eq!(s.networks[0].bssid, "AA:BB");
        assert_eq!(s.vpn_connections.len(), 2);
        // Sorted by name, not by state.
        assert_eq!(s.vpn_connections[0].name, "wg0");
        assert_eq!(s.vpn_connections[1].name, "Work VPN");
        assert!(!s.vpn_connections[0].autoconnect);
        assert_eq!(s.connections.len(), 2);
    }

    #[test]
    fn in_use_access_point_listed_after_a_stronger_one_stays_in_use() {
        // Real nmcli order: sorted by signal, the connected BSSID is not first.
        let r = FakeRunner::default()
            .with(
                "nmcli -t -f STATE,CONNECTIVITY,WIFI-HW,WIFI general",
                "connected:full:enabled:enabled\n",
            )
            .with(
                "nmcli -t -f IN-USE,SSID,SIGNAL,SECURITY,BSSID device wifi list",
                " :Home:84:WPA2:AA\\:01\n*:Home:51:WPA2:AA\\:02\n :Cafe:40:--:CC\\:DD\n",
            );
        let s = query(&r, false);
        assert_eq!(s.networks.len(), 2);
        assert_eq!(s.networks[0].ssid, "Home");
        assert!(s.networks[0].in_use);
        assert_eq!(s.networks[0].bssid, "AA:02");
        assert_eq!(s.active_ssid.as_deref(), Some("Home"));
    }

    #[test]
    fn wrong_wifi_password_is_not_shown_in_the_error() {
        let r = FakeRunner::default().with_status("nmcli", 4, "Password: s3cr:t\\pw\nError: bad");
        let e = wifi_connect(&r, "Home", Some("s3cr:t\\pw")).unwrap_err();
        let text = format!("{e:#}");
        assert!(!text.contains("s3cr"), "{text}");
        assert!(text.contains("connect Home: Password: ********"), "{text}");
    }

    #[test]
    fn wifi_password_goes_to_stdin_not_argv() {
        let r = FakeRunner::default().with("nmcli", "");
        wifi_connect(&r, "Home", Some("s3cr:t\\pw")).unwrap();
        let calls = r.calls();
        assert_eq!(calls, ["nmcli --ask device wifi connect Home"]);
        assert!(!calls[0].contains("s3cr"));
        assert_eq!(r.stdins(), ["s3cr:t\\pw\n"]);
        // No password: no prompt, so nmcli fails rather than waiting for input.
        let r = FakeRunner::default().with("nmcli", "");
        wifi_connect(&r, "Cafe", None).unwrap();
        assert_eq!(r.calls(), ["nmcli device wifi connect Cafe"]);
        assert!(r.stdins().is_empty());
    }

    #[test]
    fn hidden_wifi_password_goes_to_stdin_and_is_redacted() {
        let r = FakeRunner::default().with("nmcli", "");
        wifi_connect_hidden(&r, "Secret Net", Some("s3cr:t\\pw")).unwrap();
        assert_eq!(
            r.calls(),
            ["nmcli --ask device wifi connect Secret Net hidden yes"]
        );
        assert_eq!(r.stdins(), ["s3cr:t\\pw\n"]);
        let r = FakeRunner::default().with_status(
            "nmcli",
            4,
            "Password: s3cr:t\\pw\nError: no network",
        );
        let e = wifi_connect_hidden(&r, "Secret Net", Some("s3cr:t\\pw")).unwrap_err();
        let text = format!("{e:#}");
        assert!(!text.contains("s3cr"), "{text}");
        assert!(text.contains("hidden yes: Password: ********"), "{text}");
        // Open hidden network: no prompt, nothing on stdin.
        let r = FakeRunner::default().with("nmcli", "");
        wifi_connect_hidden(&r, "Lab", None).unwrap();
        assert_eq!(r.calls(), ["nmcli device wifi connect Lab hidden yes"]);
        assert!(r.stdins().is_empty());
    }

    #[test]
    fn wireguard_public_key_is_read_by_uuid() {
        let uuid = "11111111-2222-3333-4444-555555555555";
        let r = FakeRunner::default()
            .with(
                &format!("nmcli -s -g wireguard.private-key connection show uuid {uuid}"),
                "PRIVATE=\n",
            )
            .with("wg pubkey", "PUBLIC=\n");
        assert_eq!(wireguard_public_key(&r, uuid).as_deref(), Some("PUBLIC="));
        let r = FakeRunner::default()
            .with(
                "nmcli -s -g wireguard.private-key connection show id wg0",
                "PRIVATE=\n",
            )
            .with("wg pubkey", "PUBLIC=\n");
        assert_eq!(wireguard_public_key(&r, "wg0").as_deref(), Some("PUBLIC="));
    }

    #[test]
    fn interface_names_fit_the_kernel_limit() {
        assert_eq!(interface_name("ProtonVPN-NYC", &[]), "ProtonVPN-NYC");
        assert_eq!(interface_name("ProtonVPN-Seattle", &[]), "ProtonVPN-Seatt");
        assert_eq!(interface_name("my home vpn", &[]), "my-home-vpn");
        assert_eq!(interface_name("", &[]), "wg0");
        assert_eq!(
            interface_name("ProtonVPN-Seattle", &["ProtonVPN-Seatt".into()]),
            "ProtonVPN-Seat2"
        );
    }

    #[test]
    fn wireguard_import_shortens_the_interface_and_turns_autoconnect_off() {
        let dir = std::env::temp_dir().join(format!("edex-imp-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let conf = dir.join("ProtonVPN-Seattle.conf");
        std::fs::write(&conf, "[Interface]\nPrivateKey = x\n").unwrap();
        let r = FakeRunner::default().with(
            "nmcli",
            "Connection 'ProtonVPN-Seatt' (0b1c-uuid) successfully added.\n",
        );
        let name = vpn_import(&r, conf.to_str().unwrap()).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
        assert_eq!(name, "ProtonVPN-Seattle");
        let calls = r.calls();
        assert!(
            calls.iter().any(
                |c| c.starts_with("nmcli connection import type wireguard file ")
                    && c.ends_with("/ProtonVPN-Seatt.conf")
            ),
            "{calls:?}"
        );
        assert!(calls.contains(
            &"nmcli connection modify id ProtonVPN-Seatt connection.id ProtonVPN-Seattle"
                .to_string()
        ));
        assert!(calls.contains(
            &"nmcli connection modify id ProtonVPN-Seattle connection.autoconnect no".to_string()
        ));
        assert!(calls.contains(&"nmcli connection down id ProtonVPN-Seattle".to_string()));
    }

    #[test]
    fn autoconnect_targets_the_uuid_when_given_one() {
        let r = FakeRunner::default().with("nmcli", "");
        connection_autoconnect(&r, "11111111-2222-3333-4444-555555555555", true).unwrap();
        connection_autoconnect(&r, "Home VPN", false).unwrap();
        assert_eq!(
            r.calls(),
            vec![
                "nmcli connection modify uuid 11111111-2222-3333-4444-555555555555 connection.autoconnect yes".to_string(),
                "nmcli connection modify id Home VPN connection.autoconnect no".to_string(),
            ]
        );
    }
}
