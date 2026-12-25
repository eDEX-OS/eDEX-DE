//! eDEX Link in the shell: talks to `edex-linkd` over its control socket (JSON lines) and drives
//! the PHONE panel. A thread follows the daemon's event stream (reconnecting while the daemon is
//! down); one-shot commands run on a worker thread. Phone notifications and incoming texts become
//! eDEX notifications.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use calloop::channel;
use serde_json::{json, Value};
use tracing::{info, warn};

use platform::Platform;
use ui::hit::LinkAction;
use ui::state::{
    LinkAttachment, LinkConversation, LinkMessage, LinkNotif, LinkNotifAction, LinkTransfer,
    PanelFocus,
};

use crate::{app::App, events::AppEvent};

#[derive(Debug)]
pub enum LinkEvent {
    /// The event stream (re)connected or dropped.
    Daemon(bool),
    /// One event from the daemon.
    Event(Value),
    /// The answer to a command: (what it was for, the answer).
    Reply(&'static str, Value),
    /// New laptop clipboard text (automatic clipboard).
    Clipboard(String),
}

pub fn socket() -> PathBuf {
    // The same override the daemon takes (tests, a second daemon).
    if let Ok(p) = std::env::var("EDEX_LINK_SOCKET") {
        if !p.is_empty() {
            return p.into();
        }
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(runtime).join("edex-link.sock")
}

type Job = (&'static str, Value);

#[derive(Default)]
pub struct Link {
    jobs: Option<mpsc::Sender<Job>>,
    /// The last clipboard text that crossed (either way), so the watcher doesn't echo it.
    clip_last: Arc<Mutex<String>>,
    clip_watch: bool,
}

fn send_app(tx: &Arc<Mutex<channel::Sender<AppEvent>>>, ev: LinkEvent) {
    if let Ok(t) = tx.lock() {
        let _ = t.send(AppEvent::Link(ev));
    }
}

/// One request, one answer line.
fn request(req: &Value) -> Result<Value, String> {
    let mut s = UnixStream::connect(socket()).map_err(|e| e.to_string())?;
    s.set_read_timeout(Some(Duration::from_secs(80))).ok();
    writeln!(s, "{req}").map_err(|e| e.to_string())?;
    let mut line = String::new();
    BufReader::new(&s)
        .read_line(&mut line)
        .map_err(|e| e.to_string())?;
    serde_json::from_str(&line).map_err(|e| e.to_string())
}

/// The Link app opened: fresh status and conversations.
pub fn opened(app: &mut App) {
    start(app);
    refresh(app);
}

/// Turn the daemon on or off (`systemctl --user enable|disable --now edex-linkd`).
pub fn set_enabled(app: &mut App, on: bool) {
    app.state.link.enabled = on;
    if on {
        write_daemon_env(&app.config.link);
        check_kdeconnect(app);
    } else {
        app.state.link.kde_prompt = false;
    }
    let verb = if on { "enable" } else { "disable" };
    match std::process::Command::new("systemctl")
        .args(["--user", verb, "--now", "edex-linkd.service"])
        .status()
    {
        Ok(s) if s.success() => info!(on, "eDEX Link daemon {verb}d"),
        Ok(s) => warn!("systemctl {verb} edex-linkd: {s}"),
        Err(e) => warn!("systemctl: {e}"),
    }
    if on {
        start(app);
    } else {
        app.state.link.daemon = false;
    }
}

/// Where the daemon's environment file goes (`EnvironmentFile=-%E/edex-link/daemon.env`).
pub fn daemon_env_path() -> PathBuf {
    let config = std::env::var("XDG_CONFIG_HOME")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| format!("{}/.config", std::env::var("HOME").unwrap_or_default()));
    PathBuf::from(config).join("edex-link/daemon.env")
}

/// Write the daemon's settings (port, download folder, disabled links); true when the file
/// changed.
pub fn write_daemon_env(cfg: &settings::config::Link) -> bool {
    let home = std::env::var("HOME").unwrap_or_default();
    let text = cfg.daemon_env(&home);
    let path = daemon_env_path();
    if std::fs::read_to_string(&path).is_ok_and(|old| old == text) {
        return false;
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    match std::fs::write(&path, text) {
        Ok(()) => true,
        Err(e) => {
            warn!("link: cannot write {}: {e}", path.display());
            false
        }
    }
}

/// Settings → eDEX Link changed: rewrite the daemon's environment, and restart it when that
/// changed while it runs.
pub fn settings_changed(app: &mut App) {
    if write_daemon_env(&app.config.link) && app.config.link.enabled {
        let _ = std::process::Command::new("systemctl")
            .args(["--user", "try-restart", "edex-linkd.service"])
            .status();
        info!("link: daemon settings changed, restarted edex-linkd");
    }
    clip_watch(app);
}

/// The KDE Connect daemon's autostart entry name.
const KDE_AUTOSTART: &str = "org.kde.kdeconnect.daemon.desktop";

/// KDE Connect starts with the session: its autostart entry exists in a system autostart dir
/// (or the user's) and the user's copy doesn't hide it.
pub fn kdeconnect_autostarts(system_dirs: &[PathBuf], user_dir: &std::path::Path) -> bool {
    let hidden = |text: &str| {
        text.lines().any(|l| {
            let l = l.trim().replace(' ', "");
            l.eq_ignore_ascii_case("Hidden=true") || l.eq_ignore_ascii_case("X-GNOME-Autostart-enabled=false")
        })
    };
    if let Ok(text) = std::fs::read_to_string(user_dir.join(KDE_AUTOSTART)) {
        return !hidden(&text);
    }
    system_dirs.iter().any(|d| {
        std::fs::read_to_string(d.join(KDE_AUTOSTART)).is_ok_and(|t| !hidden(&t))
    })
}

fn user_autostart_dir() -> PathBuf {
    daemon_env_path()
        .parent()
        .and_then(|p| p.parent())
        .map(|c| c.join("autostart"))
        .unwrap_or_else(|| PathBuf::from("/nonexistent"))
}

fn system_autostart_dirs() -> Vec<PathBuf> {
    std::env::var("XDG_CONFIG_DIRS")
        .ok()
        .filter(|v| !v.is_empty())
        .unwrap_or_else(|| "/etc/xdg".into())
        .split(':')
        .map(|d| PathBuf::from(d).join("autostart"))
        .collect()
}

fn kdeconnect_running() -> bool {
    std::process::Command::new("pgrep")
        .args(["-x", "kdeconnectd"])
        .output()
        .is_ok_and(|o| o.status.success())
}

/// Ask once whether to turn off KDE Connect when it runs or autostarts next to eDEX Link.
pub fn check_kdeconnect(app: &mut App) {
    if !app.config.link.kdeconnect.is_empty() || app.state.link.kde_prompt {
        return;
    }
    if kdeconnect_running() || kdeconnect_autostarts(&system_autostart_dirs(), &user_autostart_dir())
    {
        info!("link: KDE Connect runs too; asking whether to turn it off");
        app.state.link.kde_prompt = true;
    }
}

/// Hide KDE Connect's autostart for this user (a `Hidden=true` override) and stop it.
pub fn disable_kdeconnect(user_dir: &std::path::Path) -> std::io::Result<()> {
    std::fs::create_dir_all(user_dir)?;
    std::fs::write(
        user_dir.join(KDE_AUTOSTART),
        "[Desktop Entry]\n# eDEX Link replaces KDE Connect (Settings → Bluetooth → eDEX Link).\nType=Application\nName=KDE Connect\nHidden=true\n",
    )
}

/// Laptop clipboard → phone while `clipboard_auto` is on: `wl-paste --watch` hands each new
/// text selection over (NUL-separated); the text that just came from the phone isn't echoed.
fn clip_watch(app: &mut App) {
    if app.link.clip_watch || !app.config.link.enabled || !app.config.link.clipboard_auto {
        return;
    }
    if std::env::var_os("WAYLAND_DISPLAY").is_none() {
        return;
    }
    app.link.clip_watch = true;
    let last = app.link.clip_last.clone();
    let tx = app.tx.clone();
    std::thread::Builder::new()
        .name("link-clip".into())
        .spawn(move || {
            let child = std::process::Command::new("wl-paste")
                .args([
                    "--type",
                    "text",
                    "--watch",
                    "sh",
                    "-c",
                    "cat; printf '\\0'",
                ])
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn();
            let Ok(mut child) = child else {
                warn!("link: wl-paste --watch is not available; no automatic clipboard");
                return;
            };
            let Some(out) = child.stdout.take() else {
                return;
            };
            let mut r = BufReader::new(out);
            let mut buf = Vec::new();
            while r.read_until(0, &mut buf).is_ok_and(|n| n > 0) {
                if buf.last() == Some(&0) {
                    buf.pop();
                }
                let text = String::from_utf8_lossy(&buf).trim_end_matches('\n').to_string();
                buf.clear();
                let fresh = last.lock().is_ok_and(|mut l| {
                    let fresh = !text.is_empty() && *l != text && text.len() <= 256 * 1024;
                    if fresh {
                        *l = text.clone();
                    }
                    fresh
                });
                if fresh {
                    send_app(&tx, LinkEvent::Clipboard(text));
                }
            }
        })
        .ok();
}

/// Start following the daemon (once).
pub fn start(app: &mut App) {
    app.state.link.enabled = app.config.link.enabled;
    if app.config.link.enabled {
        write_daemon_env(&app.config.link);
        check_kdeconnect(app);
        clip_watch(app);
    }
    if app.link.jobs.is_some() {
        return;
    }
    let events = app.tx.clone();
    std::thread::Builder::new()
        .name("link-events".into())
        .spawn(move || loop {
            if let Ok(mut s) = UnixStream::connect(socket()) {
                if writeln!(s, "{}", json!({"cmd": "subscribe"})).is_ok() {
                    send_app(&events, LinkEvent::Daemon(true));
                    for line in BufReader::new(&s).lines() {
                        let Ok(line) = line else { break };
                        if let Ok(v) = serde_json::from_str::<Value>(&line) {
                            if v.get("event").is_some() {
                                send_app(&events, LinkEvent::Event(v));
                            }
                        }
                    }
                    send_app(&events, LinkEvent::Daemon(false));
                }
            }
            std::thread::sleep(Duration::from_secs(5));
        })
        .ok();
    let (tx, rx) = mpsc::channel::<Job>();
    let replies = app.tx.clone();
    std::thread::Builder::new()
        .name("link-jobs".into())
        .spawn(move || {
            while let Ok((what, req)) = rx.recv() {
                let answer = request(&req).unwrap_or_else(|e| json!({"ok": false, "error": e}));
                send_app(&replies, LinkEvent::Reply(what, answer));
            }
        })
        .ok();
    app.link.jobs = Some(tx);
}

fn job(app: &App, what: &'static str, req: Value) {
    if let Some(j) = &app.link.jobs {
        let _ = j.send((what, req));
    }
}

fn refresh(app: &App) {
    job(app, "status", json!({"cmd": "status"}));
    job(app, "texts.status", json!({"cmd": "texts.status"}));
}

fn conversations(app: &App) {
    job(
        app,
        "texts.conversations",
        json!({"cmd": "texts.conversations", "limit": 30}),
    );
}

fn notify(app: &mut App, platform: &mut Platform<AppEvent>, source: &str, title: &str, body: &str) {
    let id = 0x7d00_0000 + (app.store.history.len() as u32 % 0x00ff_ffff);
    app.store.push(notifications::Notification {
        id,
        app: source.into(),
        icon: String::new(),
        summary: title.into(),
        body: body.chars().take(400).collect(),
        actions: Vec::new(),
        urgency: notifications::Urgency::Normal,
        timeout_ms: None,
        progress: None,
        transient: false,
        desktop_entry: None,
        created: Instant::now(),
        wall_time: 0,
    });
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

pub fn on_event(app: &mut App, platform: &mut Platform<AppEvent>, ev: LinkEvent) {
    let l = &mut app.state.link;
    match ev {
        LinkEvent::Daemon(up) => {
            l.daemon = up;
            if up {
                refresh(app);
            } else {
                l.link = None;
            }
        }
        LinkEvent::Event(v) => on_daemon_event(app, platform, v),
        LinkEvent::Reply(what, v) => on_reply(app, what, v),
        LinkEvent::Clipboard(text) => {
            if app.config.link.clipboard_auto && app.state.link.link.is_some() {
                job(
                    app,
                    "clip.auto",
                    json!({"cmd": "send", "t": "clip.set", "b": {"text": text, "time": now_ms()}}),
                );
            }
        }
    }
    app.mark_canvas_dirty();
    app.mark_overlay_dirty();
}

fn on_daemon_event(app: &mut App, platform: &mut Platform<AppEvent>, v: Value) {
    let ev = v["event"].as_str().unwrap_or_default();
    match ev {
        "link" => {
            app.state.link.link = v["link"]
                .as_str()
                .map(str::to_string)
                .filter(|_| v["state"] == "connected");
            refresh(app);
        }
        "pair.open" => app.state.link.pairing_uri = v["uri"].as_str().map(str::to_string),
        "pair.sas" => app.state.link.sas = v["sas"].as_str().map(str::to_string),
        "paired" | "pair.closed" | "unpaired" => {
            app.state.link.pairing_uri = None;
            app.state.link.sas = None;
            if ev == "paired" {
                check_kdeconnect(app);
            }
            if ev == "unpaired" {
                app.state.link.notifications.clear();
                app.state.link.transfers.clear();
                app.state.link.device = None;
            }
            refresh(app);
        }
        "phone" => {
            let t = v["t"].as_str().unwrap_or_default();
            let b = &v["b"];
            match t {
                "status.battery" => {
                    let before = app.state.link.battery;
                    app.state.link.battery = b["level"]
                        .as_u64()
                        .map(|lv| (lv as u8, b["charging"] == true));
                    if app.config.link.low_battery_toast
                        && battery_went_low(before, app.state.link.battery)
                    {
                        let lv = app.state.link.battery.map(|b| b.0).unwrap_or(0);
                        let name = app.state.link.paired.clone().unwrap_or_else(|| "Phone".into());
                        notify(app, platform, "eDEX Link", &format!("{name} battery low"), &format!("{lv}% left"));
                    }
                }
                "status.device" => {
                    app.state.link.device = Some(ui::state::LinkDevice {
                        network: b["network"].as_str().unwrap_or_default().into(),
                        signal: b["signal"].as_u64().map(|n| n.min(4) as u8),
                        carrier: b["carrier"].as_str().unwrap_or_default().into(),
                        dnd: b["dnd"] == true,
                        ringer: b["ringer"].as_str().unwrap_or_default().into(),
                    });
                }
                "notif.posted" => {
                    let n = parse_notif(b);
                    if app.config.link.notif_blocked(&n.pkg, &n.app) {
                        return;
                    }
                    let fresh = !app.state.link.notifications.iter().any(|x| x.key == n.key);
                    let toast = fresh && b["silent"] != true && b["ongoing"] != true;
                    if b["ongoing"] != true {
                        let list = &mut app.state.link.notifications;
                        list.retain(|x| x.key != n.key);
                        list.insert(0, n.clone());
                        list.truncate(50);
                    }
                    if toast {
                        let source = if n.app.is_empty() { "Phone".to_string() } else { n.app.clone() };
                        notify(app, platform, &source, &n.title, &n.text);
                    }
                }
                "notif.removed" => {
                    let key = b["key"].as_str().unwrap_or_default();
                    app.state.link.notifications.retain(|n| n.key != key);
                    if app.state.link.notif_reply.as_deref() == Some(key) {
                        app.state.link.notif_reply = None;
                    }
                }
                "media.state" => {
                    app.state.link.media = b["sessions"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .map(|m| ui::state::LinkMedia {
                            id: m["id"].as_str().unwrap_or_default().into(),
                            app: m["app"].as_str().unwrap_or_default().into(),
                            title: m["title"].as_str().unwrap_or_default().into(),
                            artist: m["artist"].as_str().unwrap_or_default().into(),
                            playing: m["playing"] == true,
                        })
                        .collect();
                }
                "find.state" => app.state.link.ringing = b["ringing"] == true,
                "clip.set" => {
                    // From the phone (the daemon put it on the clipboard): don't send it back.
                    if let (Some(t), Ok(mut last)) = (b["text"].as_str(), app.link.clip_last.lock()) {
                        *last = t.to_string();
                    }
                }
                "find.ring" => {
                    app.state.link.status = "the phone is looking for this laptop".into()
                }
                "call.state" if b["state"] == "ringing" => {
                    let who = b["name"]
                        .as_str()
                        .or(b["number"].as_str())
                        .unwrap_or("Unknown caller")
                        .to_string();
                    notify(app, platform, "Phone", "Incoming call", &who);
                    if app.config.link.call_pause_media
                        && app.state.media.as_ref().is_some_and(|m| m.playing)
                    {
                        crate::desktop::pause_media(app);
                    }
                }
                _ => {}
            }
        }
        "file.incoming" | "file.sending" | "file.progress" => {
            let id = v["xfer_id"].as_str().unwrap_or_default().to_string();
            let size = v["size"].as_u64().unwrap_or(0);
            let done = v["received"].as_u64().or(v["offset"].as_u64()).unwrap_or(0);
            let list = &mut app.state.link.transfers;
            match list.iter_mut().find(|t| t.id == id) {
                Some(t) => {
                    t.done = done.max(t.done);
                    if size > 0 {
                        t.size = size;
                    }
                }
                None => list.push(LinkTransfer {
                    id,
                    name: v["name"]
                        .as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| "file".into()),
                    size,
                    done,
                    incoming: ev == "file.incoming",
                }),
            }
        }
        "file.received" => {
            end_transfer(app, &v);
            let path = v["path"].as_str().unwrap_or_default().to_string();
            app.state.link.status =
                format!("received {}", path.rsplit('/').next().unwrap_or(&path));
            notify(app, platform, "eDEX Link", "File from the phone", &path);
        }
        "file.sent" => {
            end_transfer(app, &v);
            app.state.link.status = "file sent to the phone".into()
        }
        "file.failed" | "file.rejected" | "file.cancelled" => {
            end_transfer(app, &v);
            app.state.link.status = "the file transfer failed".into()
        }
        "texts.state" => {
            app.state.link.texts_paired = v["paired"] == true;
            let was = app.state.link.texts_connected;
            app.state.link.texts_connected = v["connected"] == true;
            if !was && app.state.link.texts_connected {
                conversations(app);
            }
        }
        "texts.emoji" => {
            app.state.link.texts_emoji = v["emoji"].as_str().map(str::to_string);
        }
        "texts.paired" => {
            app.state.link.texts_pairing = false;
            app.state.link.texts_emoji = None;
            app.state.link.status = "Google Messages paired".into();
            refresh(app);
        }
        "texts.error" if app.state.link.texts_pairing => {
            app.state.link.texts_pairing = false;
            app.state.link.texts_emoji = None;
            app.state.link.status = format!(
                "texts pairing failed: {}",
                v["error"].as_str().unwrap_or("?")
            );
        }
        "texts.message" => {
            let m = &v["message"];
            let conv = m["conversation"].as_str().unwrap_or_default().to_string();
            let text = m["text"].as_str().unwrap_or_default().to_string();
            let from_me = m["from_me"] == true;
            let selected_id = app
                .state
                .link
                .selected
                .and_then(|i| app.state.link.conversations.get(i))
                .map(|c| c.id.clone());
            // Google sends a message again on every status change (sending, sent, delivered,
            // read), and a message sent from here first under a temporary id: one entry each.
            let msg = parse_message(m);
            load_images(app, std::slice::from_ref(&msg));
            let seen = app
                .state
                .link
                .messages
                .iter()
                .position(|x| same_message(x, &msg));
            if selected_id.as_deref() == Some(conv.as_str()) {
                match seen {
                    Some(i) => app.state.link.messages[i] = msg,
                    None => app.state.link.messages.push(msg),
                }
            }
            if !from_me && !text.is_empty() && seen.is_none() {
                let name = app
                    .state
                    .link
                    .conversations
                    .iter()
                    .find(|c| c.id == conv)
                    .map(|c| c.name.clone())
                    .unwrap_or_else(|| "Text message".into());
                notify(app, platform, "Messages", &name, &text);
            }
            conversations(app);
        }
        _ => {}
    }
}

fn on_reply(app: &mut App, what: &str, v: Value) {
    let l = &mut app.state.link;
    if what == "texts.pair" && v["ok"] != true {
        l.texts_pairing = false;
        l.texts_emoji = None;
    }
    if v["ok"] == false {
        if let Some(e) = v["error"].as_str() {
            if what != "status" && what != "texts.status" {
                l.status = e.to_string();
            }
        }
        return;
    }
    match what {
        "status" => {
            l.daemon = true;
            let pair = v["pairs"].as_array().and_then(|p| p.first());
            l.paired = pair.and_then(|p| p["name"].as_str()).map(str::to_string);
            l.link = pair.and_then(|p| p["link"].as_str()).map(str::to_string);
            l.battery = v["status"]["status.battery"]["level"]
                .as_u64()
                .map(|lv| (lv as u8, v["status"]["status.battery"]["charging"] == true));
            if v["pairing"] != true {
                l.pairing_uri = None;
                l.sas = None;
            }
        }
        "texts.status" => {
            l.texts_paired = v["paired"] == true;
            l.texts_connected = v["connected"] == true;
            if l.texts_paired {
                conversations(app);
            }
        }
        "pair.start" => l.pairing_uri = v["uri"].as_str().map(str::to_string),
        "texts.conversations" => {
            let selected_id = l
                .selected
                .and_then(|i| l.conversations.get(i))
                .map(|c| c.id.clone());
            l.conversations = v["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|c| LinkConversation {
                    id: c["id"].as_str().unwrap_or_default().into(),
                    name: c["name"].as_str().unwrap_or_default().into(),
                    snippet: c["snippet"].as_str().unwrap_or_default().into(),
                    time: c["time"].as_i64().unwrap_or(0),
                    unread: c["unread"]
                        .as_bool()
                        .map_or(c["unread"].as_u64().unwrap_or(0) as u32, |b| b as u32),
                    rcs: c["rcs"] == true,
                })
                .collect();
            l.selected = selected_id.and_then(|id| l.conversations.iter().position(|c| c.id == id));
        }
        "texts.messages" | "texts.older" => {
            let msgs: Vec<LinkMessage> = v["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(parse_message)
                .collect();
            l.more = v["more"] == true;
            l.cursor = v["cursor"]
                .as_str()
                .map(str::to_string)
                .or_else(|| v["cursor"].as_i64().map(|c| c.to_string()));
            if what == "texts.older" {
                l.loading_older = false;
                let added = merge_older(&mut l.messages, msgs.clone());
                // Keep the view where it was: the new rows are above.
                l.scroll += added;
            } else {
                let mut msgs = msgs.clone();
                msgs.sort_by_key(|m| m.time);
                l.messages = msgs;
                l.scroll = 0;
            }
            load_images(app, &msgs);
        }
        "texts.pair" => {
            if v["ok"] != true {
                l.texts_pairing = false;
                l.status = format!(
                    "texts pairing failed: {}",
                    v["error"].as_str().unwrap_or("?")
                );
            }
        }
        "texts.send" => {
            l.status = if v["status"] == "SUCCESS" || v["ok"] == true {
                "sent".into()
            } else {
                format!("not sent: {}", v["status"])
            };
        }
        "find.ring" => {}
        "clip" => l.status = "clipboard sent to the phone".into(),
        "clip.auto" | "notif.dismiss" => {}
        "notif.action" => l.status = "sent to the phone".into(),
        "file" => l.status = "sending the file…".into(),
        _ => {}
    }
}

/// A click on a PHONE panel control.
pub fn click(app: &mut App, platform: &mut Platform<AppEvent>, a: LinkAction) {
    match a {
        LinkAction::Pair => job(app, "pair.start", json!({"cmd": "pair.start"})),
        LinkAction::ConfirmPair => job(app, "pair.confirm", json!({"cmd": "pair.confirm"})),
        LinkAction::CancelPair => {
            job(app, "pair.cancel", json!({"cmd": "pair.cancel"}));
            app.state.link.pairing_uri = None;
            app.state.link.sas = None;
        }
        LinkAction::Ring => {
            let on = !app.state.link.ringing;
            app.state.link.ringing = on;
            job(
                app,
                "find.ring",
                json!({"cmd": "send", "t": "find.ring", "b": {"on": on}}),
            );
        }
        LinkAction::SendClipboard => match clipboard_text() {
            Ok(text) => job(
                app,
                "clip",
                json!({"cmd": "send", "t": "clip.set", "b": {"text": text, "time": now_ms()}}),
            ),
            Err(e) => app.state.link.status = e,
        },
        LinkAction::Unpair => job(app, "unpair", json!({"cmd": "unpair"})),
        LinkAction::Conversation(i) => {
            app.state.link.selected = Some(i);
            app.state.link.messages.clear();
            app.state.link.scroll = 0;
            app.state.link.more = false;
            app.state.link.cursor = None;
            app.state.link.loading_older = false;
            if let Some(c) = app.state.link.conversations.get(i) {
                job(
                    app,
                    "texts.messages",
                    json!({"cmd": "texts.messages", "conversation": c.id, "limit": 40}),
                );
            }
        }
        LinkAction::Back => {
            app.state.link.selected = None;
            app.state.focus = PanelFocus::Terminal;
        }
        LinkAction::Input => {
            app.state.focus = PanelFocus::Link;
            app.focus_canvas(platform);
        }
        LinkAction::Send => send_reply(app),
        LinkAction::Area | LinkAction::Thread => {}
        LinkAction::PairTexts => pair_texts(app),
        LinkAction::Older => older(app),
        LinkAction::OpenAttachment(mi, ai) => {
            if let Some(p) = app
                .state
                .link
                .messages
                .get(mi)
                .and_then(|m| m.attachments.get(ai))
                .and_then(|a| a.path.clone())
            {
                ui::filesystem::open_external(std::path::Path::new(&p));
            }
        }
        LinkAction::NotifDismiss(i) => {
            if i < app.state.link.notifications.len() {
                let n = app.state.link.notifications.remove(i);
                if app.state.link.notif_reply.as_deref() == Some(n.key.as_str()) {
                    app.state.link.notif_reply = None;
                }
                job(
                    app,
                    "notif.dismiss",
                    json!({"cmd": "send", "t": "notif.dismiss", "b": {"key": n.key}}),
                );
            }
        }
        LinkAction::NotifAction(i, j) => {
            let Some(n) = app.state.link.notifications.get(i).cloned() else {
                return;
            };
            let Some(a) = n.actions.get(j) else {
                return;
            };
            if a.input {
                app.state.link.notif_reply = Some(n.key.clone());
                app.state.focus = PanelFocus::Link;
                app.focus_canvas(platform);
            } else {
                job(
                    app,
                    "notif.action",
                    json!({"cmd": "send", "t": "notif.action", "b": {"key": n.key, "action": a.id, "text": null}}),
                );
            }
        }
        LinkAction::CancelReply => app.state.link.notif_reply = None,
        LinkAction::BluetoothOn => {
            app.system.send(system::SysRequest::BluetoothPower(true));
            app.state.status.bluetooth_on = true;
            app.state.link.bt_adapter = Some(true);
        }
        LinkAction::KdeOff => {
            app.state.link.kde_prompt = false;
            app.config.link.kdeconnect = "off".into();
            app.commit_config(platform, false);
            match disable_kdeconnect(&user_autostart_dir()) {
                Ok(()) => {
                    let _ = std::process::Command::new("pkill")
                        .args(["-x", "kdeconnectd"])
                        .status();
                    app.state.link.status = "KDE Connect turned off".into();
                }
                Err(e) => app.state.link.status = format!("KDE Connect: {e}"),
            }
        }
        LinkAction::KdeKeep => {
            app.state.link.kde_prompt = false;
            app.config.link.kdeconnect = "keep".into();
            app.commit_config(platform, false);
        }
    }
    app.mark_canvas_dirty();
    app.mark_overlay_dirty();
}

/// The Google sign-in window (`edex-link-signin`): where it is installed.
fn signin_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("EDEX_LINK_SIGNIN") {
        return Some(p.into());
    }
    let home = std::env::var("HOME").unwrap_or_default();
    [
        "/usr/lib/edex-de/edex-link-signin".to_string(),
        format!("{home}/.local/share/edex-link/bin/edex-link-signin"),
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.exists())
}

/// Sign in to Google in the small window, then let the daemon pair Google Messages with that
/// session (the emoji to tap arrives as `texts.emoji`). The cookies go straight from the window
/// to the daemon; eDEX never stores them.
fn pair_texts(app: &mut App) {
    let Some(bin) = signin_path() else {
        app.state.link.status =
            "the Google sign-in window isn't installed (edex-link-signin)".into();
        return;
    };
    app.state.link.texts_pairing = true;
    app.state.link.texts_emoji = None;
    let tx = app.tx.clone();
    std::thread::spawn(move || {
        let out = std::process::Command::new(&bin)
            .stdin(std::process::Stdio::null())
            .output();
        let answer = match out {
            Ok(o) if o.status.success() => match serde_json::from_slice::<Value>(&o.stdout) {
                Ok(r) => request(&json!({"cmd": "texts.pair_google", "cookies": r["cookies"], "botguard": r["botguard"]}))
                    .unwrap_or_else(|e| json!({"ok": false, "error": e})),
                Err(e) => json!({"ok": false, "error": format!("sign-in result: {e}")}),
            },
            Ok(o) if o.status.code() == Some(1) => json!({"ok": false, "error": "sign-in cancelled"}),
            Ok(o) => json!({"ok": false, "error": String::from_utf8_lossy(&o.stderr).trim().to_string()}),
            Err(e) => json!({"ok": false, "error": e.to_string()}),
        };
        send_app(&tx, LinkEvent::Reply("texts.pair", answer));
    });
}

/// Two events about the same message (by id, or by the temporary id of our own sends).
fn same_message(a: &LinkMessage, b: &LinkMessage) -> bool {
    (!a.id.is_empty() && a.id == b.id) || (!a.tmp_id.is_empty() && a.tmp_id == b.tmp_id)
}

fn send_reply(app: &mut App) {
    let l = &mut app.state.link;
    let text = l.input.trim().to_string();
    // Replying to a phone notification (its RemoteInput action).
    if let Some(key) = l.notif_reply.clone() {
        let action = l
            .notifications
            .iter()
            .find(|n| n.key == key)
            .and_then(|n| n.actions.iter().find(|a| a.input))
            .map(|a| a.id.clone());
        if text.is_empty() {
            return;
        }
        l.notif_reply = None;
        l.input.clear();
        l.caret = 0;
        if let Some(action) = action {
            job(
                app,
                "notif.action",
                json!({"cmd": "send", "t": "notif.action", "b": {"key": key, "action": action, "text": text}}),
            );
        }
        return;
    }
    let Some(conv) = l
        .selected
        .and_then(|i| l.conversations.get(i))
        .map(|c| c.id.clone())
    else {
        return;
    };
    if text.is_empty() {
        return;
    }
    l.input.clear();
    l.caret = 0;
    l.status = "sending…".into();
    job(
        app,
        "texts.send",
        json!({"cmd": "texts.send", "conversation": conv, "text": text}),
    );
}

/// Keys while the reply box has focus.
pub fn key(app: &mut App, platform: &mut Platform<AppEvent>, key: &platform::KeyInput) {
    use xkbcommon::xkb::keysyms as ks;
    if key.keysym == ks::KEY_Escape {
        app.state.focus = PanelFocus::Terminal;
        app.mark_canvas_dirty();
        return;
    }
    if matches!(key.keysym, ks::KEY_Return | ks::KEY_KP_Enter) && !key.modifiers.shift {
        send_reply(app);
        app.mark_canvas_dirty();
        return;
    }
    let l = &mut app.state.link;
    let mut cur = crate::textedit::Cursor {
        caret: l.caret,
        anchor: None,
    };
    let _ = crate::textedit::key(&mut l.input, &mut cur, key);
    l.caret = cur.caret;
    let _ = platform;
    app.mark_canvas_dirty();
}

/// Text pasted while the reply box has focus.
pub fn paste(app: &mut App, text: &str) {
    let l = &mut app.state.link;
    let mut cur = crate::textedit::Cursor {
        caret: l.caret,
        anchor: None,
    };
    crate::textedit::insert(&mut l.input, &mut cur, text);
    l.caret = cur.caret;
    app.mark_canvas_dirty();
}

/// Files dropped on the PHONE panel go to the phone.
pub fn send_files(app: &mut App, paths: &[PathBuf]) {
    for p in paths {
        info!(path = %p.display(), "link: sending a file to the phone");
        job(app, "file", json!({"cmd": "file.send", "path": p}));
    }
}

/// One message from the daemon (texts.message / texts.messages items).
fn parse_message(m: &Value) -> LinkMessage {
    LinkMessage {
        id: m["id"].as_str().unwrap_or_default().into(),
        tmp_id: m["tmp_id"].as_str().unwrap_or_default().into(),
        text: m["text"].as_str().unwrap_or_default().into(),
        from_me: m["from_me"] == true,
        time: m["time"].as_i64().unwrap_or(0),
        attachments: m["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| LinkAttachment {
                name: a["name"].as_str().unwrap_or_default().into(),
                mime: a["mime"].as_str().unwrap_or_default().into(),
                size: a["size"].as_u64().unwrap_or(0),
                path: a["path"]
                    .as_str()
                    .filter(|p| !p.is_empty())
                    .map(str::to_string),
            })
            .collect(),
    }
}

fn parse_notif(b: &Value) -> LinkNotif {
    LinkNotif {
        key: b["key"].as_str().unwrap_or_default().into(),
        pkg: b["pkg"].as_str().unwrap_or_default().into(),
        app: b["app"].as_str().unwrap_or_default().into(),
        title: b["title"].as_str().unwrap_or_default().into(),
        text: b["text"].as_str().unwrap_or_default().into(),
        time: b["time"].as_i64().unwrap_or(0),
        actions: b["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|a| LinkNotifAction {
                id: a["id"].as_str().unwrap_or_default().into(),
                title: a["title"].as_str().unwrap_or_default().into(),
                input: a["input"] == true,
            })
            .collect(),
    }
}

/// Decode the image attachments (by their local copies) into `ShellState::icons`.
fn load_images(app: &mut App, msgs: &[LinkMessage]) {
    for a in msgs.iter().flat_map(|m| &m.attachments) {
        if let (Some(key), Some(path)) = (a.image_key(), &a.path) {
            app.icons.request(
                &key,
                crate::icons::IconSource::File(PathBuf::from(path)),
                720,
            );
        }
    }
}

/// Put older messages in front, skipping ones already held; returns how many were added.
fn merge_older(have: &mut Vec<LinkMessage>, mut older: Vec<LinkMessage>) -> usize {
    older.retain(|m| !have.iter().any(|h| same_message(h, m)));
    older.sort_by_key(|m| m.time);
    let n = older.len();
    older.append(have);
    *have = older;
    n
}

/// Ask for the messages before the oldest one shown.
fn older(app: &mut App) {
    let l = &mut app.state.link;
    if l.loading_older || !l.more {
        return;
    }
    let Some(conv) = l
        .selected
        .and_then(|i| l.conversations.get(i))
        .map(|c| c.id.clone())
    else {
        return;
    };
    l.loading_older = true;
    let before = l.messages.first().map(|m| m.time);
    let cursor = l.cursor.clone();
    job(
        app,
        "texts.older",
        json!({"cmd": "texts.messages", "conversation": conv, "limit": 40, "cursor": cursor, "before": before}),
    );
}

/// The wheel over the thread: back through the messages; near the top, ask for older ones.
pub fn scroll(app: &mut App, lines: i32) {
    let l = &mut app.state.link;
    if l.selected.is_none() {
        return;
    }
    let max = l.messages.len().saturating_sub(1);
    // Wheel up (negative) goes back in time.
    l.scroll = (l.scroll as i64 - lines as i64).clamp(0, max as i64) as usize;
    if l.scroll + 3 >= l.messages.len() && l.more {
        older(app);
    }
    app.mark_canvas_dirty();
    app.mark_overlay_dirty();
}

/// A transfer ended (sent, received, failed): drop it from the list.
fn end_transfer(app: &mut App, v: &Value) {
    let id = v["xfer_id"].as_str().unwrap_or_default();
    let list = &mut app.state.link.transfers;
    if id.is_empty() {
        // Old daemons don't name the transfer: the oldest one ended.
        if !list.is_empty() {
            list.remove(0);
        }
    } else {
        list.retain(|t| t.id != id);
    }
}

/// The battery crossed into "low" (≤ 15 %, not charging).
fn battery_went_low(before: Option<(u8, bool)>, now: Option<(u8, bool)>) -> bool {
    let low = |b: Option<(u8, bool)>| b.is_some_and(|(lv, c)| lv <= 15 && !c);
    low(now) && !low(before)
}

fn clipboard_text() -> Result<String, String> {
    let out = std::process::Command::new("wl-paste")
        .args(["--no-newline", "--type", "text"])
        .output()
        .map_err(|e| e.to_string())?;
    if out.status.success() && !out.stdout.is_empty() {
        Ok(String::from_utf8_lossy(&out.stdout).to_string())
    } else {
        warn!("link: the clipboard has no text");
        Err("the clipboard has no text".into())
    }
}

fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn status_updates_are_one_message() {
        let m = |id: &str, tmp: &str| LinkMessage {
            id: id.into(),
            tmp_id: tmp.into(),
            text: "hi".into(),
            from_me: true,
            time: 1,
            attachments: vec![],
        };
        assert!(same_message(&m("1", ""), &m("1", "")));
        assert!(same_message(&m("tmp_5", "tmp_5"), &m("9", "tmp_5")));
        assert!(!same_message(&m("1", ""), &m("2", "")));
        assert!(!same_message(&m("", ""), &m("", "")));
    }

