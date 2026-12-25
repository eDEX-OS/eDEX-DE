//! The privacy overlay: Tor, Tailscale, VPN, DNS/firewall and device indicators.

use platform::Platform;
use system::SysRequest;
use ui::form::Form;

use super::{build::*, Change};
use crate::{app::App, events::AppEvent};

pub const TAB_TOR: usize = 0;
pub const TAB_TAILSCALE: usize = 1;
pub const TAB_VPN: usize = 2;
pub const TAB_DNS: usize = 3;
pub const TAB_DEVICES: usize = 4;
const TABS: [&str; 5] = ["Tor", "Tailscale", "VPN", "DNS & Firewall", "Devices"];

mod id {
    pub const TOR_STATUS: u32 = 1;
    pub const TOR_MODE: u32 = 2;
    pub const TOR_BOOT: u32 = 3;
    pub const TOR_NEWNYM: u32 = 5;
    pub const TOR_BRIDGES: u32 = 6;
    pub const TOR_OBFS4: u32 = 7;
    pub const TOR_APPLY_BRIDGES: u32 = 8;
    pub const TOR_ON_LOGIN: u32 = 9;
    pub const TOR_CONFIRM: u32 = 10;
    pub const TOR_ON: u32 = 11;
    pub const TOR_NEWCIRC: u32 = 12;
    pub const TS_STATE: u32 = 101;
    pub const TS_LOGIN: u32 = 102;
    pub const TS_UP: u32 = 103;
    pub const TS_DOWN: u32 = 104;
    pub const TS_EXIT: u32 = 105;
    pub const TS_LAN: u32 = 106;
    pub const TS_ADVERTISE: u32 = 107;
    pub const TS_PEERS: u32 = 108;
    pub const TS_ON: u32 = 109;
    pub const VPN_LIST: u32 = 201;
    pub const VPN_PATH: u32 = 202;
    pub const VPN_IMPORT: u32 = 203;
    pub const VPN_DELETE: u32 = 204;
    pub const WG_LIST: u32 = 210;
    pub const WG_NAME: u32 = 211;
    pub const WG_ADDRESS: u32 = 212;
    pub const WG_DNS: u32 = 213;
    pub const WG_PEER_KEY: u32 = 214;
    pub const WG_ENDPOINT: u32 = 215;
    pub const WG_ALLOWED: u32 = 216;
    pub const WG_KEEPALIVE: u32 = 217;
    pub const WG_CREATE: u32 = 218;
    pub const WG_DELETE: u32 = 219;
    pub const VPN_ON: u32 = 220;
    pub const VPN_PICK: u32 = 221;
    pub const VPN_AUTO: u32 = 222;
    pub const VPN_AUTO_CONFIRM: u32 = 223;
    pub const DNS_TEST: u32 = 301;
    pub const FP_ENROLLED: u32 = 401;
}

#[derive(Default)]
pub struct PrivacyScratch {
    /// DOWN was pressed once: the next press disconnects (it drops remote access).
    pub ts_down_armed: bool,
    pub obfs4: String,
    pub bridges: usize,
    pub vpn_path: String,
    pub pending_transparent: bool,
    /// New WireGuard tunnel being filled in.
    pub wg: system::network::WireguardSpec,
    /// A Tor mode switch is running (the helper waits for bootstrap in transparent mode).
    pub tor_switching: Option<String>,
    /// Autoconnect was asked for on this tunnel (its UUID, or name if it has none); it needs
    /// a second, confirming click.
    pub vpn_auto_pending: Option<String>,
}

/// The modes the Tor switch can turn on.
const ON_MODES: [&str; 2] = ["socks5", "transparent"];
const BRIDGES: [&str; 3] = ["none", "snowflake", "obfs4"];

pub fn open(app: &mut App) {
    let f = &mut app.state.privacy;
    f.title = "PRIVACY".into();
    f.tabs = TABS.iter().map(|s| s.to_string()).collect();
    f.status = None;
    app.pscratch.bridges = BRIDGES
        .iter()
        .position(|b| *b == app.sys.privacy.tor.bridges)
        .unwrap_or(0);
    app.system.send(SysRequest::PrivacyQuery);
    app.system.send(SysRequest::NetworkQuery { rescan: false });
    app.system.send(SysRequest::FprintQuery {
        user: app.state.username.clone(),
    });
    rebuild(app);
}

