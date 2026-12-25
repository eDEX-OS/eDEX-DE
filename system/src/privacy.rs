//! Tor, Tailscale, VPN and DNS control (eDEX-OS helpers + CLIs).

use std::{
    io::{BufRead, BufReader, Write},
    net::TcpStream,
    time::Duration,
};

use anyhow::{anyhow, Context, Result};
use serde::Deserialize;

use crate::runner::CommandRunner;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TorState {
    pub installed: bool,
    pub mode: String,
    pub running: bool,
    pub bootstrap_pct: u8,
    pub circuit_established: bool,
    pub bridges: String,
    pub version: String,
    /// Why progress and circuit controls are unavailable while tor runs (plain words).
    pub error: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TailscalePeer {
    pub name: String,
    pub ip: String,
    pub os: String,
    pub online: bool,
    pub exit_node_option: bool,
    pub exit_node_active: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct TailscaleState {
    pub installed: bool,
    pub backend_state: String,
    pub self_name: String,
    pub self_ip: String,
    pub tailnet: String,
    pub peers: Vec<TailscalePeer>,
    pub exit_node: Option<String>,
    pub login_url: Option<String>,
    pub allow_lan: bool,
    pub advertise_exit: bool,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DnsState {
    pub resolver: String,
    pub dnscrypt_active: bool,
    pub test_result: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrivacyState {
    pub tor: TorState,
    pub tailscale: TailscaleState,
    pub dns: DnsState,
    pub firewall_active: bool,
}

// ─── Tor ────────────────────────────────────────────────────────────────────

fn control_port(cmd: &str) -> Result<String> {
    // eDEX's own tor (edex-tor.service) first; its cookie is readable by the desktop user.
    let cookie = std::fs::read("/run/edex-tor/control.authcookie")
        .or_else(|_| std::fs::read("/run/tor/control.authcookie"))
        .or_else(|_| std::fs::read("/var/lib/tor/control_auth_cookie"))
        .context("tor control cookie unreadable")?;
    let hex: String = cookie.iter().map(|b| format!("{b:02x}")).collect();
    let mut stream = TcpStream::connect_timeout(
        &"127.0.0.1:9051".parse().unwrap(),
        Duration::from_millis(500),
    )
    .context("tor control port")?;
    stream.set_read_timeout(Some(Duration::from_secs(2)))?;
    stream.write_all(format!("AUTHENTICATE {hex}\r\n{cmd}\r\nQUIT\r\n").as_bytes())?;
    let mut reader = BufReader::new(stream);
    let mut out = String::new();
    let mut line = String::new();
    while reader.read_line(&mut line)? > 0 {
        out.push_str(&line);
        if line.starts_with("250 closing")
            || line.starts_with("5") && line.contains("Authentication")
        {
            break;
        }
        line.clear();
    }
    if out.contains("515 ") || out.contains("514 ") {
        return Err(anyhow!("tor control authentication failed"));
    }
    Ok(out)
}

impl PrivacyState {
    /// Only the cheap "is it installed" facts, for display before a full query has run.
    pub fn installed_only() -> Self {
        let mut s = Self::default();
        s.tor.installed = std::path::Path::new("/usr/bin/tor").exists();
        s.tor.mode = "off".into();
        s.tailscale.installed = std::path::Path::new("/usr/bin/tailscale").exists();
        s
    }
}

pub fn tor_query(r: &dyn CommandRunner) -> TorState {
    let mut st = TorState {
        installed: std::path::Path::new("/usr/bin/tor").exists(),
        ..Default::default()
    };
    st.mode = std::fs::read_to_string("/run/edex-tor-mode")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "off".into());
    st.running = sysmon::privacy::tcp_listening(9050);
    st.bridges = std::fs::read_to_string("/etc/tor/torrc.d/40-bridges.conf")
        .map(|t| {
            if t.contains("snowflake") {
                "snowflake".into()
            } else if t.contains("obfs4") {
                "obfs4".into()
            } else {
                "none".into()
            }
        })
        .unwrap_or_else(|_| "none".into());
    if st.running {
        let info =
            control_port("GETINFO status/bootstrap-phase status/circuit-established version");
        if let Err(e) = &info {
            st.error = control_error_text(e, &st.mode);
        }
        if let Ok(out) = info {
            for l in out.lines() {
                if let Some(rest) = l.split("PROGRESS=").nth(1) {
                    st.bootstrap_pct = rest
                        .split_whitespace()
                        .next()
                        .and_then(|p| p.parse().ok())
                        .unwrap_or(0);
                }
                if l.contains("status/circuit-established=") {
                    st.circuit_established = l.trim_end().ends_with('1');
                }
                if let Some(v) = l.strip_prefix("250-version=") {
                    st.version = v.trim().to_string();
                }
            }
        }
    }
    if st.version.is_empty() {
        if let Ok(out) = r.run("tor", &["--version"]) {
            st.version = out
                .stdout
                .lines()
                .next()
                .unwrap_or("")
                .replace("Tor version ", "")
                .trim_end_matches('.')
                .to_string();
        }
    }
    st
}

pub fn tor_set_mode(r: &dyn CommandRunner, mode: &str) -> Result<()> {
    if !["off", "socks5", "transparent"].contains(&mode) {
        return Err(anyhow!("invalid tor mode {mode}"));
    }
    r.run_ok("pkexec", &["/usr/bin/edex-tor-mode", mode])
        .map(|_| ())
}

/// Plain words for a failed control-port query.
fn control_error_text(e: &anyhow::Error, mode: &str) -> String {
    let raw = format!("{e:#}");
    let foreign = mode == "off";
    if raw.contains("cookie unreadable") {
        if foreign {
            "the system tor service is running, not eDEX's Tor, and eDEX can't read its control cookie (permission denied). Turn Tor on here to switch to eDEX's own Tor.".into()
        } else {
            "eDEX can't read Tor's control cookie (permission denied); toggle Tor off and on to fix the permissions.".into()
        }
    } else if raw.contains("control port") {
        if foreign {
            "a tor not started by eDEX is running without a control port, so progress and new circuits are unavailable. Turn Tor on here to switch to eDEX's own Tor.".into()
        } else {
            "Tor's control port (127.0.0.1:9051) is not answering yet.".into()
        }
    } else if raw.contains("authentication failed") {
        "Tor rejected eDEX's control cookie (another tor owns port 9051?).".into()
    } else {
        raw
    }
}

/// New session: Tor's NEWNYM, fresh circuits for new connections and a cleared DNS cache.
pub fn tor_newnym() -> Result<()> {
    control_port("SIGNAL NEWNYM").map(|_| ())
}

/// New circuit: close every open circuit, so current connections are rebuilt on new paths.
pub fn tor_new_circuits() -> Result<()> {
    let out = control_port("GETINFO circuit-status")?;
    let ids: Vec<&str> = out
        .lines()
        .filter(|l| l.contains(" BUILT ") || l.contains(" EXTENDED "))
        .filter_map(|l| {
            l.trim_start_matches("250+circuit-status=")
                .trim_start_matches("250-circuit-status=")
                .split_whitespace()
                .next()
        })
        .filter(|id| id.chars().all(|c| c.is_ascii_digit()))
        .collect();
    if ids.is_empty() {
        return Ok(());
    }
    let cmd = ids
        .iter()
        .map(|id| format!("CLOSECIRCUIT {id}"))
        .collect::<Vec<_>>()
        .join("\r\n");
    control_port(&cmd).map(|_| ())
}

/// `kind`: obfs4 (lines via stdin) | snowflake | clear.
pub fn tor_bridges(r: &dyn CommandRunner, kind: &str, lines: &str) -> Result<()> {
    match kind {
        "obfs4" => r
            .run_with_stdin(
                "pkexec",
                &["/usr/bin/edex-tor-bridges", "obfs4", "--stdin"],
                lines,
            )
            .and_then(|o| {
                if o.ok() {
                    Ok(())
                } else {
                    Err(anyhow!("{}", o.stderr.trim()))
                }
            }),
        "snowflake" | "clear" => r
            .run_ok("pkexec", &["/usr/bin/edex-tor-bridges", kind])
            .map(|_| ()),
        other => Err(anyhow!("unknown bridge kind {other}")),
    }
}

// ─── Tailscale ──────────────────────────────────────────────────────────────

/// `tailscale status --json` uses `null` for empty lists and maps (e.g. TailscaleIPs and Peer
/// while logged out); read those as the empty value instead of failing the whole parse.
fn null_default<'de, D, T>(d: D) -> Result<T, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

#[derive(Deserialize)]
struct TsStatus {
    #[serde(rename = "BackendState", default, deserialize_with = "null_default")]
    backend_state: String,
    #[serde(rename = "Self", default)]
    self_node: Option<TsNode>,
    #[serde(rename = "Peer", default, deserialize_with = "null_default")]
    peers: std::collections::HashMap<String, TsNode>,
    #[serde(rename = "ExitNodeStatus", default)]
    exit_node_status: Option<TsExitStatus>,
    #[serde(rename = "MagicDNSSuffix", default, deserialize_with = "null_default")]
    magic_dns: String,
    #[serde(rename = "AuthURL", default, deserialize_with = "null_default")]
    auth_url: String,
}

#[derive(Deserialize, Clone)]
struct TsNode {
    #[serde(rename = "HostName", default, deserialize_with = "null_default")]
    host_name: String,
    #[serde(rename = "DNSName", default, deserialize_with = "null_default")]
    dns_name: String,
    #[serde(rename = "OS", default, deserialize_with = "null_default")]
    os: String,
    #[serde(rename = "TailscaleIPs", default, deserialize_with = "null_default")]
    ips: Vec<String>,
    #[serde(rename = "Online", default, deserialize_with = "null_default")]
    online: bool,
    #[serde(rename = "ExitNodeOption", default, deserialize_with = "null_default")]
    exit_node_option: bool,
    #[serde(rename = "ExitNode", default, deserialize_with = "null_default")]
    exit_node: bool,
}

impl TsNode {
    /// The name the panel shows (and hands back when the user picks an exit node).
    fn display_name(&self) -> String {
        if self.host_name.is_empty() {
            self.dns_name.trim_end_matches('.').to_string()
        } else {
            self.host_name.clone()
        }
    }
}

#[derive(Deserialize)]
struct TsExitStatus {
    #[serde(rename = "ID", default)]
    id: String,
}

pub fn tailscale_query(r: &dyn CommandRunner) -> TailscaleState {
    let mut st = TailscaleState {
        installed: std::path::Path::new("/usr/bin/tailscale").exists(),
        ..Default::default()
    };
    let Ok(out) = r.run("tailscale", &["status", "--json"]) else {
        return st;
    };
    if !out.ok() {
        st.backend_state = "Stopped".into();
        return st;
    }
    let Ok(parsed) = serde_json::from_str::<TsStatus>(&out.stdout) else {
        return st;
    };
    st.backend_state = parsed.backend_state;
    st.tailnet = parsed.magic_dns;
    if let Some(me) = parsed.self_node {
        st.self_name = me.host_name;
        st.self_ip = me.ips.first().cloned().unwrap_or_default();
    }
    if !parsed.auth_url.is_empty() {
        st.login_url = Some(parsed.auth_url);
    }
    let _ = parsed.exit_node_status.map(|e| e.id);
    for (_id, p) in parsed.peers {
        let name = p.display_name();
        if p.exit_node {
            st.exit_node = Some(name.clone());
        }
        st.peers.push(TailscalePeer {
            name,
            ip: p.ips.first().cloned().unwrap_or_default(),
            os: p.os,
            online: p.online,
            exit_node_option: p.exit_node_option,
            exit_node_active: p.exit_node,
        });
    }
    st.peers
        .sort_by(|a, b| b.online.cmp(&a.online).then(a.name.cmp(&b.name)));
    if let Ok(prefs) = r.run("tailscale", &["debug", "prefs"]) {
        if prefs.ok() {
            st.allow_lan = prefs.stdout.contains("\"ExitNodeAllowLANAccess\": true");
            st.advertise_exit = prefs.stdout.contains("0.0.0.0/0");
        }
    }
    st
}

/// Turn Tailscale's usual refusals into instructions.
fn tailscale_hint(e: anyhow::Error) -> anyhow::Error {
    let text = format!("{e:#}");
    let lower = text.to_ascii_lowercase();
    // Only Tailscale's own refusal: the command line and the usage text it prints on a flag
    // error both mention "--operator", which once turned a flag error into this hint.
    if lower.contains("access denied") || lower.contains("must be root") {
        anyhow!("Tailscale refused this user (not its operator). Run once in a terminal: sudo tailscale set --operator=$USER")
    } else if lower.contains("requires mentioning all") {
        anyhow!("Tailscale wants all of its existing flags repeated for `up`; run `sudo tailscale up` in a terminal and follow its message")
    } else if lower.contains("logged out")
        || lower.contains("needslogin")
        || lower.contains("needs login")
    {
        anyhow!("Tailscale is logged out: use LOG IN here or run `sudo tailscale up`")
    } else {
        e
    }
}

/// How long `tailscale up` waits for Running. On a slow link (a phone hotspot) the relay (DERP)
/// connection can take most of a minute; tailscaled keeps connecting after the CLI stops
/// waiting, so a timeout counts as "connecting" (the panel shows the state as it changes) and
/// the system worker is not held up.
const UP_TIMEOUT: &str = "8s";

/// `tailscale up` gave up waiting although the node is still connecting: not an error.
fn still_connecting(e: &anyhow::Error) -> bool {
    format!("{e:#}")
        .to_ascii_lowercase()
        .contains("timeout waiting for tailscale")
}

pub fn tailscale_up(r: &dyn CommandRunner) -> Result<()> {
    let res = tailscale_up_inner(r);
    match res {
        Err(e) if still_connecting(&e) => Ok(()),
        other => other,
    }
}

fn tailscale_up_inner(r: &dyn CommandRunner) -> Result<()> {
    match r.run_ok("tailscale", &["up", "--timeout", UP_TIMEOUT]) {
        Ok(_) => Ok(()),
        Err(e) => {
            // After `tailscale down`, a plain `up` is refused when the node has non-default
            // settings (operator, accept-routes, ssh, …). Tailscale prints the exact command
            // that keeps them: run that instead.
            let text = format!("{e:#}");
            match keep_settings_command(&text) {
                Some(args) => {
                    let mut argv: Vec<&str> = args.iter().map(String::as_str).collect();
                    argv.extend(["--timeout", UP_TIMEOUT]);
                    r.run_ok("tailscale", &argv).map(|_| ()).map_err(|e| {
                        if still_connecting(&e) {
                            e
                        } else {
                            tailscale_hint(e)
                        }
                    })
                }
                None => Err(tailscale_hint(e)),
            }
        }
    }
}

/// From Tailscale's "requires mentioning all non-default flags" error, the arguments of the
/// suggested `tailscale up …` line (without the leading `tailscale`).
pub fn keep_settings_command(text: &str) -> Option<Vec<String>> {
    if !text.contains("requires mentioning all") {
        return None;
    }
    let line = text
        .lines()
        .map(str::trim)
        .rfind(|l| l.starts_with("tailscale up") && l.contains("--") && !l.contains("Error"))?;
    // Tailscale repeats the flags of the failed command, `--timeout` included; the caller adds
    // its own, and a flag given twice is rejected ("flag provided multiple times").
    let mut args: Vec<String> = Vec::new();
    let mut words = line.split_whitespace().skip(1);
    while let Some(w) = words.next() {
        if w == "--timeout" || w == "-timeout" {
            words.next();
            continue;
        }
        if w.starts_with("--timeout=") || w.starts_with("-timeout=") {
            continue;
        }
        args.push(w.to_string());
    }
    (args.first().map(String::as_str) == Some("up")).then_some(args)
}

pub fn tailscale_down(r: &dyn CommandRunner) -> Result<()> {
    r.run_ok("tailscale", &["down"])
        .map(|_| ())
        .map_err(tailscale_hint)
}

/// Start an interactive login; returns the URL to open.
pub fn tailscale_login(r: &dyn CommandRunner) -> Result<String> {
    let out = r.run("tailscale", &["login", "--timeout", "3s"])?;
    let text = format!("{}\n{}", out.stdout, out.stderr);
    text.split_whitespace()
        .find(|w| w.starts_with("https://login.tailscale.com/"))
        .map(|s| s.to_string())
        .ok_or_else(|| anyhow!("no login URL returned: {}", text.trim()))
}

/// The address to give `--exit-node` for a peer the panel lists as `name`. Tailscale matches a
/// name against the MagicDNS name only, and the panel shows the host name ("Ari's MacBook",
/// "localhost" for phones), so a picked node was refused; its Tailscale IP always works.
fn exit_node_arg(r: &dyn CommandRunner, name: &str) -> String {
    r.run("tailscale", &["status", "--json"])
        .ok()
        .filter(|o| o.ok())
        .and_then(|o| serde_json::from_str::<TsStatus>(&o.stdout).ok())
        .and_then(|st| {
            let mut peers: Vec<TsNode> = st.peers.into_values().collect();
            // Prefer a peer that offers to be an exit node when two share a name.
            peers.sort_by_key(|p| !p.exit_node_option);
            peers
                .into_iter()
                .find(|p| p.display_name() == name)
                .and_then(|p| p.ips.into_iter().next())
        })
        .unwrap_or_else(|| name.to_string())
}

pub fn tailscale_exit_node(r: &dyn CommandRunner, node: Option<&str>) -> Result<()> {
    let arg = node.map(|n| exit_node_arg(r, n)).unwrap_or_default();
    r.run_ok("tailscale", &["set", &format!("--exit-node={arg}")])
        .map(|_| ())
        .map_err(tailscale_hint)
}

pub fn tailscale_allow_lan(r: &dyn CommandRunner, allow: bool) -> Result<()> {
    r.run_ok(
        "tailscale",
        &["set", &format!("--exit-node-allow-lan-access={allow}")],
    )
    .map(|_| ())
    .map_err(tailscale_hint)
}

pub fn tailscale_advertise_exit(r: &dyn CommandRunner, on: bool) -> Result<()> {
    r.run_ok(
        "tailscale",
        &["set", &format!("--advertise-exit-node={on}")],
    )
    .map(|_| ())
    .map_err(tailscale_hint)
}

// ─── DNS / firewall ─────────────────────────────────────────────────────────

pub fn dns_query(r: &dyn CommandRunner) -> DnsState {
    let resolv = std::fs::read_to_string("/etc/resolv.conf").unwrap_or_default();
    let resolver = resolv
        .lines()
        .find_map(|l| {
            l.trim()
                .strip_prefix("nameserver")
                .map(|s| s.trim().to_string())
        })
        .unwrap_or_else(|| "none".into());
    let dnscrypt_active = resolver_is_dnscrypt(&resolver, || {
        crate::services::is_active(r, "dnscrypt-proxy.service")
            || crate::services::is_active(r, "dnscrypt-proxy.socket")
    });
    let test_result = match r.run("getent", &["hosts", "check.torproject.org"]) {
        Ok(o) if o.ok() => "resolves".into(),
        Ok(_) => "no resolution".into(),
        Err(_) => "unknown".into(),
    };
    DnsState {
        resolver,
        dnscrypt_active,
        test_result,
    }
}

/// Encrypted DNS is on when the system resolver is a loopback address and dnscrypt-proxy runs.
/// A listener on port 53 alone is not proof: systemd-resolved's stub (127.0.0.53) and dnsmasq
/// also listen there and may forward in plain text.
fn resolver_is_dnscrypt(resolver: &str, dnscrypt_running: impl FnOnce() -> bool) -> bool {
    resolver.starts_with("127.") && dnscrypt_running()
}

pub fn firewall_active(r: &dyn CommandRunner) -> bool {
    crate::services::is_active(r, "nftables")
}

pub fn query(r: &dyn CommandRunner) -> PrivacyState {
    PrivacyState {
        tor: tor_query(r),
        tailscale: tailscale_query(r),
        dns: dns_query(r),
        firewall_active: firewall_active(r),
    }
}

#[cfg(test)]
mod tailscale_tests {
    use super::*;

    #[test]
    fn suggested_up_command_is_extracted() {
        let err = "tailscale up --timeout 10s: Error: changing settings via 'tailscale up' requires mentioning all\nnon-default flags. To proceed, either re-run your command with --reset or\nuse the command below to explicitly mention the current value of\nall non-default settings:\n\n\ttailscale up --accept-routes --operator=aric --ssh\n";
        assert_eq!(
            keep_settings_command(err).unwrap(),
            ["up", "--accept-routes", "--operator=aric", "--ssh"]
        );
        assert!(keep_settings_command("some other error").is_none());
        // Tailscale echoes our --timeout in its suggestion; it must not be passed twice.
        let err = "Error: changing settings via 'tailscale up' requires mentioning all\nnon-default flags.\n\n\ttailscale up --timeout=60s --accept-dns=false\n";
        assert_eq!(
            keep_settings_command(err).unwrap(),
            ["up", "--accept-dns=false"]
        );
    }

    #[test]
    fn flag_errors_are_not_reported_as_operator_problems() {
        let usage = anyhow!("tailscale up --accept-dns=false --timeout 60s: invalid value \"60s\" for flag -timeout: flag provided multiple times\n  --operator string\n    Unix username to allow to operate on tailscaled without sudo");
        assert!(!format!("{}", tailscale_hint(usage)).contains("not its operator"));
        let denied = anyhow!("tailscale down: Access denied: prefs write access denied");
        assert!(format!("{}", tailscale_hint(denied)).contains("not its operator"));
    }

    #[test]
    fn slow_relay_warm_up_is_not_an_error() {
        use crate::runner::FakeRunner;
        let r = FakeRunner::default().with_status("tailscale", 1, "");
        // FakeRunner puts nothing in stderr; emulate the CLI's timeout message instead.
        let e = anyhow!("tailscale up --timeout 60s: timeout waiting for Tailscale service to enter a Running state; check health with \"tailscale status\"");
        assert!(still_connecting(&e));
        assert!(tailscale_up(&r).is_err());
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::runner::FakeRunner;

    /// Logged-out output (tailscale 1.102): nulls for the address list and the peer map.
    #[test]
    fn parses_logged_out_tailscale_status() {
        let json = r#"{"Version":"1.102.4","TUN":true,"BackendState":"NeedsLogin","AuthURL":"","TailscaleIPs":null,"Self":{"ID":"","HostName":"edex-os","DNSName":"","OS":"linux","TailscaleIPs":null,"Online":false},"Peer":null,"MagicDNSSuffix":"","CurrentTailnet":null}"#;
        let r = FakeRunner::default().with("tailscale status --json", json);
        let st = tailscale_query(&r);
        assert_eq!(st.backend_state, "NeedsLogin");
        assert_eq!(st.self_name, "edex-os");
        assert!(st.peers.is_empty());
    }

    #[test]
    fn exit_node_is_set_by_ip_not_by_the_listed_host_name() {
        let json = r#"{"BackendState":"Running","Peer":{"a":{"HostName":"Ari's MacBook","DNSName":"aris-macbook.tail.ts.net.","TailscaleIPs":["100.64.0.7","fd7a::7"],"ExitNodeOption":true}}}"#;
        let r = FakeRunner::default()
            .with("tailscale status --json", json)
            .with("tailscale set --exit-node=100.64.0.7", "");
        tailscale_exit_node(&r, Some("Ari's MacBook")).unwrap();
        assert!(r
            .calls()
            .contains(&"tailscale set --exit-node=100.64.0.7".to_string()));
        // Clearing does not need a lookup.
        let r = FakeRunner::default().with("tailscale set --exit-node=", "");
        tailscale_exit_node(&r, None).unwrap();
        assert_eq!(r.calls(), ["tailscale set --exit-node="]);
    }

    #[test]
    fn resolved_stub_is_not_reported_as_encrypted_dns() {
        assert!(!resolver_is_dnscrypt("127.0.0.53", || false));
        assert!(!resolver_is_dnscrypt("192.168.1.1", || true));
        assert!(!resolver_is_dnscrypt("127.0.0.1", || false));
        assert!(resolver_is_dnscrypt("127.0.0.1", || true));
        assert!(resolver_is_dnscrypt("127.0.2.1", || true));
    }

    #[test]
    fn parses_tailscale_status() {
        let json = r#"{"BackendState":"Running","AuthURL":"","MagicDNSSuffix":"tail.ts.net","Self":{"HostName":"laptop","DNSName":"laptop.tail.ts.net.","OS":"linux","TailscaleIPs":["100.64.0.1"],"Online":true},"Peer":{"a":{"HostName":"server","DNSName":"server.tail.ts.net.","OS":"linux","TailscaleIPs":["100.64.0.2"],"Online":true,"ExitNodeOption":true,"ExitNode":true},"b":{"HostName":"phone","OS":"iOS","TailscaleIPs":["100.64.0.3"],"Online":false}}}"#;
        let r = FakeRunner::default()
            .with("tailscale status --json", json)
            .with(
                "tailscale debug prefs",
                "{\"ExitNodeAllowLANAccess\": true}",
            );
        let s = tailscale_query(&r);
        assert_eq!(s.backend_state, "Running");
        assert_eq!(s.self_ip, "100.64.0.1");
        assert_eq!(s.peers.len(), 2);
        assert_eq!(s.peers[0].name, "server");
        assert_eq!(s.exit_node.as_deref(), Some("server"));
        assert!(s.allow_lan);
    }
}
