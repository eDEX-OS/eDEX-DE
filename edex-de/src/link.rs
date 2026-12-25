//! eDEX Link in the shell: talks to `edex-linkd` over its control socket (JSON lines) and drives
//! the PHONE panel. A thread follows the daemon's event stream (reconnecting while the daemon is
//! down); one-shot commands run on a worker thread. Phone notifications (with their icon,
//! buttons and inline reply), incoming texts, calls, "find my laptop" and a low phone battery
//! become eDEX toasts whose buttons answer the phone; phone media sessions join the MEDIA panel;
//! the laptop's players, clipboard and battery go to the phone. The decisions themselves live in
//! [`crate::link_logic`].

use std::collections::HashMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::UnixStream;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use calloop::channel;
use serde_json::{json, Value};
use tracing::{info, warn};

use platform::Platform;
use ui::hit::LinkAction;
use ui::state::{LinkCall, LinkConversation, LinkDevice, LinkMessage, LinkTransfer, PanelFocus};

use crate::link_logic::{self as logic, Act, LinkToast, ToastKind};
use crate::{app::App, events::AppEvent};

#[derive(Debug)]
pub enum LinkEvent {
    /// The event stream (re)connected or dropped.
    Daemon(bool),
    /// One event from the daemon.
    Event(Value),
    /// The answer to a command: (what it was for, the answer).
    Reply(&'static str, Value),
    /// The Wayland clipboard changed to this text (`true`: the first reading at start).
    Clip(String, bool),
}

pub fn socket() -> PathBuf {
    if let Ok(p) = std::env::var("EDEX_LINK_SOCKET") {
        return p.into();
    }
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(runtime).join("edex-link.sock")
}

type Job = (&'static str, Value);

/// An inline reply being typed in a toast.
#[derive(Debug, Clone)]
pub struct Reply {
    toast: u32,
    /// The button (index into the toast's acts) that opened it.
    act: usize,
    input: String,
    caret: usize,
}

#[derive(Default)]
pub struct Link {
    jobs: Option<mpsc::Sender<Job>>,
    /// Toasts shown for the phone, by notification id.
    toasts: HashMap<u32, LinkToast>,
    /// Toast ids by what they are about (`n:<key>`, `t:<conversation>`, `call`, `find`).
    ids: HashMap<String, u32>,
    next_id: u32,
    reply: Option<Reply>,
    battery: logic::LowBattery,
    clip: logic::ClipEcho,
    clip_watching: bool,
    call_media: logic::CallMedia,
    /// When the phone's `media.state` arrived (positions extrapolate from it).
    phone_media_at: Option<Instant>,
    /// Laptop players changed since the last `media.state` to the phone.
    laptop_media_dirty: bool,
    laptop_media_sig: Option<u64>,
    /// The last `status.laptop` sent.
    laptop_status: Option<(Option<u8>, Option<bool>, bool)>,
}

/// The reply being typed in toast `id`, for the toast view.
pub fn reply_for(link: &Link, id: u32) -> Option<(String, usize)> {
    link.reply
        .as_ref()
        .filter(|r| r.toast == id)
        .map(|r| (r.input.clone(), r.caret))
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

/// Start following the daemon (once).
pub fn start(app: &mut App) {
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

/// A plain toast (no buttons).
fn notify(app: &mut App, platform: &mut Platform<AppEvent>, source: &str, title: &str, body: &str) {
    let id = 0x7d00_0000 + (app.store.history.len() as u32 % 0x00ff_ffff);
    push_toast(
        app,
        platform,
        id,
        source,
        title,
        body,
        String::new(),
        Vec::new(),
        None,
    );
}

#[allow(clippy::too_many_arguments)]
fn push_toast(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    id: u32,
    source: &str,
    title: &str,
    body: &str,
    icon: String,
    actions: Vec<(String, String)>,
    timeout_ms: Option<u32>,
) {
    app.store.push(notifications::Notification {
        id,
        app: source.into(),
        icon,
        summary: title.into(),
        body: body.chars().take(400).collect(),
        actions,
        urgency: notifications::Urgency::Normal,
        timeout_ms,
        progress: None,
        transient: false,
        desktop_entry: None,
        created: Instant::now(),
        wall_time: 0,
    });
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

/// Show (or replace) the Link toast about `what`; returns its id.
#[allow(clippy::too_many_arguments)]
fn link_toast(
    app: &mut App,
    platform: &mut Platform<AppEvent>,
    what: &str,
    toast: LinkToast,
    source: &str,
    title: &str,
    body: &str,
    icon: String,
    timeout_ms: Option<u32>,
) -> u32 {
    let id = match app.link.ids.get(what) {
        Some(id) => *id,
        None => {
            app.link.next_id = app.link.next_id.wrapping_add(1) % 0x00ff_ffff;
            let id = 0x7c00_0000 + app.link.next_id;
            app.link.ids.insert(what.to_string(), id);
            id
        }
    };
    // An update while a reply is being typed keeps the reply box open.
    let actions = if app.link.reply.as_ref().is_some_and(|r| r.toast == id) {
        reply_actions()
    } else {
        toast.action_keys()
    };
    let timeout = if app.link.reply.as_ref().is_some_and(|r| r.toast == id) {
        Some(0)
    } else {
        timeout_ms
    };
    app.link.toasts.insert(id, toast);
    push_toast(
        app, platform, id, source, title, body, icon, actions, timeout,
    );
    id
}

fn reply_actions() -> Vec<(String, String)> {
    vec![
        ("link:send".to_string(), "Send".to_string()),
        ("link:cancel".to_string(), "Cancel".to_string()),
    ]
}

/// Close the Link toast about `what` (the phone says it is over).
fn close_toast(app: &mut App, platform: &mut Platform<AppEvent>, what: &str) {
    if let Some(id) = app.link.ids.remove(what) {
        app.link.toasts.remove(&id);
        if app.link.reply.as_ref().is_some_and(|r| r.toast == id) {
            end_reply(app, platform);
        }
        if app.store.dismiss(id) {
            crate::status::sync_toasts(app);
            app.sync_toast_surface(platform);
        }
    }
}

/// A toast went away here: `by_user` when it was dismissed (not expired). A dismissed mirrored
/// notification is dismissed on the phone too.
pub fn toast_closed(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, by_user: bool) {
    let Some(toast) = app.link.toasts.remove(&id) else {
        return;
    };
    app.link.ids.retain(|_, v| *v != id);
    if app.link.reply.as_ref().is_some_and(|r| r.toast == id) {
        end_reply(app, platform);
    }
    if by_user {
        if let Some(req) = logic::dismiss_request(&toast.kind) {
            match &toast.kind {
                ToastKind::Notif(key) => app.state.link.notifs.retain(|n| &n.key != key),
                ToastKind::Find => app.state.link.laptop_ringing = false,
                _ => {}
            }
            job(app, "notif.dismiss", req);
        }
    }
}

/// A toast button with a `link:` key was clicked.
pub fn toast_action(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, key: &str) {
    let rest = key.strip_prefix("link:").unwrap_or_default();
    match rest {
        "send" => send_toast_reply(app, platform),
        "cancel" => {
            // Back to the toast's own buttons.
            end_reply(app, platform);
            if let (Some(t), Some(n)) = (
                app.link.toasts.get(&id),
                app.store.active.iter_mut().find(|n| n.id == id),
            ) {
                n.actions = t.action_keys();
            }
        }
        idx => {
            let Some(toast) = app.link.toasts.get(&id).cloned() else {
                return;
            };
            let Some((act, _)) = idx.parse::<usize>().ok().and_then(|i| toast.acts.get(i)) else {
                return;
            };
            if act.needs_input() {
                start_reply(app, platform, id, idx.parse().unwrap_or(0));
            } else {
                if let Some(req) = logic::act_request(&toast.kind, act, None) {
                    job(app, "toast.action", req);
                }
                if matches!(act, Act::FindStop) {
                    app.state.link.laptop_ringing = false;
                }
                app.link.toasts.remove(&id);
                app.link.ids.retain(|_, v| *v != id);
                app.store.dismiss(id);
            }
        }
    }
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

fn start_reply(app: &mut App, platform: &mut Platform<AppEvent>, id: u32, act: usize) {
    app.link.reply = Some(Reply {
        toast: id,
        act,
        input: String::new(),
        caret: 0,
    });
    if let Some(n) = app.store.active.iter_mut().find(|n| n.id == id) {
        n.actions = reply_actions();
        n.timeout_ms = Some(0);
    }
    toast_keyboard(app, platform, true);
}

fn end_reply(app: &mut App, platform: &mut Platform<AppEvent>) {
    if app.link.reply.take().is_some() {
        toast_keyboard(app, platform, false);
    }
}

/// The toast surface takes the keyboard while a reply is typed in it.
fn toast_keyboard(app: &mut App, platform: &mut Platform<AppEvent>, on: bool) {
    let mode = if on {
        platform::KeyboardInteractivity::Exclusive
    } else {
        platform::KeyboardInteractivity::None
    };
    for id in app.outputs.iter().filter_map(|o| o.toast) {
        platform.set_keyboard_interactivity(id, mode);
    }
}

/// Whether keys go to a toast's reply box.
pub fn replying(app: &App) -> bool {
    app.link.reply.is_some()
}

fn send_toast_reply(app: &mut App, platform: &mut Platform<AppEvent>) {
    let Some(r) = app.link.reply.clone() else {
        return;
    };
    let Some(toast) = app.link.toasts.get(&r.toast).cloned() else {
        end_reply(app, platform);
        return;
    };
    let Some((act, _)) = toast.acts.get(r.act) else {
        end_reply(app, platform);
        return;
    };
    if r.input.trim().is_empty() {
        return;
    }
    if let Some(req) = logic::act_request(&toast.kind, act, Some(r.input.trim())) {
        info!(
            chars = r.input.chars().count(),
            "link: inline reply from a toast"
        );
        job(app, "toast.reply", req);
    }
    end_reply(app, platform);
    app.link.toasts.remove(&r.toast);
    app.link.ids.retain(|_, v| *v != r.toast);
    app.store.dismiss(r.toast);
    app.state.link.status = "reply sent".into();
}

/// Keys while a toast's reply box is open.
pub fn reply_key(app: &mut App, platform: &mut Platform<AppEvent>, key: &platform::KeyInput) {
    use xkbcommon::xkb::keysyms as ks;
    if key.keysym == ks::KEY_Escape {
        let id = app.link.reply.as_ref().map(|r| r.toast).unwrap_or(0);
        toast_action(app, platform, id, "link:cancel");
        return;
    }
    if matches!(key.keysym, ks::KEY_Return | ks::KEY_KP_Enter) && !key.modifiers.shift {
        send_toast_reply(app, platform);
    } else if let Some(r) = app.link.reply.as_mut() {
        let mut cur = crate::textedit::Cursor {
            caret: r.caret,
            anchor: None,
        };
        let out = crate::textedit::key(&mut r.input, &mut cur, key);
        r.caret = cur.caret;
        if matches!(out, crate::textedit::Outcome::Paste) {
            platform.request_paste();
        }
    }
    crate::status::sync_toasts(app);
    app.sync_toast_surface(platform);
}

/// Text pasted while a toast's reply box is open.
pub fn reply_paste(app: &mut App, text: &str) {
    if let Some(r) = app.link.reply.as_mut() {
        let mut cur = crate::textedit::Cursor {
            caret: r.caret,
            anchor: None,
        };
        crate::textedit::insert(&mut r.input, &mut cur, text);
        r.caret = cur.caret;
    }
    crate::status::sync_toasts(app);
}

/// Decode a notification's base64 PNG icon into the icon cache; returns its key.
fn load_icon(app: &mut App, pkg: &str, b64: Option<&str>) -> String {
    use base64::Engine;
    let Some(data) = b64
        .filter(|s| !s.is_empty())
        .and_then(|s| base64::engine::general_purpose::STANDARD.decode(s).ok())
    else {
        return String::new();
    };
    match raster::decode(&data, raster::Limit::Within(64, 64)) {
        Ok(img) => {
            let key = format!("link-icon:{pkg}");
            app.state.icons.insert(key.clone(), Arc::new(img));
            key
        }
        Err(e) => {
            warn!("link: notification icon of {pkg}: {e:#}");
            String::new()
        }
    }
}

pub fn on_event(app: &mut App, platform: &mut Platform<AppEvent>, ev: LinkEvent) {
    let l = &mut app.state.link;
    match ev {
        LinkEvent::Daemon(up) => {
            l.daemon = up;
            if up {
                refresh(app);
                watch_clipboard(app);
            } else {
                l.link = None;
            }
        }
        LinkEvent::Event(v) => on_daemon_event(app, platform, v),
        LinkEvent::Reply(what, v) => on_reply(app, what, v),
        LinkEvent::Clip(text, first) => on_clipboard(app, &text, first),
    }
    app.mark_canvas_dirty();
    app.mark_overlay_dirty();
}

fn on_daemon_event(app: &mut App, platform: &mut Platform<AppEvent>, v: Value) {
    let ev = v["event"].as_str().unwrap_or_default();
    match ev {
        "link" => {
            let was = app.state.link.link.is_some();
            app.state.link.link = v["link"]
                .as_str()
                .map(str::to_string)
                .filter(|_| v["state"] == "connected");
            if !was && app.state.link.link.is_some() {
                // A fresh connection: the phone gets the laptop's state again.
                app.link.laptop_media_sig = None;
                app.link.laptop_media_dirty = true;
                app.link.laptop_status = None;
            }
            refresh(app);
        }
        "pair.open" => app.state.link.pairing_uri = v["uri"].as_str().map(str::to_string),
        "pair.sas" => app.state.link.sas = v["sas"].as_str().map(str::to_string),
        "paired" | "pair.closed" | "unpaired" => {
            app.state.link.pairing_uri = None;
            app.state.link.sas = None;
            refresh(app);
        }
        "phone" => {
            let t = v["t"].as_str().unwrap_or_default().to_string();
            on_phone(app, platform, &t, &v["b"]);
        }
        "file.incoming" | "file.receiving" | "file.sending" | "file.progress" => {
            let incoming = ev == "file.incoming" || ev == "file.receiving";
            let done = v["received"].as_u64().or(v["offset"].as_u64()).unwrap_or(0);
            let tr = transfer(app, &v, incoming);
            tr.done = done;
            tr.state = "active".into();
            if let Some(n) = v["name"].as_str() {
                tr.name = n.to_string();
            }
            if let Some(size) = v["size"].as_u64() {
                tr.size = size;
            }
        }
        "file.received" => {
            let path = v["path"].as_str().unwrap_or_default().to_string();
            let tr = transfer(app, &v, true);
            tr.state = "done".into();
            tr.size = v["size"].as_u64().unwrap_or(tr.size);
            tr.done = tr.size;
            tr.path = Some(path.clone());
            if tr.name.is_empty() {
                tr.name = path.rsplit('/').next().unwrap_or(&path).to_string();
            }
            app.state.link.status =
                format!("received {}", path.rsplit('/').next().unwrap_or(&path));
            notify(app, platform, "eDEX Link", "File from the phone", &path);
        }
        "file.sent" => {
            let tr = transfer(app, &v, false);
            tr.state = "done".into();
            tr.done = tr.size;
            app.state.link.status = "file sent to the phone".into();
        }
        "file.failed" | "file.rejected" | "file.cancelled" => {
            let state = ev.trim_start_matches("file.").to_string();
            transfer(app, &v, false).state = state;
            if ev != "file.cancelled" {
                app.state.link.status = "the file transfer failed".into()
            }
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
            let msg = LinkMessage {
                id: m["id"].as_str().unwrap_or_default().into(),
                tmp_id: m["tmp_id"].as_str().unwrap_or_default().into(),
                text: text.clone(),
                from_me,
                time: m["time"].as_i64().unwrap_or(0),
            };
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
                link_toast(
                    app,
                    platform,
                    &format!("t:{conv}"),
                    logic::text_toast(&conv),
                    "Messages",
                    &name,
                    &text,
                    String::new(),
                    Some(15_000),
                );
            }
            conversations(app);
        }
        _ => {}
    }
}

/// A feature message from the phone (`{"event":"phone","t":…,"b":…}`).
fn on_phone(app: &mut App, platform: &mut Platform<AppEvent>, t: &str, b: &Value) {
    match t {
        "status.battery" => {
            let Some(level) = b["level"].as_u64().map(|l| l.min(100) as u8) else {
                return;
            };
            let charging = b["charging"] == true;
            app.state.link.battery = Some((level, charging));
            if app.link.battery.update(level, charging) {
                let name = app
                    .state
                    .link
                    .paired
                    .clone()
                    .unwrap_or_else(|| "Phone".into());
                link_toast(
                    app,
                    platform,
                    "battery",
                    LinkToast {
                        kind: ToastKind::Battery,
                        acts: Vec::new(),
                    },
                    "eDEX Link",
                    &format!("{name}: battery low"),
                    &format!("{level}% left. Plug the phone in."),
                    String::new(),
                    Some(10_000),
                );
            }
        }
        "status.device" => {
            app.state.link.device = Some(LinkDevice {
                network: b["network"].as_str().unwrap_or("none").into(),
                signal: b["signal"].as_u64().unwrap_or(0).min(4) as u8,
                carrier: b["carrier"].as_str().unwrap_or_default().into(),
                dnd: b["dnd"] == true,
                ringer: b["ringer"].as_str().unwrap_or("normal").into(),
            });
        }
        "notif.posted" => {
            let Some(mut n) = logic::parse_notif(b) else {
                return;
            };
            if !logic::mirrors(
                b,
                &app.config.link.notif_blocked_apps,
                app.state.link.texts_paired,
            ) {
                return;
            }
            let icon = load_icon(app, &n.pkg, b["icon"].as_str());
            n.icon = (!icon.is_empty()).then(|| icon.clone());
            let toast = logic::notif_toast(&n);
            // Buttons need time to be reached; plain ones expire like any notification.
            let timeout = (!toast.acts.is_empty()).then_some(15_000);
            let (key, app_name, title, text) = (
                n.key.clone(),
                n.app.clone(),
                n.title.clone(),
                n.text.clone(),
            );
            logic::upsert_notif(&mut app.state.link.notifs, n);
            link_toast(
                app,
                platform,
                &format!("n:{key}"),
                toast,
                &app_name,
                &title,
                &text,
                icon,
                timeout,
            );
        }
        "notif.removed" => {
            let key = b["key"].as_str().unwrap_or_default().to_string();
            app.state.link.notifs.retain(|n| n.key != key);
            close_toast(app, platform, &format!("n:{key}"));
        }
        "call.state" => on_call(app, platform, b),
        "find.ring" => {
            // The daemon plays the sound; this toast stops it.
            let on = b["on"] == true;
            app.state.link.laptop_ringing = on;
            if on {
                app.state.link.status = "the phone is looking for this laptop".into();
                link_toast(
                    app,
                    platform,
                    "find",
                    logic::find_toast(),
                    "eDEX Link",
                    "Your phone is looking for this laptop",
                    "Ringing for up to 30 seconds.",
                    String::new(),
                    Some(30_000),
                );
            } else {
                close_toast(app, platform, "find");
            }
        }
        "find.state" => {
            let ringing = b["ringing"] == true;
            app.state.link.phone_ringing = ringing;
            app.state.link.ringing = ringing;
        }
        "clip.set" => {
            // The daemon put it on the clipboard already: it must not come back as a change.
            if let Some(text) = b["text"].as_str() {
                app.link.clip.set_by_phone(text);
            }
        }
        "media.state" => {
            app.state.link.media = logic::parse_media_state(b);
            app.link.phone_media_at = Some(Instant::now());
            crate::desktop::sync_media(app);
        }
        "media.control" => {
            let action = b["action"].as_str().unwrap_or_default();
            let Some(cmd) = logic::control_command(action, b["position_ms"].as_i64()) else {
                return;
            };
            let id = b["id"].as_str().filter(|s| !s.is_empty());
            // Only our own players (the ids we sent); anything else goes to the active one.
            let known = id.filter(|id| {
                app.desktop
                    .mpris
                    .as_ref()
                    .is_some_and(|m| m.players.iter().any(|p| p.bus_name == *id))
            });
            if let Some(bus) = &app.bus {
                bus.media(known, cmd);
            }
        }
        _ => {}
    }
}

fn on_call(app: &mut App, platform: &mut Platform<AppEvent>, b: &Value) {
    let state = b["state"].as_str().unwrap_or("idle");
    let name = b["name"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    let number = b["number"]
        .as_str()
        .filter(|s| !s.is_empty())
        .map(str::to_string);
    match state {
        "ringing" => {
            let who = name
                .clone()
                .or(number.clone())
                .unwrap_or_else(|| "Unknown caller".into());
            app.state.link.call = Some(LinkCall {
                state: "ringing".into(),
                name: name.clone(),
                number: number.clone(),
            });
            link_toast(
                app,
                platform,
                "call",
                logic::call_toast(),
                "Phone",
                &format!("Incoming call: {who}"),
                if name.is_some() {
                    number.as_deref().unwrap_or_default()
                } else {
                    ""
                },
                String::new(),
                Some(0),
            );
            if app.config.link.call_pause_media {
                let playing: Vec<String> = app
                    .desktop
                    .mpris
                    .as_ref()
                    .map(|m| {
                        m.players
                            .iter()
                            .filter(|p| p.status == desktop_bus::PlaybackStatus::Playing)
                            .map(|p| p.bus_name.clone())
                            .collect()
                    })
                    .unwrap_or_default();
                for p in app.link.call_media.ringing(&playing) {
                    info!(player = %p, "link: phone ringing, pausing laptop media");
                    if let Some(bus) = &app.bus {
                        bus.media(Some(&p), desktop_bus::MediaCommand::Pause);
                    }
                }
            }
        }
        "offhook" => {
            app.state.link.call = Some(LinkCall {
                state: "offhook".into(),
                name,
                number,
            });
            close_toast(app, platform, "call");
        }
        _ => {
            app.state.link.call = None;
            close_toast(app, platform, "call");
            let present: Vec<String> = app
                .desktop
                .mpris
                .as_ref()
                .map(|m| m.players.iter().map(|p| p.bus_name.clone()).collect())
                .unwrap_or_default();
            for p in app.link.call_media.idle(&present) {
                info!(player = %p, "link: call over, resuming laptop media");
                if let Some(bus) = &app.bus {
                    bus.media(Some(&p), desktop_bus::MediaCommand::Play);
                }
            }
        }
    }
}

/// The transfer with the event's `xfer_id` (created when new; at most 20 kept).
fn transfer<'a>(app: &'a mut App, v: &Value, incoming: bool) -> &'a mut LinkTransfer {
    let id = v["xfer_id"].as_str().unwrap_or_default().to_string();
    let list = &mut app.state.link.transfers;
    let i = match list.iter().position(|t| t.xfer_id == id) {
        Some(i) => i,
        None => {
            list.insert(
                0,
                LinkTransfer {
                    xfer_id: id,
                    incoming,
                    state: "active".into(),
                    ..Default::default()
                },
            );
            while list.len() > 20 {
                match list.iter().rposition(|t| t.state != "active") {
                    Some(old) => list.remove(old),
                    None => list.pop().expect("non-empty"),
                };
            }
            0
        }
    };
    &mut list[i]
}

/// The laptop's players changed (`media.state` to the phone on the next tick).
pub fn laptop_media_changed(app: &mut App) {
    app.link.laptop_media_dirty = true;
    // A player the user started again during a call is theirs to keep playing.
    if let Some(m) = &app.desktop.mpris {
        let resumed: Vec<String> = app
            .link
            .call_media
            .paused()
            .iter()
            .filter(|b| {
                m.players
                    .iter()
                    .any(|p| &p.bus_name == *b && p.status == desktop_bus::PlaybackStatus::Playing)
            })
            .cloned()
            .collect();
        for b in resumed {
            app.link.call_media.forget(&b);
        }
    }
}

/// Once a second: laptop media and status to the phone, when they changed (and it is connected).
pub fn tick(app: &mut App) {
    if app.state.link.link.is_none() || app.link.jobs.is_none() {
        return;
    }
    if app.link.laptop_media_dirty {
        app.link.laptop_media_dirty = false;
        let players = app
            .desktop
            .mpris
            .as_ref()
            .map(|m| m.players.clone())
            .unwrap_or_default();
        let sessions = logic::laptop_sessions(&players);
        let sampled: Vec<i64> = players
            .iter()
            .filter(|p| logic::has_media(p))
            .map(|p| p.position.as_millis() as i64)
            .collect();
        let sig = logic::media_signature(&sessions, &sampled);
        if app.link.laptop_media_sig != Some(sig) {
            app.link.laptop_media_sig = Some(sig);
            job(
                app,
                "media.state",
                json!({"cmd": "send", "t": "media.state", "b": logic::media_state_body(&sessions)}),
            );
        }
    }
    let locked = app.sysmon.process_running("hyprlock");
    let status = (
        app.state.status.battery_pct,
        app.state
            .status
            .battery_pct
            .map(|_| app.state.status.battery_charging),
        locked,
    );
    if app.link.laptop_status != Some(status) {
        app.link.laptop_status = Some(status);
        job(
            app,
            "status.laptop",
            json!({"cmd": "send", "t": "status.laptop",
                "b": {"battery": status.0, "charging": status.1, "locked": status.2}}),
        );
    }
}

/// The MEDIA panel's view when a phone session should show instead of the laptop's player.
pub fn phone_media_view(app: &App, laptop_playing: Option<bool>) -> Option<ui::state::MediaView> {
    let sessions = &app.state.link.media;
    let i = logic::phone_source(laptop_playing, sessions)?;
    let s = &sessions[i];
    let elapsed = app
        .link
        .phone_media_at
        .filter(|_| s.playing)
        .map(|t| t.elapsed().as_millis() as i64)
        .unwrap_or(0);
    let mut pos = s.position_ms + elapsed;
    if s.duration_ms > 0 {
        pos = pos.min(s.duration_ms);
    }
    Some(ui::state::MediaView {
        player: logic::phone_source_label(&s.app),
        title: s.title.clone(),
        artist: s.artist.clone(),
        playing: s.playing,
        position: (s.duration_ms > 0).then_some(pos as f64 / 1000.0),
        length: (s.duration_ms > 0).then_some(s.duration_ms as f64 / 1000.0),
        art: None,
        phone: Some(s.id.clone()),
    })
}

/// A media control for the phone session `id` (`play`, `pause`, `toggle`, `next`, `prev`,
/// `seek` with `position_ms`).
pub fn phone_media(app: &mut App, id: &str, action: &str, position_ms: Option<i64>) {
    // Show the change at once; the phone's next media.state confirms it.
    if let Some(s) = app.state.link.media.iter_mut().find(|s| s.id == id) {
        match action {
            "play" => s.playing = true,
            "pause" => s.playing = false,
            "toggle" => s.playing = !s.playing,
            "seek" => {
                s.position_ms = position_ms.unwrap_or(s.position_ms);
                app.link.phone_media_at = Some(Instant::now());
            }
            _ => {}
        }
    }
    job(
        app,
        "media.control",
        json!({"cmd": "send", "t": "media.control", "b": logic::control_body(id, action, position_ms)}),
    );
    crate::desktop::sync_media(app);
    app.mark_canvas_dirty();
    app.mark_overlay_dirty();
}

/// Follow the Wayland clipboard (`wl-paste --watch`), once the daemon is up.
fn watch_clipboard(app: &mut App) {
    if app.link.clip_watching || app.opts.smoke.is_some() {
        return;
    }
    app.link.clip_watching = true;
    let tx = app.tx.clone();
    std::thread::Builder::new()
        .name("link-clip".into())
        .spawn(move || {
            let started = Instant::now();
            let mut child = match std::process::Command::new("wl-paste")
                .args(["--watch", "echo", "."])
                .stdin(std::process::Stdio::null())
                .stdout(std::process::Stdio::piped())
                .stderr(std::process::Stdio::null())
                .spawn()
            {
                Ok(c) => c,
                Err(e) => {
                    warn!("link: wl-paste --watch: {e} (no automatic clipboard)");
                    return;
                }
            };
            let Some(out) = child.stdout.take() else {
                return;
            };
            let (ltx, lrx) = mpsc::channel::<()>();
            std::thread::spawn(move || {
                for line in BufReader::new(out).lines() {
                    if line.is_err() || ltx.send(()).is_err() {
                        break;
                    }
                }
            });
            let mut first = true;
            while lrx.recv().is_ok() {
                // Debounce: one reading after a burst of changes.
                loop {
                    match lrx.recv_timeout(Duration::from_millis(400)) {
                        Ok(()) => continue,
                        Err(mpsc::RecvTimeoutError::Timeout) => break,
                        Err(mpsc::RecvTimeoutError::Disconnected) => return,
                    }
                }
                let at_start = first && started.elapsed() < Duration::from_secs(2);
                first = false;
                if let Some(text) = read_clipboard() {
                    send_app(&tx, LinkEvent::Clip(text, at_start));
                }
            }
            let _ = child.wait();
            warn!("link: wl-paste --watch ended (no automatic clipboard)");
        })
        .ok();
}

/// The clipboard's text, unless it isn't text, is marked secret, or is too big.
fn read_clipboard() -> Option<String> {
    let types = std::process::Command::new("wl-paste")
        .arg("--list-types")
        .output()
        .ok()?;
    if !logic::clip_types_ok(&String::from_utf8_lossy(&types.stdout)) {
        return None;
    }
    let mut child = std::process::Command::new("wl-paste")
        .args(["--no-newline", "--type", "text"])
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()?;
    let mut buf = Vec::new();
    child
        .stdout
        .take()?
        .take(logic::CLIP_MAX as u64 + 1)
        .read_to_end(&mut buf)
        .ok()?;
    let _ = child.kill();
    let _ = child.wait();
    String::from_utf8(buf).ok()
}

fn on_clipboard(app: &mut App, text: &str, first: bool) {
    if first {
        app.link.clip.prime(text);
        return;
    }
    if !app.config.link.clipboard_auto || app.state.link.link.is_none() {
        return;
    }
    if app.link.clip.changed(text) {
        info!(chars = text.chars().count(), "link: clipboard to the phone");
        job(
            app,
            "clip.auto",
            json!({"cmd": "send", "t": "clip.set", "b": {"text": text, "time": now_ms()}}),
        );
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
        "texts.messages" => {
            let mut msgs: Vec<LinkMessage> = v["items"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| LinkMessage {
                    id: m["id"].as_str().unwrap_or_default().into(),
                    tmp_id: m["tmp_id"].as_str().unwrap_or_default().into(),
                    text: m["text"].as_str().unwrap_or_default().into(),
                    from_me: m["from_me"] == true,
                    time: m["time"].as_i64().unwrap_or(0),
                })
                .collect();
            msgs.sort_by_key(|m| m.time);
            l.messages = msgs;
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
        LinkAction::Area => {}
        LinkAction::PairTexts => pair_texts(app),
        LinkAction::NotifAction(i, a) => notif_action(app, i, a),
        LinkAction::NotifDismiss(i) => {
            if let Some(n) = app.state.link.notifs.get(i).cloned() {
                app.state.link.notifs.remove(i);
                job(
                    app,
                    "notif.dismiss",
                    json!({"cmd": "send", "t": "notif.dismiss", "b": {"key": n.key}}),
                );
                if let Some(id) = app.link.ids.remove(&format!("n:{}", n.key)) {
                    app.link.toasts.remove(&id);
                    if app.store.dismiss(id) {
                        crate::status::sync_toasts(app);
                        app.sync_toast_surface(platform);
                    }
                }
            }
        }
        LinkAction::Media(i, k) => {
            if let Some(id) = app.state.link.media.get(i).map(|s| s.id.clone()) {
                phone_media(app, &id, k.action(), None);
            }
        }
        LinkAction::MediaSeek(i, secs) => {
            if let Some(id) = app.state.link.media.get(i).map(|s| s.id.clone()) {
                phone_media(app, &id, "seek", Some(secs as i64 * 1000));
            }
        }
        LinkAction::StopLaptopRing => {
            app.state.link.laptop_ringing = false;
            job(app, "find.stop", json!({"cmd": "find.stop"}));
            close_toast(app, platform, "find");
        }
        LinkAction::SilenceCall => {
            job(
                app,
                "call.silence",
                json!({"cmd": "send", "t": "call.silence", "b": {}}),
            );
            close_toast(app, platform, "call");
        }
    }
    app.mark_canvas_dirty();
    app.mark_overlay_dirty();
}

/// Action `a` of mirrored notification `i` from the Link app (input actions send the reply box).
fn notif_action(app: &mut App, i: usize, a: usize) {
    let Some(n) = app.state.link.notifs.get(i) else {
        return;
    };
    let Some(act) = n.actions.get(a) else {
        return;
    };
    let text = app.state.link.input.trim().to_string();
    if act.input && text.is_empty() {
        app.state.link.status = format!("type the reply for {} first", n.app);
        return;
    }
    let req = json!({"cmd": "send", "t": "notif.action", "b": {
        "key": n.key, "action": act.id, "text": if act.input { Some(text) } else { None },
    }});
    if act.input {
        app.state.link.input.clear();
        app.state.link.caret = 0;
    }
    job(app, "notif.action", req);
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
        };
        assert!(same_message(&m("1", ""), &m("1", "")));
        assert!(same_message(&m("tmp_5", "tmp_5"), &m("9", "tmp_5")));
        assert!(!same_message(&m("1", ""), &m("2", "")));
        assert!(!same_message(&m("", ""), &m("", "")));
    }
}