pub fn select_tab(app: &mut App, tab: usize) {
    let f = &mut app.state.privacy;
    f.active = tab.min(TABS.len() - 1);
    f.form_state = Default::default();
    rebuild(app);
    if app.state.animations {
        app.state.motion.page_panel = None;
        app.state.motion.page = Some(ui::motion::Anim::enter(
            std::time::Instant::now(),
            ui::motion::NORMAL,
        ));
    }
}

pub fn rebuild(app: &mut App) {
    // A bar popover shows plain on/off switches with a picker; the rest stays on the full page.
    let quick = app.popover.is_some();
    let form = match app.state.privacy.active {
        TAB_TOR if quick => tor_quick(app),
        TAB_TAILSCALE if quick => tailscale_quick(app),
        TAB_VPN if quick => vpn_quick(app),
        TAB_TOR => tor(app),
        TAB_TAILSCALE => tailscale(app),
        TAB_VPN => vpn(app),
        TAB_DNS => dns(app),
        _ => devices(app),
    };
    let f = &mut app.state.privacy;
    if let Some(editing) = f.form_state.editing {
        if let Some(old) = f.form.control(editing).cloned() {
            let mut form = form;
            if let Some(c) = form.control_mut(editing) {
                c.kind = old.kind;
            }
            f.form = form;
            app.mark_overlay_dirty();
            return;
        }
    }
    f.form = form;
    app.mark_overlay_dirty();
}

/// Whether the Tor switch is on (eDEX's Tor in some mode).
fn tor_on(app: &App) -> bool {
    let m = &app.sys.privacy.tor.mode;
    !m.is_empty() && m != "off"
}

fn helper_installed() -> bool {
    std::path::Path::new("/usr/bin/edex-tor-mode").exists()
}

/// One plain line: off, switching, connecting, connected or what is wrong.
fn tor_status(app: &App) -> String {
    let t = &app.sys.privacy.tor;
    if !t.installed {
        return "tor is not installed".into();
    }
    if let Some(m) = &app.pscratch.tor_switching {
        return if m == "off" {
            "turning Tor off…".into()
        } else {
            format!("starting Tor ({m})…")
        };
    }
    if !tor_on(app) {
        return "off".into();
    }
    let what = if t.mode.starts_with("transparent") {
        "all traffic"
    } else {
        "socks5 proxy"
    };
    if !t.running {
        "error: not running".into()
    } else if !t.error.is_empty() {
        "error (see below)".into()
    } else if t.bootstrap_pct < 100 {
        format!("connecting… {}%", t.bootstrap_pct)
    } else {
        format!("connected ({what})")
    }
}

fn tor_switch(app: &App) -> Vec<ui::form::Control> {
    let t = &app.sys.privacy.tor;
    let mut v = vec![];
    if !t.installed || !helper_installed() {
        v.push(info(id::TOR_STATUS, "Status", tor_status(app)));
        v.push(note(
            0,
            "eDEX's Tor helper is missing. Reinstall edex-de (it brings tor and the helper).",
        ));
        return v;
    }
    let on = tor_on(app)
        || app
            .pscratch
            .tor_switching
            .as_deref()
            .is_some_and(|m| m != "off");
    v.push(toggle(id::TOR_ON, "Tor", on));
    v.push(info(id::TOR_STATUS, "Status", tor_status(app)));
    // The long explanations wrap as notes (the status value is one line). With the switch off
    // a tor that eDEX didn't start is just information, not an error: say so plainly (it used
    // to print the control-cookie failure, which read like something was broken).
    if !tor_on(app) && t.running {
        v.push(note(
            0,
            "Your system's own tor service is running; it is separate from this switch. Turning Tor on here starts eDEX's Tor in its place.",
        ));
    } else if !t.error.is_empty() && t.running {
        v.push(note(0, &t.error));
    } else if tor_on(app) && t.running && t.bootstrap_pct >= 100 {
        v.push(note(
            0,
            if t.mode.starts_with("transparent") {
                "All of this machine's traffic goes through Tor (LAN and Tailscale stay direct)."
            } else {
                "Apps set to use the proxy 127.0.0.1:9050 (or run with torsocks) go through Tor."
            },
        ));
    } else if tor_on(app) && !t.running {
        v.push(note(
            0,
            "Tor is switched on but not running: see journalctl -u edex-tor.",
        ));
    }
    if app.pscratch.pending_transparent {
        v.push(button(
            id::TOR_CONFIRM,
            "Transparent mode sends ALL traffic through Tor and blocks what Tor can't carry. Turn it on?",
            "YES, ALL TRAFFIC",
        ));
    }
    if tor_on(app) && t.running && t.error.is_empty() {
        if t.bootstrap_pct < 100 {
            v.push(progress(
                id::TOR_BOOT,
                "Bootstrap",
                t.bootstrap_pct as f32 / 100.0,
                &format!("{}%", t.bootstrap_pct),
            ));
        }
        v.push(button(
            id::TOR_NEWCIRC,
            "New circuit (rebuild open connections)",
            "NEW CIRCUIT",
        ));
        v.push(button(
            id::TOR_NEWNYM,
            "New session (new identity for new connections)",
            "NEW SESSION",
        ));
    }
    v
}

