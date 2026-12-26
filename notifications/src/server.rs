//! D-Bus server implementing the Desktop Notifications Specification 1.2.

use std::{
    collections::{HashMap, HashSet},
    sync::{
        atomic::{AtomicU32, Ordering},
        Arc, Mutex,
    },
    time::Instant,
};

use anyhow::{anyhow, Context, Result};
use tracing::{info, warn};
use zbus::{
    blocking::Connection,
    fdo::RequestNameFlags,
    interface,
    object_server::SignalEmitter,
    zvariant::{OwnedValue, Value},
};

use crate::store::{Notification, Urgency};

pub const CLOSE_EXPIRED: u32 = 1;
pub const CLOSE_DISMISSED: u32 = 2;
pub const CLOSE_REQUESTED: u32 = 3;
pub const CLOSE_UNDEFINED: u32 = 4;

const BUS_NAME: &str = "org.freedesktop.Notifications";
const OBJECT_PATH: &str = "/org/freedesktop/Notifications";

#[derive(Clone, Debug)]
pub enum ServerEvent {
    New(Box<Notification>),
    CloseRequested(u32),
}

pub type EventSink = Arc<dyn Fn(ServerEvent) + Send + Sync>;

/// Ids handed out by `Notify` that have not been reported closed yet, so `CloseNotification`
/// can answer an unknown id with an error (spec 1.2).
type LiveIds = Arc<Mutex<HashSet<u32>>>;

struct Interface {
    sink: EventSink,
    next_id: Arc<AtomicU32>,
    live: LiveIds,
}