    fn msg(id: &str, time: i64) -> LinkMessage {
        LinkMessage {
            id: id.into(),
            time,
            ..Default::default()
        }
    }

    #[test]
    fn older_messages_go_in_front_once() {
        let mut have = vec![msg("3", 30), msg("4", 40)];
        let added = merge_older(&mut have, vec![msg("2", 20), msg("3", 30), msg("1", 10)]);
        assert_eq!(added, 2);
        let ids: Vec<&str> = have.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(ids, ["1", "2", "3", "4"]);
    }

    #[test]
    fn messages_with_attachments_parse() {
        let m = parse_message(&json!({"id": "9", "text": "look", "from_me": false, "time": 5,
            "attachments": [{"name": "cat.jpg", "mime": "image/jpeg", "size": 1200, "path": "/tmp/cat.jpg"},
                            {"name": "doc.pdf", "mime": "application/pdf", "size": 9, "path": null}]}));
        assert_eq!(m.attachments.len(), 2);
        assert!(m.attachments[0].is_image());
        assert_eq!(m.attachments[0].image_key().as_deref(), Some("link-att:/tmp/cat.jpg"));
        assert_eq!(m.attachments[1].path, None);
        assert_eq!(m.attachments[1].image_key(), None);
    }

    #[test]
    fn low_battery_only_on_the_way_down() {
        assert!(battery_went_low(Some((16, false)), Some((15, false))));
        assert!(battery_went_low(None, Some((10, false))));
        assert!(!battery_went_low(Some((14, false)), Some((13, false))));
        assert!(!battery_went_low(Some((16, false)), Some((15, true))));
        assert!(!battery_went_low(Some((40, false)), Some((39, false))));
    }

    #[test]
    fn kdeconnect_detection() {
        let dir = tempfile::tempdir().unwrap();
        let sys = dir.path().join("xdg/autostart");
        let user = dir.path().join("config/autostart");
        std::fs::create_dir_all(&sys).unwrap();
        let dirs = vec![sys.clone()];
        // Not installed.
        assert!(!kdeconnect_autostarts(&dirs, &user));
        // The system entry: it autostarts.
        std::fs::write(
            sys.join(KDE_AUTOSTART),
            "[Desktop Entry]\nType=Application\nExec=/usr/bin/kdeconnectd\n",
        )
        .unwrap();
        assert!(kdeconnect_autostarts(&dirs, &user));
        // "Turn off": the user override hides it.
        disable_kdeconnect(&user).unwrap();
        assert!(!kdeconnect_autostarts(&dirs, &user));
        let text = std::fs::read_to_string(user.join(KDE_AUTOSTART)).unwrap();
        assert!(text.contains("Hidden=true"));
        // A user copy without Hidden still autostarts.
        std::fs::write(user.join(KDE_AUTOSTART), "[Desktop Entry]\nType=Application\n").unwrap();
        assert!(kdeconnect_autostarts(&dirs, &user));
    }
}