fn tor_quick(app: &App) -> Form {
    Form::default().section("Tor", tor_switch(app))
}

fn tor(app: &App) -> Form {
    let t = &app.sys.privacy.tor;
    let s = &app.pscratch;
    let mut form = Form::default().section("Tor", tor_switch(app));
    if !t.installed || !helper_installed() {
        return form;
    }
    let mode = app.config.privacy.tor_mode.as_str();
    form = form.section(
        "Options",
        vec![
            choice(
                id::TOR_MODE,
                "Mode when on",
                &ON_MODES,
                ON_MODES.iter().position(|m| *m == mode).unwrap_or(0),
            ),
            note(0, "socks5: only apps you point at the proxy 127.0.0.1:9050 (a browser's proxy setting, torsocks) use Tor; everything else is unchanged.\ntransparent: works like a VPN. All TCP and DNS goes through Tor and anything Tor can't carry is blocked, so nothing leaks if Tor drops. LAN and Tailscale stay direct."),
            toggle(
                id::TOR_ON_LOGIN,
                "Turn Tor back on at login if it was on",
                app.config.privacy.tor_mode_on_login,
            ),
            info(
                0,
                "Version",
                if t.version.is_empty() { "-".into() } else { t.version.clone() },
            ),
        ],
    );
    form.section("Bridges", vec![
        choice(id::TOR_BRIDGES, "Pluggable transport", &BRIDGES, s.bridges),
        text(id::TOR_OBFS4, "obfs4 bridge lines (separate with ;)", &s.obfs4, "obfs4 1.2.3.4:443 FINGERPRINT cert=… iat-mode=0"),
        button(id::TOR_APPLY_BRIDGES, "Write bridges and reload tor", "APPLY"),
        note(0, "Bridges hide that you use Tor from your network. Leave this at none unless Tor is blocked where you are."),
    ])
}

/// Turn Tor on in `mode` (transparent asks first) or off.
fn tor_set(app: &mut App, mode: &str) {
    if mode == "transparent" {
        app.pscratch.pending_transparent = true;
        return;
    }
    app.pscratch.pending_transparent = false;
    app.pscratch.tor_switching = Some(mode.to_string());
    app.state.privacy.status = None;
    app.system.send(SysRequest::TorMode(mode.into()));
}

/// Only the buttons that make sense in the current backend state.
fn ts_buttons(app: &App) -> Vec<ui::form::Control> {
    let t = &app.sys.privacy.tailscale;
    if !t.installed {
        return vec![note(
            0,
            "Install the tailscale package and enable tailscaled to join a tailnet.",
        )];
    }
    match t.backend_state.as_str() {
        "Running" => vec![button(
            id::TS_DOWN,
            if app.pscratch.ts_down_armed {
                "Really disconnect? This machine leaves the tailnet (SSH and Aetheris over Tailscale stop)"
            } else {
                "Disconnect from the tailnet"
            },
            if app.pscratch.ts_down_armed {
                "CONFIRM DOWN"
            } else {
                "DOWN"
            },
        )],
        "NeedsLogin" | "NoState" | "" => {
            vec![button(id::TS_LOGIN, "Log in (opens the browser)", "LOGIN")]
        }
        _ => vec![
            button(id::TS_UP, "Connect to the tailnet", "UP"),
            button(
                id::TS_LOGIN,
                "Log in as someone else (opens the browser)",
                "LOGIN",
            ),
        ],
    }
}