fn hint_u8(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<u8> {
    let v = hints.get(key)?;
    match &**v {
        Value::U8(b) => Some(*b),
        Value::I32(i) => Some((*i).clamp(0, 2) as u8),
        Value::U32(i) => Some((*i).min(2) as u8),
        _ => None,
    }
}

fn hint_i32(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<i32> {
    let v = hints.get(key)?;
    match &**v {
        Value::I32(i) => Some(*i),
        Value::U32(i) => Some(*i as i32),
        Value::I64(i) => Some(*i as i32),
        Value::U8(i) => Some(*i as i32),
        _ => None,
    }
}

fn hint_bool(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<bool> {
    let v = hints.get(key)?;
    match &**v {
        Value::Bool(b) => Some(*b),
        Value::I32(i) => Some(*i != 0),
        Value::U8(i) => Some(*i != 0),
        _ => None,
    }
}

fn hint_str(hints: &HashMap<String, OwnedValue>, key: &str) -> Option<String> {
    let v = hints.get(key)?;
    match &**v {
        Value::Str(s) => Some(s.to_string()),
        _ => None,
    }
}

/// Strip the limited markup the spec allows (`<b>`, `<i>`, `<u>`, `<a>`, `<img>`) to plain text.
///
/// A `<` only starts a tag when it is followed by a tag name (optionally after `/`) and closed by
/// `>` before the next `<`; anything else ("a < b", "<3", "x<y" with no `>`) is literal text, so
/// a stray `<` from a client that forgot to escape it cannot swallow the rest of the body.
pub fn strip_markup(body: &str) -> String {
    let mut out = String::with_capacity(body.len());
    let mut rest = body;
    while let Some(pos) = rest.find('<') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        match tag_len(after) {
            Some(len) => rest = &after[len..],
            None => {
                out.push('<');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    decode_entities(&out)
}

/// Length in bytes of the tag at the start of `s` (which begins with `<`), if it is one.
fn tag_len(s: &str) -> Option<usize> {
    let inner = &s[1..];
    let name = inner.strip_prefix('/').unwrap_or(inner);
    let first = name.chars().next()?;
    if !first.is_ascii_alphabetic() {
        return None;
    }
    let end = inner.find(['>', '<'])?;
    if inner.as_bytes()[end] != b'>' {
        return None;
    }
    // The name must end at whitespace, `/` or the closing `>`.
    let name_end = name
        .find(|c: char| !c.is_ascii_alphanumeric())
        .unwrap_or(name.len());
    let next = name[name_end..].chars().next()?;
    if !(next.is_whitespace() || next == '/' || next == '>') {
        return None;
    }
    Some(1 + end + 1)
}

/// Decode XML entities (named and numeric) in one pass, so an escaped entity ("&amp;quot;")
/// decodes once, to "&quot;". Unknown or malformed entities are kept as written.
fn decode_entities(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(pos) = rest.find('&') {
        out.push_str(&rest[..pos]);
        let after = &rest[pos..];
        let decoded = after.find(';').filter(|&end| end <= 10).and_then(|end| {
            let ent = &after[1..end];
            let c = match ent {
                "amp" => Some('&'),
                "lt" => Some('<'),
                "gt" => Some('>'),
                "quot" => Some('"'),
                "apos" => Some('\''),
                _ => {
                    let num = ent.strip_prefix('#')?;
                    let code = match num.strip_prefix(['x', 'X']) {
                        Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                        None => num.parse::<u32>().ok()?,
                    };
                    char::from_u32(code)
                }
            }?;
            Some((c, end + 1))
        });
        match decoded {
            Some((c, len)) => {
                out.push(c);
                rest = &after[len..];
            }
            None => {
                out.push('&');
                rest = &after[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

#[interface(name = "org.freedesktop.Notifications")]
impl Interface {
    fn get_capabilities(&self) -> Vec<&'static str> {
        // "icon-static": one frame of the notification image is drawn on the toast and in the
        // history. Not "body-images": `<img>` in the body is stripped, not drawn.
        vec![
            "body",
            "body-markup",
            "actions",
            "persistence",
            "icon-static",
        ]
    }

    #[allow(clippy::too_many_arguments)]
    fn notify(
        &self,
        app_name: &str,
        replaces_id: u32,
        app_icon: &str,
        summary: &str,
        body: &str,
        actions: Vec<&str>,
        hints: HashMap<String, OwnedValue>,
        expire_timeout: i32,
    ) -> u32 {
        let id = if replaces_id != 0 {
            replaces_id
        } else {
            self.next_id.fetch_add(1, Ordering::SeqCst).max(1)
        };
        let actions: Vec<(String, String)> = actions
            .chunks(2)
            .filter(|c| c.len() == 2)
            .map(|c| (c[0].to_string(), c[1].to_string()))
            .collect();
        let notification = Notification {
            id,
            app: if app_name.is_empty() {
                "system".into()
            } else {
                app_name.to_string()
            },
            icon: app_icon.to_string(),
            summary: summary.to_string(),
            body: strip_markup(body),
            actions,
            urgency: Urgency::from(hint_u8(&hints, "urgency").unwrap_or(1)),
            timeout_ms: if expire_timeout < 0 {
                None
            } else {
                Some(expire_timeout as u32)
            },
            progress: hint_i32(&hints, "value").map(|v| (v as f32 / 100.0).clamp(0.0, 1.0)),
            transient: hint_bool(&hints, "transient").unwrap_or(false),
            resident: hint_bool(&hints, "resident").unwrap_or(false),
            desktop_entry: hint_str(&hints, "desktop-entry"),
            image: crate::image::from_hints(&hints, app_icon),
            created: Instant::now(),
            wall_time: 0,
        };
        self.live.lock().unwrap().insert(id);
        (self.sink)(ServerEvent::New(Box::new(notification)));
        id
    }

    /// Spec 1.2: "If the notification no longer exists, an empty D-BUS Error message is sent
    /// back."
    fn close_notification(&self, id: u32) -> zbus::fdo::Result<()> {
        if !self.live.lock().unwrap().contains(&id) {
            return Err(zbus::fdo::Error::Failed(String::new()));
        }
        (self.sink)(ServerEvent::CloseRequested(id));
        Ok(())
    }

    fn get_server_information(&self) -> (&'static str, &'static str, &'static str, &'static str) {
        ("edex-de", "eDEX-OS", env!("CARGO_PKG_VERSION"), "1.2")
    }

    #[zbus(signal)]
    async fn notification_closed(
        emitter: &SignalEmitter<'_>,
        id: u32,
        reason: u32,
    ) -> zbus::Result<()>;

    #[zbus(signal)]
    async fn action_invoked(
        emitter: &SignalEmitter<'_>,
        id: u32,
        action_key: &str,
    ) -> zbus::Result<()>;
}

/// Running server; drop to release the bus name.
pub struct NotificationServer {
    connection: Connection,
    _next_id: Arc<AtomicU32>,
    live: LiveIds,
    owned: Arc<Mutex<bool>>,
}

impl NotificationServer {
    /// Own `org.freedesktop.Notifications` on the session bus. Fails when another daemon
    /// already owns the name (we never queue behind it).
    pub fn start(sink: EventSink) -> Result<Self> {
        let next_id = Arc::new(AtomicU32::new(1));
        let live = LiveIds::default();
        let connection = Connection::session().context("connecting to the session bus")?;
        connection
            .object_server()
            .at(
                OBJECT_PATH,
                Interface {
                    sink,
                    next_id: next_id.clone(),
                    live: live.clone(),
                },
            )
            .context("registering the notifications object")?;
        match connection.request_name_with_flags(BUS_NAME, RequestNameFlags::DoNotQueue.into()) {
            Ok(_) => {
                info!("owning {BUS_NAME}");
                Ok(Self {
                    connection,
                    _next_id: next_id,
                    live,
                    owned: Arc::new(Mutex::new(true)),
                })
            }
            Err(e) => {
                warn!("could not own {BUS_NAME}: {e}; another notification daemon is running");
                Err(anyhow!("{BUS_NAME} is owned by another daemon"))
            }
        }
    }

    pub fn is_owner(&self) -> bool {
        *self.owned.lock().unwrap()
    }

    fn emitter(&self) -> Result<SignalEmitter<'static>> {
        Ok(SignalEmitter::new(self.connection.inner(), OBJECT_PATH)?.to_owned())
    }

    pub fn emit_closed(&self, id: u32, reason: u32) {
        self.live.lock().unwrap().remove(&id);
        if let Ok(emitter) = self.emitter() {
            let _ = zbus::block_on(Interface::notification_closed(&emitter, id, reason));
        }
    }

    pub fn emit_action(&self, id: u32, key: &str) {
        if let Ok(emitter) = self.emitter() {
            let _ = zbus::block_on(Interface::action_invoked(&emitter, id, key));
        }
    }
}

impl Drop for NotificationServer {
    fn drop(&mut self) {
        let _ = self.connection.release_name(BUS_NAME);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{
        process::{Command, Stdio},
        sync::mpsc,
        time::Duration,
    };

    #[test]
    fn closing_an_unknown_notification_is_an_error() {
        let (tx, rx) = mpsc::channel();
        let sink: EventSink = Arc::new(move |e| {
            let _ = tx.send(e);
        });
        let iface = Interface {
            sink,
            next_id: Arc::new(AtomicU32::new(1)),
            live: LiveIds::default(),
        };
        assert!(iface.close_notification(42).is_err());
        let id = iface.notify("app", 0, "", "s", "b", vec![], HashMap::new(), -1);
        assert!(matches!(rx.try_recv(), Ok(ServerEvent::New(_))));
        assert!(iface.close_notification(id).is_ok());
        assert!(matches!(rx.try_recv(), Ok(ServerEvent::CloseRequested(i)) if i == id));
        // Once reported closed (what `NotificationServer::emit_closed` does) it is unknown.
        iface.live.lock().unwrap().remove(&id);
        assert!(iface.close_notification(id).is_err());
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn notify_picks_up_the_image_and_capabilities_say_so() {
        let (tx, rx) = mpsc::channel();
        let sink: EventSink = Arc::new(move |e| {
            let _ = tx.send(e);
        });
        let iface = Interface {
            sink,
            next_id: Arc::new(AtomicU32::new(1)),
            live: LiveIds::default(),
        };
        let caps = iface.get_capabilities();
        assert!(caps.contains(&"icon-static"));
        assert!(!caps.contains(&"body-images"));
        iface.notify(
            "app",
            0,
            "mail-unread",
            "s",
            "b",
            vec![],
            HashMap::new(),
            -1,
        );
        let Ok(ServerEvent::New(n)) = rx.try_recv() else {
            panic!("no notification");
        };
        assert_eq!(
            n.image,
            Some(crate::image::NotifImage::Ref("mail-unread".into()))
        );
    }

    #[test]
    fn strips_markup() {
        assert_eq!(
            strip_markup("<b>bold</b> &amp; <a href='x'>link</a>"),
            "bold & link"
        );
        assert_eq!(
            strip_markup("&amp;quot; &amp;apos; &amp;lt;"),
            "&quot; &apos; &lt;"
        );
    }

    #[test]
    fn stray_angle_brackets_are_text() {
        assert_eq!(strip_markup("if a < b then"), "if a < b then");
        assert_eq!(strip_markup("x<y and more"), "x<y and more");
        assert_eq!(strip_markup("I <3 you"), "I <3 you");
        assert_eq!(strip_markup("a <- b > c"), "a <- b > c");
        assert_eq!(strip_markup("1<2 <b>bold</b>"), "1<2 bold");
        assert_eq!(strip_markup("line<br/>next"), "linenext");
        assert_eq!(strip_markup("<img src=\"x.png\" alt=\"pic\"/>ok"), "ok");
    }

    #[test]
    fn decodes_numeric_entities() {
        assert_eq!(strip_markup("it&#39;s &#x2014; &#X41;"), "it's \u{2014} A");
        assert_eq!(strip_markup("&#xZZ; &bogus; a & b"), "&#xZZ; &bogus; a & b");
        assert_eq!(strip_markup("&amp;#39;"), "&#39;");
    }

    /// Spawns a private session bus, starts the server and sends a notification with
    /// `notify-send`, checking the event arrives and the name is owned.
    #[test]
    fn serves_notifications_on_a_private_bus() {
        if Command::new("dbus-daemon")
            .arg("--version")
            .output()
            .is_err()
            || Command::new("notify-send")
                .arg("--version")
                .output()
                .is_err()
        {
            eprintln!("skipping: dbus-daemon or notify-send not installed");
            return;
        }
        let dir = std::env::temp_dir().join(format!("edex-notif-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let addr = format!("unix:path={}/bus", dir.display());
        let mut daemon = Command::new("dbus-daemon")
            .args([
                "--session",
                "--nofork",
                "--nopidfile",
                &format!("--address={addr}"),
            ])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap();
        // Wait for the bus socket rather than a fixed delay: package builds run tests on busy
        // machines, where the daemon can take seconds to come up.
        let socket = dir.join("bus");
        let deadline = std::time::Instant::now() + Duration::from_secs(20);
        while !socket.exists() && std::time::Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(socket.exists(), "dbus-daemon did not create its socket");
        std::env::set_var("DBUS_SESSION_BUS_ADDRESS", &addr);

        let (tx, rx) = mpsc::channel();
        let sink: EventSink = Arc::new(move |e| {
            let _ = tx.send(e);
        });
        let server = NotificationServer::start(sink).unwrap();
        assert!(server.is_owner());
        let status = Command::new("notify-send")
            .args([
                "-a",
                "test-app",
                "-u",
                "critical",
                "-t",
                "0",
                "Hello",
                "<b>World</b>",
            ])
            .env("DBUS_SESSION_BUS_ADDRESS", &addr)
            .status()
            .unwrap();
        assert!(status.success());
        let ev = rx.recv_timeout(Duration::from_secs(20)).unwrap();
        match ev {
            ServerEvent::New(n) => {
                assert_eq!(n.app, "test-app");
                assert_eq!(n.summary, "Hello");
                assert_eq!(n.body, "World");
                assert_eq!(n.urgency, Urgency::Critical);
                assert_eq!(n.timeout_ms, Some(0));
                server.emit_closed(n.id, CLOSE_DISMISSED);
            }
            other => panic!("unexpected {other:?}"),
        }
        // A second server must fail to take the name.
        let sink2: EventSink = Arc::new(|_| {});
        assert!(NotificationServer::start(sink2).is_err());
        drop(server);
        let _ = daemon.kill();
        let _ = daemon.wait();
        let _ = std::fs::remove_dir_all(dir);
    }
}
