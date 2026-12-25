//! eDEX Link feature logic without side effects (unit-tested): how phone notifications, texts,
//! calls and "find my laptop" become toasts and what their buttons send back; the low-battery
//! toast's hysteresis; clipboard echo suppression; which laptop players a call paused; and the
//! mapping between MPRIS players and `media.state` / `media.control` (PROTOCOL.md §9).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use serde_json::{json, Value};
use ui::state::{LinkMediaSession, LinkNotif, LinkNotifAction};

/// The phone's Google Messages app: its notifications are skipped while eDEX shows texts itself.
pub const MESSAGES_PKG: &str = "com.google.android.apps.messaging";
/// Largest clipboard text sent to the phone (PROTOCOL.md §9.4).
pub const CLIP_MAX: usize = 256 * 1024;
/// Mirrored notifications kept for the Link app.
pub const NOTIFS_KEPT: usize = 50;

// ─── Toasts and their buttons ───────────────────────────────────────────────

/// What a Link toast is about.
#[derive(Clone, Debug, PartialEq)]
pub enum ToastKind {
    /// A mirrored phone notification (its key).
    Notif(String),
    /// An incoming text (the Google Messages conversation id).
    Text(String),
    /// The phone is ringing.
    Call,
    /// The phone made this laptop ring.
    Find,
    /// The phone's battery is low.
    Battery,
}

/// One button of a Link toast.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    /// A phone notification action (`input`: it takes a reply).
    Notif {
        id: String,
        input: bool,
    },
    TextReply,
    TextRead,
    Silence,
    FindStop,
}

impl Act {
    /// The button opens the inline reply box instead of acting at once.
    pub fn needs_input(&self) -> bool {
        matches!(self, Act::Notif { input: true, .. } | Act::TextReply)
    }
}

/// A toast eDEX shows for the phone: its kind and buttons (labels, in order).
#[derive(Clone, Debug, PartialEq)]
pub struct LinkToast {
    pub kind: ToastKind,
    pub acts: Vec<(Act, String)>,
}

impl LinkToast {
    /// Notification action keys: `link:<index>` (handled by `link::toast_action`).
    pub fn action_keys(&self) -> Vec<(String, String)> {
        self.acts
            .iter()
            .enumerate()
            .map(|(i, (_, label))| (format!("link:{i}"), label.clone()))
            .collect()
    }
}

/// The control-socket request a button sends (`text`: the inline reply, for input actions).
pub fn act_request(kind: &ToastKind, act: &Act, text: Option<&str>) -> Option<Value> {
    match (kind, act) {
        (ToastKind::Notif(key), Act::Notif { id, input }) => Some(json!({
            "cmd": "send", "t": "notif.action",
            "b": {"key": key, "action": id, "text": if *input { text.map(str::to_string) } else { None }},
        })),
        (ToastKind::Text(conv), Act::TextReply) => {
            let text = text.map(str::trim).filter(|t| !t.is_empty())?;
            Some(json!({"cmd": "texts.send", "conversation": conv, "text": text}))
        }
        (ToastKind::Text(conv), Act::TextRead) => {
            Some(json!({"cmd": "texts.read", "conversation": conv}))
        }
        (_, Act::Silence) => Some(json!({"cmd": "send", "t": "call.silence", "b": {}})),
        (_, Act::FindStop) => Some(json!({"cmd": "find.stop"})),
        _ => None,
    }
}

/// What dismissing the toast on the laptop sends (mirrored notifications go away on the phone;
/// dismissing "find my laptop" stops the ringing).
pub fn dismiss_request(kind: &ToastKind) -> Option<Value> {
    match kind {
        ToastKind::Find => Some(json!({"cmd": "find.stop"})),
        ToastKind::Notif(key) => {
            Some(json!({"cmd": "send", "t": "notif.dismiss", "b": {"key": key}}))
        }
        _ => None,
    }
}