fn tailscale(app: &App) -> Form {
    let t = &app.sys.privacy.tailscale;
    let peers = t
        .peers
        .iter()
        .map(|p| {
            item(
                p.name.clone(),
                format!(
                    "{}  {}  {}{}",
                    if p.online { "online" } else { "offline" },
                    p.ip,
                    p.os,
                    if p.exit_node_option {
                        "  exit node"
                    } else {
                        ""
                    }
                ),
                p.exit_node_active,
                None,
            )
        })
        .collect();
    let mut exits = vec!["none".to_string()];
    exits.extend(
        t.peers
            .iter()
            .filter(|p| p.exit_node_option)
            .map(|p| p.name.clone()),
    );
    let esel = t
        .exit_node
        .as_ref()
        .and_then(|e| exits.iter().position(|x| x == e))
        .unwrap_or(0);
    let state = if !t.installed {
        "tailscale is not installed".to_string()
    } else {
        format!(
            "{}{}",
            t.backend_state,
            if t.self_ip.is_empty() {
                String::new()
            } else {
                format!("  {} ({})", t.self_name, t.self_ip)
            }
        )
    };
    Form::default()
        .section(
            "Tailscale",
            vec![
                info(id::TS_STATE, "State", state),
                info(
                    0,
                    "Tailnet",
                    if t.tailnet.is_empty() {
                        "-".into()
                    } else {
                        t.tailnet.clone()
                    },
                ),
            ]
            .into_iter()
            .chain(ts_buttons(app))
            .collect(),
        )
        .section(
            "Exit node",
            vec![
                if exits.len() > 1 {
                    choice_owned(id::TS_EXIT, "Use exit node", exits, esel)
                } else {
                    note(0, "No exit nodes are advertised in your tailnet (tailscale exit-node list is empty). Advertise one on another machine (below, or `tailscale set --advertise-exit-node`) and approve it in the admin console.")
                },
                toggle(
                    id::TS_LAN,
                    "Allow LAN access while using an exit node",
                    t.allow_lan,
                ),
                toggle(
                    id::TS_ADVERTISE,
                    "Advertise this machine as an exit node",
                    t.advertise_exit,
                ),
            ],
        )
        .section(
            "Peers",
            vec![list(id::TS_PEERS, "Devices", peers, None, "no peers")],
        )
}

fn ts_exits(app: &App) -> (Vec<String>, usize) {
    let t = &app.sys.privacy.tailscale;
    let mut exits = vec!["none".to_string()];
    exits.extend(
        t.peers
            .iter()
            .filter(|p| p.exit_node_option)
            .map(|p| p.name.clone()),
    );
    let sel = t
        .exit_node
        .as_ref()
        .and_then(|e| exits.iter().position(|x| x == e))
        .unwrap_or(0);
    (exits, sel)
}

fn tailscale_quick(app: &App) -> Form {
    let t = &app.sys.privacy.tailscale;
    if !t.installed {
        return Form::default().section("Tailscale", ts_buttons(app));
    }
    let mut v = vec![];
    match t.backend_state.as_str() {
        "NeedsLogin" | "NoState" | "" => {
            v.push(info(id::TS_STATE, "Status", "logged out"));
            v.push(button(id::TS_LOGIN, "Log in (opens the browser)", "LOGIN"));
        }
        st => {
            let running = st == "Running";
            // Starting: switched on, still reaching a relay (slow on a phone hotspot).
            v.push(toggle(id::TS_ON, "Tailscale", running || st == "Starting"));
            if running {
                let (exits, sel) = ts_exits(app);
                if exits.len() > 1 {
                    v.push(choice_owned(id::TS_EXIT, "Exit node", exits, sel));
                } else {
                    v.push(info(0, "Exit node", "none available"));
                    v.push(note(
                        0,
                        "No exit nodes are advertised in your tailnet. Turn one on with `tailscale set --advertise-exit-node` on that machine and approve it in the admin console.",
                    ));
                }
            } else if st == "Starting" {
                v.push(info(id::TS_STATE, "Status", "connecting…"));
            } else {
                v.push(info(id::TS_STATE, "Status", st.to_lowercase()));
            }
        }
    }
    Form::default().section("Tailscale", v)
}

