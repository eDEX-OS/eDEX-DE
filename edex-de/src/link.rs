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
use ui::state::{LinkConversation, LinkMessage, LinkView, PanelFocus};

use crate::{app::App, events::AppEvent};

#[derive(Debug)]
pub enum LinkEvent {
    /// The event stream (re)connected or dropped.
    Daemon(bool),
    /// One event from the daemon.
    Event(Value),
    /// The answer to a command: (what it was for, the answer).
    Reply(&'static str, Value),
}

pub fn socket() -> PathBuf {
    let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(runtime).join("edex-link.sock")
}

type Job = (&'static str, Value);

#[derive(Default)]
pub struct Link {
    jobs: Option<mpsc::Sender<Job>>,
    /// Incoming texts already notified (newest last, bounded): Google sends a message again on
    /// every status change, and the open thread alone can't tell those repeats apart.
    notified: std::collections::VecDeque<String>,
}

/// How many notified message ids are remembered.
const NOTIFIED_MAX: usize = 256;

/// Remember `id` as notified; false when it already was (or has no id to tell repeats by).
fn first_notice(seen: &mut std::collections::VecDeque<String>, id: &str) -> bool {
    if id.is_empty() {
        return true;
    }
    if seen.iter().any(|s| s == id) {
        return false;
    }
    if seen.len() >= NOTIFIED_MAX {
        seen.pop_front();
    }
    seen.push_back(id.to_string());
    true
}

/// The daemon went away: what it told us no longer holds (its pairing window, the phone's
/// battery, the texts connection and a running ring are gone with it).
fn daemon_down(l: &mut LinkView) {
    l.daemon = false;
    l.link = None;
    l.battery = None;
    l.pairing_uri = None;
    l.sas = None;
    l.texts_connected = false;
    l.ringing = false;
}

/// A `texts.messages` answer belongs to the conversation open now (not one clicked away from
/// while it loaded).
fn for_open_thread(l: &LinkView, v: &Value) -> bool {
    let open = l
        .selected
        .and_then(|i| l.conversations.get(i))
        .map(|c| c.id.as_str());
    match v["conversation"].as_str() {
        Some(conv) => open == Some(conv),
        None => open.is_some(),
    }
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
        daemon_down(&mut app.state.link);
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

fn notify(app: &mut App, platform: &mut Platform<AppEvent>, source: &str, title: &str, body: &str) {
    let id = app.store.local_id(0x7d00_0000);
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
        resident: false,
        desktop_entry: None,
        image: None,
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
            if up {
                l.daemon = true;
                refresh(app);
            } else {
                daemon_down(l);
            }
        }
        LinkEvent::Event(v) => on_daemon_event(app, platform, v),
        LinkEvent::Reply(what, v) => on_reply(app, what, v),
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
            refresh(app);
        }
        "phone" => {
            let t = v["t"].as_str().unwrap_or_default();
            let b = &v["b"];
            match t {
                "status.battery" => {
                    app.state.link.battery = b["level"]
                        .as_u64()
                        .map(|lv| (lv as u8, b["charging"] == true));
                }
                "notif.posted" if b["silent"] != true && b["ongoing"] != true => {
                    let source = b["app"].as_str().unwrap_or("Phone").to_string();
                    let title = b["title"].as_str().unwrap_or_default().to_string();
                    let text = b["text"].as_str().unwrap_or_default().to_string();
                    notify(app, platform, &source, &title, &text);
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
                }
                _ => {}
            }
        }
        "file.received" => {
            let path = v["path"].as_str().unwrap_or_default().to_string();
            app.state.link.status =
                format!("received {}", path.rsplit('/').next().unwrap_or(&path));
            notify(app, platform, "eDEX Link", "File from the phone", &path);
        }
        "file.sent" => app.state.link.status = "file sent to the phone".into(),
        "file.failed" | "file.rejected" => {
            app.state.link.status = "the file transfer failed".into()
        }
        "file.cancelled" => app.state.link.status = "the file transfer was cancelled".into(),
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
            let msg_id = m["id"].as_str().unwrap_or_default().to_string();
            let msg = LinkMessage {
                id: msg_id.clone(),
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
            // A message already read on the phone (a repeat after a reconnect) needs no toast;
            // `notify` (from the sidecar) is false for status changes and replays.
            let unread = m["status"] != "INCOMING_DISPLAYED";
            if !from_me
                && !text.is_empty()
                && seen.is_none()
                && unread
                && m["notify"] != false
                && first_notice(&mut app.link.notified, &msg_id)
            {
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
        "texts.messages" => {
            if !for_open_thread(l, &v) {
                return;
            }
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

    #[test]
    fn an_incoming_text_is_notified_once() {
        let mut seen = std::collections::VecDeque::new();
        assert!(first_notice(&mut seen, "m1"));
        // The same message again on a status change (delivered, read): no second toast.
        assert!(!first_notice(&mut seen, "m1"));
        assert!(first_notice(&mut seen, "m2"));
        for i in 0..NOTIFIED_MAX * 2 {
            first_notice(&mut seen, &format!("x{i}"));
        }
        assert_eq!(seen.len(), NOTIFIED_MAX, "the memory stays bounded");
        assert!(
            first_notice(&mut seen, ""),
            "no id: nothing to tell repeats by"
        );
    }

    #[test]
    fn a_daemon_restart_drops_its_state() {
        let mut l = LinkView {
            daemon: true,
            paired: Some("Pixel".into()),
            link: Some("lan".into()),
            battery: Some((50, false)),
            pairing_uri: Some("edexlink://pair?v=1".into()),
            sas: Some("123456".into()),
            texts_paired: true,
            texts_connected: true,
            ringing: true,
            ..Default::default()
        };
        daemon_down(&mut l);
        assert!(!l.daemon && l.link.is_none() && l.battery.is_none());
        assert!(
            l.pairing_uri.is_none() && l.sas.is_none(),
            "no dead QR code"
        );
        assert!(!l.texts_connected && !l.ringing);
        // What is still true without the daemon (the pairings) stays for the next status.
        assert_eq!(l.paired.as_deref(), Some("Pixel"));
        assert!(l.texts_paired);
    }

    #[test]
    fn a_late_thread_answer_is_dropped() {
        let conv = |id: &str| LinkConversation {
            id: id.into(),
            ..Default::default()
        };
        let mut l = LinkView {
            conversations: vec![conv("a"), conv("b")],
            selected: Some(1),
            ..Default::default()
        };
        assert!(for_open_thread(
            &l,
            &json!({"conversation": "b", "items": []})
        ));
        assert!(!for_open_thread(
            &l,
            &json!({"conversation": "a", "items": []})
        ));
        l.selected = None;
        assert!(!for_open_thread(
            &l,
            &json!({"conversation": "b", "items": []})
        ));
    }
}