/// Parse a `notif.posted` body.
pub fn parse_notif(b: &Value) -> Option<LinkNotif> {
    let key = b["key"].as_str().filter(|k| !k.is_empty())?.to_string();
    let s = |k: &str| b[k].as_str().unwrap_or_default().to_string();
    Some(LinkNotif {
        key,
        pkg: s("pkg"),
        app: b["app"].as_str().unwrap_or("Phone").to_string(),
        title: s("title"),
        text: s("text"),
        time: b["time"].as_i64().unwrap_or(0),
        icon: None,
        actions: b["actions"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some(LinkNotifAction {
                    id: a["id"].as_str()?.to_string(),
                    title: a["title"].as_str().unwrap_or_default().to_string(),
                    input: a["input"] == true,
                })
            })
            .collect(),
    })
}

/// Whether a posted notification becomes a toast: not silent or ongoing, not from a blocked app
/// (package or app name, any case), and not Google Messages while eDEX shows texts itself.
pub fn mirrors(b: &Value, blocked: &[String], texts_paired: bool) -> bool {
    if b["silent"] == true || b["ongoing"] == true {
        return false;
    }
    let pkg = b["pkg"].as_str().unwrap_or_default();
    let app = b["app"].as_str().unwrap_or_default();
    if texts_paired && pkg == MESSAGES_PKG {
        return false;
    }
    !blocked
        .iter()
        .map(|x| x.trim())
        .any(|x| !x.is_empty() && (x.eq_ignore_ascii_case(pkg) || x.eq_ignore_ascii_case(app)))
}

/// The toast for a mirrored notification: its actions as buttons (at most 3 fit).
pub fn notif_toast(n: &LinkNotif) -> LinkToast {
    LinkToast {
        kind: ToastKind::Notif(n.key.clone()),
        acts: n
            .actions
            .iter()
            .filter(|a| !a.title.is_empty())
            .take(3)
            .map(|a| {
                (
                    Act::Notif {
                        id: a.id.clone(),
                        input: a.input,
                    },
                    a.title.clone(),
                )
            })
            .collect(),
    }
}

pub fn text_toast(conversation: &str) -> LinkToast {
    LinkToast {
        kind: ToastKind::Text(conversation.to_string()),
        acts: vec![
            (Act::TextReply, "Reply".into()),
            (Act::TextRead, "Mark read".into()),
        ],
    }
}

pub fn call_toast() -> LinkToast {
    LinkToast {
        kind: ToastKind::Call,
        acts: vec![(Act::Silence, "Silence".into())],
    }
}

pub fn find_toast() -> LinkToast {
    LinkToast {
        kind: ToastKind::Find,
        acts: vec![(Act::FindStop, "Stop".into())],
    }
}

/// Keep the notification list newest first, one entry per key, at most [`NOTIFS_KEPT`].
pub fn upsert_notif(list: &mut Vec<LinkNotif>, n: LinkNotif) {
    list.retain(|x| x.key != n.key);
    list.insert(0, n);
    list.truncate(NOTIFS_KEPT);
}

// ─── Battery ────────────────────────────────────────────────────────────────

/// The low-battery toast: once at ≤ 15 % while not charging; again only after the level went
/// above 20 %.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LowBattery {
    armed: bool,
}

impl Default for LowBattery {
    fn default() -> Self {
        Self { armed: true }
    }
}

impl LowBattery {
    pub const LOW: u8 = 15;
    pub const REARM: u8 = 20;

    /// A new reading; true when the toast should show now.
    pub fn update(&mut self, level: u8, charging: bool) -> bool {
        if level > Self::REARM {
            self.armed = true;
            return false;
        }
        if self.armed && level <= Self::LOW && !charging {
            self.armed = false;
            return true;
        }
        false
    }
}

// ─── Clipboard ──────────────────────────────────────────────────────────────

fn digest(text: &str) -> u64 {
    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    h.finish()
}

/// Laptop → phone clipboard: what to send when the Wayland clipboard changes.
#[derive(Clone, Debug, Default)]
pub struct ClipEcho {
    /// The last text the phone put on the laptop's clipboard.
    from_phone: Option<u64>,
    /// The last text sent to (or seen first at start); the same text is not sent twice.
    last: Option<u64>,
}

impl ClipEcho {
    /// The phone set the laptop's clipboard to `text`: it must not go back.
    pub fn set_by_phone(&mut self, text: &str) {
        let d = digest(text);
        self.from_phone = Some(d);
        self.last = Some(d);
    }

    /// The clipboard at start: remembered, not sent.
    pub fn prime(&mut self, text: &str) {
        self.last = Some(digest(text));
    }