/// Every saved VPN tunnel (WireGuard and NetworkManager VPNs), sorted by name.
fn all_vpns(app: &App) -> Vec<&system::network::Connection> {
    app.sys.network.vpn_connections.iter().collect()
}

/// The tunnel the VPN switch uses: the connected one, else the last picked one.
fn vpn_selected(app: &App) -> usize {
    let vpns = all_vpns(app);
    vpns.iter()
        .position(|c| c.active)
        .or_else(|| {
            vpns.iter()
                .position(|c| c.name == app.config.privacy.vpn_last)
        })
        .unwrap_or(0)
}

fn vpn_quick(app: &App) -> Form {
    let vpns = all_vpns(app);
    if vpns.is_empty() {
        return Form::default().section(
            "VPN",
            vec![note(
                0,
                "No VPN tunnels yet. Add or import one under All privacy settings.",
            )],
        );
    }
    let on = vpns.iter().any(|c| c.active);
    let names = vpns.iter().map(|c| c.name.clone()).collect();
    let mut v = vec![
        toggle(id::VPN_ON, "VPN", on),
        choice_owned(id::VPN_PICK, "Server", names, vpn_selected(app)),
    ];
    v.push(info(
        0,
        "Status",
        match vpns.iter().find(|c| c.active) {
            // The picker shows which one; the value column is one line.
            Some(_) => "connected".to_string(),
            None => "off".into(),
        },
    ));
    Form::default().section("VPN", v)
}

fn wireguard_tunnels(app: &App) -> Vec<&system::network::Connection> {
    app.sys
        .network
        .vpn_connections
        .iter()
        .filter(|c| c.kind == "wireguard")
        .collect()
}

fn other_vpns(app: &App) -> Vec<&system::network::Connection> {
    app.sys
        .network
        .vpn_connections
        .iter()
        .filter(|c| c.kind != "wireguard")
        .collect()
}

fn vpn(app: &App) -> Form {
    let conn_item = |c: &&system::network::Connection| {
        let mut it = item(
            c.name.clone(),
            if c.active {
                format!("connected  {}", c.kind)
            } else {
                c.kind.clone()
            },
            c.active,
            None,
        );
        it.action = Some(if c.active { "DISCONNECT" } else { "CONNECT" }.into());
        it
    };
    let tunnels = wireguard_tunnels(app);
    let wg_items = tunnels.iter().map(conn_item).collect();
    let selected = tunnels.get(app.state.privacy.form_state.list_cursor(id::WG_LIST));
    let public_key = selected
        .map(|c| {
            if c.wg_public_key.is_empty() {
                "(not readable)".to_string()
            } else {
                c.wg_public_key.clone()
            }
        })
        .unwrap_or_else(|| "-".into());
    let w = &app.pscratch.wg;
    let other_items = other_vpns(app).iter().map(conn_item).collect();
    Form::default()
        .section("WireGuard", {
            let mut v = vec![list(
                id::WG_LIST,
                "Tunnels (click one to highlight it)",
                wg_items,
                None,
                "no tunnels yet: create one below or import a .conf",
            )];
            if let Some(name) = selected.map(|c| c.name.clone()) {
                v.push(info(
                    0,
                    "Public key of the highlighted tunnel (add it on the server)",
                    public_key,
                ));
                let auto = selected.is_some_and(|c| c.autoconnect);
                v.push(toggle(
                    id::VPN_AUTO,
                    "Connect automatically (at boot and whenever the network comes up)",
                    auto,
                ));
                if selected.is_some_and(|c| app.pscratch.vpn_auto_pending.as_deref() == Some(c.key().as_str())) {
                    v.push(button(
                        id::VPN_AUTO_CONFIRM,
                        &format!("{name} will connect by itself on every boot and may carry all traffic. Turn autoconnect on?"),
                        "YES, AUTOCONNECT",
                    ));
                }
                v.push(button(id::WG_DELETE, &format!("Delete {name}"), "DELETE"));
            }
            v
        })
        .section(
            "New WireGuard tunnel",
            vec![
                text(id::WG_NAME, "Name (interface)", &w.name, "wg-home"),
                text(id::WG_ADDRESS, "Address", &w.address, "10.8.0.2/32"),
                text(id::WG_DNS, "DNS (optional)", &w.dns, "10.8.0.1"),
                text(
                    id::WG_PEER_KEY,
                    "Server public key",
                    &w.peer_public_key,
                    "44-character base64 key",
                ),
                text(
                    id::WG_ENDPOINT,
                    "Server endpoint",
                    &w.endpoint,
                    "vpn.example.com:51820",
                ),
                text(
                    id::WG_ALLOWED,
                    "Allowed IPs",
                    &w.allowed_ips,
                    "0.0.0.0/0, ::/0 (all traffic)",
                ),
                text(
                    id::WG_KEEPALIVE,
                    "Keepalive seconds (optional)",
                    &if w.keepalive > 0 {
                        w.keepalive.to_string()
                    } else {
                        String::new()
                    },
                    "25",
                ),
                button(id::WG_CREATE, "Generate keys and create", "CREATE"),
            ],
        )
        .section("Import and other VPNs (NetworkManager)", {
            let mut v = vec![
                list(
                    id::VPN_LIST,
                    "OpenVPN and other connections",
                    other_items,
                    None,
                    "no other VPN connections",
                ),
                text(
                    id::VPN_PATH,
                    "Import file",
                    &app.pscratch.vpn_path,
                    "/path/to/config.ovpn or wg0.conf",
                ),
                button(id::VPN_IMPORT, "Import OpenVPN / WireGuard file", "IMPORT"),
                note(0, "Imported tunnels start disconnected with autoconnect off. Long file names are kept as the display name; the interface gets a shortened one (Linux allows 15 characters)."),
            ];
            let others = other_vpns(app);
            if let Some(c) = others.get(app.state.privacy.form_state.list_cursor(id::VPN_LIST)) {
                v.push(button(
                    id::VPN_DELETE,
                    &format!("Delete {}", c.name),
                    "DELETE",
                ));
            }
            v
        })
}

fn dns(app: &App) -> Form {
    let d = &app.sys.privacy.dns;
    Form::default()
        .section("DNS", vec![
            info(0, "Resolver", d.resolver.clone()),
            info(0, "dnscrypt-proxy", if d.dnscrypt_active { "active (encrypted DNS)" } else { "not active" }),
            info(0, "Test query", d.test_result.clone()),
            button(id::DNS_TEST, "Resolve check.torproject.org", "TEST"),
        ])
        .section("Firewall", vec![
            info(0, "nftables", if app.sys.privacy.firewall_active { "active" } else { "inactive" }),
            note(0, if app.sys.privacy.firewall_active {
                "With the eDEX-OS rules, inbound connections are dropped except on the Tailscale interface. Tor transparent mode adds a fail-closed output policy."
            } else {
                "No nftables firewall is loaded, so nothing filters inbound connections. Enable it with: sudo systemctl enable --now nftables (eDEX-OS ships rules that only allow Tailscale in)."
            }),
        ])
}

fn devices(app: &App) -> Form {
    let s = &app.state.status;
    let f = &app.sys.fprint;
    let enrolled = f
        .enrolled
        .iter()
        .map(|e| item(super::settings::finger_label(e), "", false, None))
        .collect();
    Form::default()
        .section(
            "Live indicators",
            vec![
                info(
                    0,
                    "Microphone",
                    if s.mic_active { "IN USE" } else { "idle" },
                ),
                info(0, "Camera", if s.camera_active { "IN USE" } else { "idle" }),
                info(
                    0,
                    "Fingerprint daemon",
                    if s.fprintd_active { "active" } else { "idle" },
                ),
                info(
                    0,
                    "Tor",
                    format!(
                        "{}{}",
                        s.tor_mode,
                        if s.tor_active {
                            " (daemon running)"
                        } else {
                            ""
                        }
                    ),
                ),
                info(
                    0,
                    "Tailscale",
                    if s.tailscale_active {
                        "connected"
                    } else {
                        "disconnected"
                    },
                ),
                info(
                    0,
                    "Other VPN (WireGuard, OpenVPN)",
                    if s.vpn_active { "active" } else { "inactive" },
                ),
            ],
        )
        .section(
            "Fingerprint",
            if f.available {
                vec![
                    info(0, "Reader", f.device.clone()),
                    list(
                        id::FP_ENROLLED,
                        "Enrolled fingers",
                        enrolled,
                        None,
                        "none: enrol under Settings → Security",
                    ),
                ]
            } else {
                vec![info(0, "Reader", "none found")]
            },
        )
}