    /// The clipboard changed to `text`: true when it should go to the phone.
    pub fn changed(&mut self, text: &str) -> bool {
        if text.trim().is_empty() || text.len() > CLIP_MAX {
            return false;
        }
        let d = digest(text);
        if Some(d) == self.from_phone || Some(d) == self.last {
            return false;
        }
        self.last = Some(d);
        self.from_phone = None;
        true
    }
}

/// `wl-paste --list-types` output: there is text, and no password manager marked it secret.
pub fn clip_types_ok(types: &str) -> bool {
    let mut text = false;
    for t in types.lines().map(str::trim) {
        if t == "x-kde-passwordManagerHint" {
            return false;
        }
        if t.starts_with("text/") || t == "UTF8_STRING" || t == "STRING" || t == "TEXT" {
            text = true;
        }
    }
    text
}

// ─── Calls: pausing laptop media ────────────────────────────────────────────

/// Players eDEX paused for a ringing phone, resumed when the call is over.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CallMedia {
    paused: Vec<String>,
}

impl CallMedia {
    /// The phone rings: of the `playing` players (bus names), the ones to pause now.
    pub fn ringing(&mut self, playing: &[String]) -> Vec<String> {
        let new: Vec<String> = playing
            .iter()
            .filter(|p| !self.paused.contains(p))
            .cloned()
            .collect();
        self.paused.extend(new.iter().cloned());
        new
    }

    /// The call is over: the players to resume (only those still around: `present`).
    pub fn idle(&mut self, present: &[String]) -> Vec<String> {
        std::mem::take(&mut self.paused)
            .into_iter()
            .filter(|p| present.contains(p))
            .collect()
    }

    /// The user started a paused player again during the call: leave it alone afterwards.
    pub fn forget(&mut self, player: &str) {
        self.paused.retain(|p| p != player);
    }

    pub fn paused(&self) -> &[String] {
        &self.paused
    }
}

// ─── Media ──────────────────────────────────────────────────────────────────

/// Parse a `media.state` body.
pub fn parse_media_state(b: &Value) -> Vec<LinkMediaSession> {
    b["sessions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|s| {
            let st = |k: &str| s[k].as_str().unwrap_or_default().to_string();
            Some(LinkMediaSession {
                id: s["id"].as_str()?.to_string(),
                app: st("app"),
                title: st("title"),
                artist: st("artist"),
                album: st("album"),
                playing: s["playing"] == true,
                position_ms: s["position_ms"].as_i64().unwrap_or(0).max(0),
                duration_ms: s["duration_ms"].as_i64().unwrap_or(0).max(0),
                can: s["can"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|c| c.as_str().map(str::to_string))
                    .collect(),
            })
        })
        .collect()
}

/// The laptop's MPRIS players as `media.state` sessions (players with nothing loaded are left
/// out). Positions are taken now (`position_ms` of a playing player extrapolated).
pub fn laptop_sessions(players: &[desktop_bus::MediaPlayer]) -> Vec<LinkMediaSession> {
    use desktop_bus::PlaybackStatus;
    players
        .iter()
        .filter(|p| has_media(p))
        .map(|p| {
            let mut can = Vec::new();
            if p.can_play {
                can.push("play".to_string());
            }
            if p.can_pause {
                can.push("pause".to_string());
            }
            if p.can_go_next {
                can.push("next".to_string());
            }
            if p.can_go_previous {
                can.push("prev".to_string());
            }
            if p.can_seek && p.track_id.is_some() {
                can.push("seek".to_string());
            }
            LinkMediaSession {
                id: p.bus_name.clone(),
                app: p.identity.clone(),
                title: p.title.clone(),
                artist: p.artist.clone(),
                album: p.album.clone(),
                playing: p.status == PlaybackStatus::Playing,
                position_ms: p.position_now().as_millis() as i64,
                duration_ms: p.length.map(|l| l.as_millis() as i64).unwrap_or(0),
                can,
            }
        })
        .collect()
}

/// A player with something loaded (the others are not sent).
pub fn has_media(p: &desktop_bus::MediaPlayer) -> bool {
    !(p.title.is_empty() && p.status == desktop_bus::PlaybackStatus::Stopped)
}

pub fn media_state_body(sessions: &[LinkMediaSession]) -> Value {
    json!({"sessions": sessions.iter().map(|s| json!({
        "id": s.id, "app": s.app, "title": s.title, "artist": s.artist, "album": s.album,
        "playing": s.playing, "position_ms": s.position_ms, "duration_ms": s.duration_ms,
        "can": s.can,
    })).collect::<Vec<_>>()})
}

/// What makes a `media.state` worth sending again: everything but the steadily moving position
/// (a seek changes the sampled position, so it counts; `sampled_ms` per session).
pub fn media_signature(sessions: &[LinkMediaSession], sampled_ms: &[i64]) -> u64 {
    let mut h = DefaultHasher::new();
    for (i, s) in sessions.iter().enumerate() {
        (
            &s.id,
            &s.title,
            &s.artist,
            &s.album,
            s.playing,
            s.duration_ms,
            &s.can,
        )
            .hash(&mut h);
        // Seconds are enough: a tiny resample is not a seek.
        (sampled_ms.get(i).copied().unwrap_or(0) / 1000).hash(&mut h);
    }
    h.finish()
}

/// A `media.control` from the phone as an MPRIS command.
pub fn control_command(
    action: &str,
    position_ms: Option<i64>,
) -> Option<desktop_bus::MediaCommand> {
    use desktop_bus::MediaCommand as C;
    Some(match action {
        "play" => C::Play,
        "pause" => C::Pause,
        "toggle" => C::PlayPause,
        "next" => C::Next,
        "prev" => C::Previous,
        "seek" => C::SetPosition(std::time::Duration::from_millis(position_ms?.max(0) as u64)),
        _ => return None,
    })
}

/// The `media.control` body for a phone session.
pub fn control_body(id: &str, action: &str, position_ms: Option<i64>) -> Value {
    json!({"id": id, "action": action, "position_ms": position_ms})
}

/// Which source the MEDIA panel shows: a playing laptop player, else a playing phone session,
/// else the laptop player, else the first phone session. `Some(i)`: phone session `i`.
pub fn phone_source(laptop: Option<bool>, phone: &[LinkMediaSession]) -> Option<usize> {
    let playing = phone.iter().position(|s| s.playing);
    match laptop {
        Some(true) => None,
        Some(false) => playing,
        None => playing.or((!phone.is_empty()).then_some(0)),
    }
}