pub fn on_change(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, ch: Change) {
    match id {
        id::TOR_ON => {
            if let Change::Toggle(v) = ch {
                if v {
                    let mode = match app.config.privacy.tor_mode.as_str() {
                        "transparent" => "transparent",
                        _ => "socks5",
                    };
                    tor_set(app, mode);
                } else {
                    tor_set(app, "off");
                }
            }
        }
        id::TOR_MODE => {
            if let Change::Choice(i) = ch {
                let mode = ON_MODES[i.min(1)];
                app.config.privacy.tor_mode = mode.into();
                app.commit_config(platform, false);
                // Switch now only if Tor is on; otherwise it's the mode the switch will use.
                if tor_on(app) && !app.sys.privacy.tor.mode.starts_with(mode) {
                    tor_set(app, mode);
                } else {
                    app.pscratch.pending_transparent = false;
                }
            }
        }
        id::TOR_CONFIRM => {
            app.pscratch.pending_transparent = false;
            app.config.privacy.tor_mode = "transparent".into();
            app.commit_config(platform, false);
            app.pscratch.tor_switching = Some("transparent".into());
            app.system.send(SysRequest::TorMode("transparent".into()));
        }
        id::TOR_NEWNYM => app.system.send(SysRequest::TorNewnym),
        id::TOR_NEWCIRC => app.system.send(SysRequest::TorNewCircuits),
        id::TS_ON => {
            if let Change::Toggle(v) = ch {
                app.system.send(if v {
                    SysRequest::TailscaleUp
                } else {
                    SysRequest::TailscaleDown
                });
            }
        }
        id::VPN_ON => {
            if let Change::Toggle(v) = ch {
                let vpns = all_vpns(app);
                if v {
                    if let Some(c) = vpns.get(vpn_selected(app)) {
                        app.system.send(SysRequest::ConnectionUp(c.key()));
                    }
                } else {
                    let active: Vec<String> =
                        vpns.iter().filter(|c| c.active).map(|c| c.key()).collect();
                    for n in active {
                        app.system.send(SysRequest::ConnectionDown(n));
                    }
                }
            }
        }
        id::VPN_PICK => {
            if let Change::Choice(i) = ch {
                let vpns = all_vpns(app);
                if let Some(chosen) = vpns.get(i) {
                    let (pick, pick_key) = (chosen.name.clone(), chosen.key());
                    let active: Vec<String> = vpns
                        .iter()
                        .filter(|c| c.active && c.key() != pick_key)
                        .map(|c| c.key())
                        .collect();
                    // While on, picking another server moves the tunnel there.
                    if !active.is_empty() {
                        for n in active {
                            app.system.send(SysRequest::ConnectionDown(n));
                        }
                        app.system.send(SysRequest::ConnectionUp(pick_key));
                    }
                    app.config.privacy.vpn_last = pick;
                    app.commit_config(platform, false);
                }
            }
        }
        id::VPN_AUTO => {
            if let Change::Toggle(v) = ch {
                let tunnels = wireguard_tunnels(app);
                let cur = app.state.privacy.form_state.list_cursor(id::WG_LIST);
                if let Some(key) = tunnels.get(cur).map(|c| c.key()) {
                    if v {
                        app.pscratch.vpn_auto_pending = Some(key);
                    } else {
                        app.pscratch.vpn_auto_pending = None;
                        app.system
                            .send(SysRequest::ConnectionAutoconnect(key, false));
                    }
                }
            }
        }
        id::VPN_AUTO_CONFIRM => {
            if let Some(key) = app.pscratch.vpn_auto_pending.take() {
                app.system
                    .send(SysRequest::ConnectionAutoconnect(key, true));
            }
        }
        id::TOR_ON_LOGIN => {
            if let Change::Toggle(v) = ch {
                app.config.privacy.tor_mode_on_login = v;
                app.commit_config(platform, false);
            }
        }
        id::TOR_BRIDGES => {
            if let Change::Choice(i) = ch {
                app.pscratch.bridges = i;
            }
        }
        id::TOR_OBFS4 => {
            if let Change::Text(t) = ch {
                app.pscratch.obfs4 = t;
            }
        }
        id::TOR_APPLY_BRIDGES => {
            let kind = match app.pscratch.bridges {
                1 => "snowflake",
                2 => "obfs4",
                _ => "clear",
            };
            let lines = app
                .pscratch
                .obfs4
                .split(';')
                .map(|l| l.trim())
                .filter(|l| !l.is_empty())
                .collect::<Vec<_>>()
                .join("\n");
            app.system.send(SysRequest::TorBridges {
                kind: kind.into(),
                lines,
            });
        }
        id::TS_LOGIN => app.system.send(SysRequest::TailscaleLogin),
        id::TS_UP => app.system.send(SysRequest::TailscaleUp),
        id::TS_DOWN => {
            if app.pscratch.ts_down_armed {
                app.pscratch.ts_down_armed = false;
                app.system.send(SysRequest::TailscaleDown);
            } else {
                app.pscratch.ts_down_armed = true;
            }
        }
        id::TS_EXIT => {
            if let Change::Choice(i) = ch {
                let (exits, _) = ts_exits(app);
                let node = if i == 0 { None } else { exits.get(i).cloned() };
                app.config.privacy.tailscale_exit_node = node.clone().unwrap_or_default();
                app.commit_config(platform, false);
                app.system.send(SysRequest::TailscaleExitNode(node));
            }
        }
        id::TS_LAN => {
            if let Change::Toggle(v) = ch {
                app.system.send(SysRequest::TailscaleAllowLan(v));
            }
        }
        id::TS_ADVERTISE => {
            if let Change::Toggle(v) = ch {
                app.system.send(SysRequest::TailscaleAdvertiseExit(v));
            }
        }
        id::VPN_LIST | id::WG_LIST => {
            if let Change::ListAction(i) = ch {
                let list = if id == id::WG_LIST {
                    wireguard_tunnels(app)
                } else {
                    other_vpns(app)
                };
                if let Some(c) = list.get(i) {
                    let req = if c.active {
                        SysRequest::ConnectionDown(c.key())
                    } else {
                        SysRequest::ConnectionUp(c.key())
                    };
                    app.system.send(req);
                }
            }
        }
        id::VPN_PATH => {
            if let Change::Text(t) = ch {
                app.pscratch.vpn_path = t;
            }
        }
        id::VPN_IMPORT => {
            let p = app.pscratch.vpn_path.trim().to_string();
            if !p.is_empty() {
                app.system.send(SysRequest::VpnImport(p));
                app.pscratch.vpn_path.clear();
            }
        }
        id::VPN_DELETE | id::WG_DELETE => {
            let (list, list_id) = if id == id::WG_DELETE {
                (wireguard_tunnels(app), id::WG_LIST)
            } else {
                (other_vpns(app), id::VPN_LIST)
            };
            let cur = app.state.privacy.form_state.list_cursor(list_id);
            if let Some(name) = list.get(cur).map(|c| c.name.clone()) {
                app.system.send(SysRequest::ConnectionDelete(name));
            }
        }
        id::WG_NAME
        | id::WG_ADDRESS
        | id::WG_DNS
        | id::WG_PEER_KEY
        | id::WG_ENDPOINT
        | id::WG_ALLOWED
        | id::WG_KEEPALIVE => {
            if let Change::Text(t) = ch {
                let w = &mut app.pscratch.wg;
                match id {
                    id::WG_NAME => w.name = t,
                    id::WG_ADDRESS => w.address = t,
                    id::WG_DNS => w.dns = t,
                    id::WG_PEER_KEY => w.peer_public_key = t,
                    id::WG_ENDPOINT => w.endpoint = t,
                    id::WG_ALLOWED => w.allowed_ips = t,
                    _ => w.keepalive = t.trim().parse().unwrap_or(0),
                }
            }
        }
        id::WG_CREATE => match app.pscratch.wg.validate() {
            Ok(()) => {
                app.system
                    .send(SysRequest::WireguardCreate(app.pscratch.wg.clone()));
                app.pscratch.wg = Default::default();
            }
            Err(e) => app.state.privacy.status = Some(format!("WireGuard: {e}")),
        },
        id::DNS_TEST => app.system.send(SysRequest::PrivacyQuery),
        _ => {}
    }
}