/// "Phone · Spotify"
pub fn phone_source_label(app: &str) -> String {
    if app.is_empty() {
        "Phone".into()
    } else {
        format!("Phone · {app}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn posted() -> Value {
        json!({"key": "0|com.whatsapp|1", "pkg": "com.whatsapp", "app": "WhatsApp",
        "title": "Sam", "text": "dinner?", "time": 5, "ongoing": false, "silent": false,
        "icon": null, "actions": [
            {"id": "0", "title": "Reply", "input": true},
            {"id": "1", "title": "Mark as read", "input": false},
        ]})
    }

    #[test]
    fn notification_maps_to_toast_with_actions_and_reply() {
        let n = parse_notif(&posted()).unwrap();
        assert_eq!(n.app, "WhatsApp");
        assert_eq!(n.actions.len(), 2);
        let t = notif_toast(&n);
        assert_eq!(
            t.action_keys(),
            vec![
                ("link:0".to_string(), "Reply".to_string()),
                ("link:1".to_string(), "Mark as read".to_string())
            ]
        );
        assert!(t.acts[0].0.needs_input());
        assert!(!t.acts[1].0.needs_input());
        // Reply carries the text; a plain action never does.
        assert_eq!(
            act_request(&t.kind, &t.acts[0].0, Some("yes")).unwrap(),
            json!({"cmd": "send", "t": "notif.action",
                "b": {"key": "0|com.whatsapp|1", "action": "0", "text": "yes"}})
        );
        assert_eq!(
            act_request(&t.kind, &t.acts[1].0, Some("ignored")).unwrap()["b"]["text"],
            Value::Null
        );
        assert_eq!(
            dismiss_request(&t.kind).unwrap(),
            json!({"cmd": "send", "t": "notif.dismiss", "b": {"key": "0|com.whatsapp|1"}})
        );
        assert!(parse_notif(&json!({"key": ""})).is_none());
    }

    #[test]
    fn mirror_policy() {
        let b = posted();
        assert!(mirrors(&b, &[], false));
        assert!(!mirrors(&b, &["whatsapp".into()], false));
        assert!(!mirrors(&b, &["COM.WHATSAPP".into()], false));
        assert!(mirrors(&b, &["".into(), "Signal".into()], false));
        let mut silent = b.clone();
        silent["silent"] = json!(true);
        assert!(!mirrors(&silent, &[], false));
        let mut ongoing = b.clone();
        ongoing["ongoing"] = json!(true);
        assert!(!mirrors(&ongoing, &[], false));
        let mut msgs = b.clone();
        msgs["pkg"] = json!(MESSAGES_PKG);
        assert!(mirrors(&msgs, &[], false));
        assert!(!mirrors(&msgs, &[], true));
    }

    #[test]
    fn updates_replace_and_the_list_is_bounded() {
        let mut list = Vec::new();
        for i in 0..60 {
            let mut b = posted();
            b["key"] = json!(format!("k{i}"));
            upsert_notif(&mut list, parse_notif(&b).unwrap());
        }
        assert_eq!(list.len(), NOTIFS_KEPT);
        assert_eq!(list[0].key, "k59");
        let mut b = posted();
        b["key"] = json!("k30");
        b["text"] = json!("updated");
        upsert_notif(&mut list, parse_notif(&b).unwrap());
        assert_eq!(list.len(), NOTIFS_KEPT);
        assert_eq!(list[0].text, "updated");
        assert_eq!(list.iter().filter(|n| n.key == "k30").count(), 1);
    }

    #[test]
    fn text_call_and_find_buttons() {
        let t = text_toast("c1");
        assert_eq!(
            act_request(&t.kind, &t.acts[0].0, Some(" ok ")).unwrap(),
            json!({"cmd": "texts.send", "conversation": "c1", "text": "ok"})
        );
        assert!(act_request(&t.kind, &t.acts[0].0, Some("  ")).is_none());
        assert_eq!(
            act_request(&t.kind, &t.acts[1].0, None).unwrap(),
            json!({"cmd": "texts.read", "conversation": "c1"})
        );
        assert!(dismiss_request(&t.kind).is_none());
        let c = call_toast();
        assert_eq!(
            act_request(&c.kind, &c.acts[0].0, None).unwrap(),
            json!({"cmd": "send", "t": "call.silence", "b": {}})
        );
        let f = find_toast();
        assert_eq!(
            act_request(&f.kind, &f.acts[0].0, None).unwrap(),
            json!({"cmd": "find.stop"})
        );
        assert_eq!(
            dismiss_request(&f.kind).unwrap(),
            json!({"cmd": "find.stop"})
        );
        assert!(
            dismiss_request(&c.kind).is_none(),
            "dismissing a call leaves it ringing"
        );
    }

    #[test]
    fn low_battery_hysteresis() {
        let mut b = LowBattery::default();
        assert!(!b.update(50, false));
        assert!(!b.update(16, false));
        assert!(b.update(15, false), "first time at 15 %");
        assert!(!b.update(14, false), "only once");
        assert!(!b.update(18, false));
        assert!(!b.update(12, false), "not re-armed below 20 %");
        assert!(!b.update(21, true), "re-armed above 20 %");
        assert!(!b.update(10, true), "charging: no toast");
        assert!(b.update(10, false), "unplugged while low");
        assert!(!b.update(9, false));
    }

    #[test]
    fn clipboard_echo_suppression() {
        let mut c = ClipEcho::default();
        c.prime("already there");
        assert!(
            !c.changed("already there"),
            "the clipboard at start is not sent"
        );
        assert!(c.changed("hello"));
        assert!(!c.changed("hello"), "the same text once");
        c.set_by_phone("from the phone");
        assert!(!c.changed("from the phone"), "no echo back to the phone");
        assert!(c.changed("new laptop text"));
        assert!(!c.changed("   "));
        assert!(!c.changed(&"x".repeat(CLIP_MAX + 1)));
        assert!(c.changed(&"y".repeat(CLIP_MAX)));
        assert!(clip_types_ok("text/plain;charset=utf-8\nUTF8_STRING\n"));
        assert!(!clip_types_ok("image/png\n"));
        assert!(!clip_types_ok("text/plain\nx-kde-passwordManagerHint\n"));
    }

    #[test]
    fn call_pauses_and_resumes_only_what_it_paused() {
        let mut m = CallMedia::default();
        let a = "org.mpris.MediaPlayer2.a".to_string();
        let b = "org.mpris.MediaPlayer2.b".to_string();
        assert_eq!(m.ringing(std::slice::from_ref(&a)), vec![a.clone()]);
        // A second ringing event (name resolved) pauses nothing twice.
        assert_eq!(m.ringing(&[a.clone(), b.clone()]), vec![b.clone()]);
        m.forget(&b);
        assert_eq!(m.paused(), std::slice::from_ref(&a));
        assert_eq!(m.idle(&[a.clone(), b.clone()]), vec![a.clone()]);
        assert!(
            m.idle(std::slice::from_ref(&a)).is_empty(),
            "nothing left after idle"
        );
        m.ringing(std::slice::from_ref(&a));
        assert!(m.idle(&[]).is_empty(), "a player that quit is not resumed");
    }

    #[test]
    fn media_state_and_controls() {
        let s = parse_media_state(&json!({"sessions": [
            {"id": "s1", "app": "Spotify", "title": "Song", "artist": "A", "album": "B",
             "playing": true, "position_ms": 1000, "duration_ms": 60000,
             "can": ["play", "pause", "next", "prev", "seek"]},
            {"app": "no id"},
        ]}));
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].app, "Spotify");
        assert!(s[0].playing && s[0].can.len() == 5);
        assert_eq!(media_state_body(&s)["sessions"][0]["duration_ms"], 60000);
        assert_eq!(phone_source_label("Spotify"), "Phone · Spotify");
        assert_eq!(
            control_body("s1", "seek", Some(5000)),
            json!({"id": "s1", "action": "seek", "position_ms": 5000})
        );
        use desktop_bus::MediaCommand as C;
        assert_eq!(control_command("toggle", None), Some(C::PlayPause));
        assert_eq!(control_command("prev", None), Some(C::Previous));
        assert_eq!(
            control_command("seek", Some(1500)),
            Some(C::SetPosition(std::time::Duration::from_millis(1500)))
        );
        assert_eq!(control_command("seek", None), None);
        assert_eq!(control_command("rewind", None), None);
        // Source choice for the MEDIA panel.
        assert_eq!(phone_source(Some(true), &s), None);
        assert_eq!(phone_source(Some(false), &s), Some(0));
        assert_eq!(phone_source(None, &s), Some(0));
        let mut paused = s.clone();
        paused[0].playing = false;
        assert_eq!(phone_source(Some(false), &paused), None);
        assert_eq!(phone_source(None, &paused), Some(0));
        assert_eq!(phone_source(None, &[]), None);
    }

    #[test]
    fn laptop_players_map_to_sessions() {
        let mut p = desktop_bus::MediaPlayer::new("org.mpris.MediaPlayer2.mpv");
        assert!(
            laptop_sessions(std::slice::from_ref(&p)).is_empty(),
            "nothing loaded"
        );
        p.title = "Track".into();
        p.artist = "Band".into();
        p.status = desktop_bus::PlaybackStatus::Paused;
        p.position = std::time::Duration::from_secs(3);
        p.length = Some(std::time::Duration::from_secs(200));
        p.can_play = true;
        p.can_pause = true;
        p.can_go_next = true;
        p.can_seek = true;
        let s = laptop_sessions(std::slice::from_ref(&p));
        assert_eq!(s.len(), 1);
        assert_eq!(s[0].id, "org.mpris.MediaPlayer2.mpv");
        assert_eq!(s[0].app, "mpv");
        assert!(!s[0].playing);
        assert_eq!((s[0].position_ms, s[0].duration_ms), (3000, 200_000));
        assert_eq!(
            s[0].can,
            vec!["play", "pause", "next"],
            "no seek without a track id"
        );
        let sig = media_signature(&s, &[3000]);
        assert_eq!(
            sig,
            media_signature(&s, &[3400]),
            "sub-second resample is no change"
        );
        assert_ne!(sig, media_signature(&s, &[9000]), "a seek is a change");
        let mut playing = s.clone();
        playing[0].playing = true;
        assert_ne!(sig, media_signature(&playing, &[3000]));
    }
}
