//! Where texts come from: one [`MessageSource`] trait, two engines (PLAN §1.2).
//!
//! - [`GoogleSource`]: Google Messages pairing through the `edex-link-gm` sidecar (full SMS, RCS,
//!   MMS, reactions, read state).
//! - [`PhoneSource`]: the phone's own SMS database over the eDEX Link session (PROTOCOL §9.3;
//!   GitHub build of the launcher only), attachments by `file.get` (§9.6).
//!
//! Both speak the same records ([`Conversation`], [`Msg`]); the texts hub caches them and serves
//! the `texts.*` control commands, so the shell never knows which engine is in use.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::path::PathBuf;
use std::pin::Pin;
use std::time::Duration;

use anyhow::{anyhow, bail, Context};
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{json, Value};
use tokio::sync::{mpsc, oneshot, watch, Mutex};

use crate::texts::Texts;
use crate::Ev;

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SourceKind {
    Google,
    Phone,
}

impl SourceKind {
    pub fn as_str(self) -> &'static str {
        match self {
            SourceKind::Google => "google",
            SourceKind::Phone => "phone",
        }
    }

    pub fn parse(s: &str) -> Option<SourceKind> {
        match s {
            "google" => Some(SourceKind::Google),
            "phone" => Some(SourceKind::Phone),
            _ => None,
        }
    }
}

/// Google Messages says `unread: true|false`, the phone a count.
fn unread_any<'de, D: Deserializer<'de>>(d: D) -> Result<u32, D::Error> {
    Ok(match Value::deserialize(d)? {
        Value::Bool(b) => b as u32,
        Value::Number(n) => n.as_u64().unwrap_or(0) as u32,
        _ => 0,
    })
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Conversation {
    pub id: String,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub snippet: String,
    #[serde(default)]
    pub time: i64,
    #[serde(default, deserialize_with = "unread_any")]
    pub unread: u32,
    #[serde(default)]
    pub rcs: bool,
    #[serde(default)]
    pub group: bool,
    #[serde(default)]
    pub addresses: Vec<String>,
    #[serde(default)]
    pub names: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub id: String,
    #[serde(default)]
    pub mime: String,
    #[serde(default)]
    pub size: u64,
    #[serde(default)]
    pub name: String,
    /// The local copy (under `<state>/attachments/`), once downloaded.
    #[serde(default)]
    pub path: Option<String>,
    /// Google Messages' media key (base64); never published.
    #[serde(default, skip_serializing)]
    pub key: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Reaction {
    pub emoji: String,
    #[serde(default)]
    pub count: u32,
    #[serde(default)]
    pub from_me: bool,
}

/// One message, the same shape from both engines.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Msg {
    pub id: String,
    /// Our own sends through Google: the temporary id it had before the real one.
    #[serde(default)]
    pub tmp_id: String,
    pub conversation: String,
    #[serde(default)]
    pub from_me: bool,
    /// Participant id (Google) or address (phone).
    #[serde(default)]
    pub sender: String,
    #[serde(default)]
    pub sender_name: String,
    #[serde(default)]
    pub text: String,
    /// Unix ms.
    #[serde(default)]
    pub time: i64,
    /// Source timestamp for history cursors (Google: µs); not published.
    #[serde(default, skip_serializing)]
    pub ts: i64,
    /// `received` | `sending` | `sent` | `delivered` | `read` | `failed` | `deleted`
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    #[serde(default)]
    pub reactions: Vec<Reaction>,
    /// Filled on events only (not cached).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub conversation_name: String,
}

/// The page boundary: messages strictly older than this one.
#[derive(Debug, Clone, PartialEq)]
pub struct Before {
    pub time: i64,
    pub id: String,
    pub ts: i64,
}

#[derive(Debug, Clone, Default)]
pub struct Page {
    pub messages: Vec<Msg>,
    pub more: bool,
}

#[derive(Debug, Clone, Default)]
pub struct Outgoing {
    pub conversation: Option<String>,
    /// Recipients: a new conversation (`to`), or the phone's addresses for `conversation`.
    pub to: Vec<String>,
    pub text: String,
    pub attachments: Vec<PathBuf>,
}

pub trait MessageSource: Send + Sync {
    fn kind(&self) -> SourceKind;
    fn conversations(&self, limit: u32) -> BoxFut<'_, anyhow::Result<Vec<Conversation>>>;
    fn messages(
        &self,
        conversation: String,
        limit: u32,
        before: Option<Before>,
    ) -> BoxFut<'_, anyhow::Result<Page>>;
    /// Sends; answers `{ok, …}` and, when the engine returns it at once, the message itself.
    fn send(&self, out: Outgoing) -> BoxFut<'_, anyhow::Result<(Value, Option<Msg>)>>;
    fn read(&self, conversation: String, last: Option<String>) -> BoxFut<'_, anyhow::Result<()>>;
    fn react(
        &self,
        conversation: String,
        message: String,
        emoji: String,
        remove: bool,
    ) -> BoxFut<'_, anyhow::Result<()>>;
    /// Fetch an attachment to `dest`.
    fn download(&self, att: Attachment, dest: PathBuf) -> BoxFut<'_, anyhow::Result<PathBuf>>;
}

/// Which engine serves texts. Google Messages whenever it is paired and working (or still
/// connecting, within the grace period); the phone's SMS database when Google is unpaired or has
/// been down past the grace period and the phone offers `texts`; Google again (cache only) when
/// nothing answers but Google is paired.
pub fn select(
    google_paired: bool,
    google_connected: bool,
    google_down_long: bool,
    phone_ready: bool,
) -> Option<SourceKind> {
    if google_paired && (google_connected || !google_down_long) {
        Some(SourceKind::Google)
    } else if phone_ready {
        Some(SourceKind::Phone)
    } else if google_paired {
        Some(SourceKind::Google)
    } else {
        None
    }
}

fn answer_ok(v: &Value) -> anyhow::Result<()> {
    if v["ok"] == true {
        Ok(())
    } else {
        Err(anyhow!(
            "{}",
            v["error"].as_str().unwrap_or("the request failed")
        ))
    }
}

// ---------------------------------------------------------------------------------------------
// Google Messages

/// (conversation, oldest message id of a page) -> (Google's cursor id, cursor timestamp).
type GoogleCursors = HashMap<(String, String), (String, i64)>;

#[derive(Clone)]
pub struct GoogleSource {
    pub texts: Texts,
    /// Google's own "next page" cursor per (conversation, oldest message id it answered). Its
    /// cursor ids are not always the oldest message's id, so paging uses what Google sent.
    pub cursors: std::sync::Arc<std::sync::Mutex<GoogleCursors>>,
}

impl GoogleSource {
    pub fn new(texts: Texts) -> GoogleSource {
        GoogleSource {
            texts,
            cursors: Default::default(),
        }
    }
}

impl MessageSource for GoogleSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Google
    }

    fn conversations(&self, limit: u32) -> BoxFut<'_, anyhow::Result<Vec<Conversation>>> {
        Box::pin(async move {
            let v = self
                .texts
                .request(json!({"cmd": "conversations", "limit": limit}))
                .await;
            answer_ok(&v)?;
            serde_json::from_value(v["items"].clone()).context("conversations")
        })
    }

    fn messages(
        &self,
        conversation: String,
        limit: u32,
        before: Option<Before>,
    ) -> BoxFut<'_, anyhow::Result<Page>> {
        Box::pin(async move {
            let mut cmd = json!({"cmd": "messages", "conversation": conversation, "limit": limit});
            if let Some(b) = before {
                if b.id.is_empty() {
                    bail!("Google Messages pages by message, not by time");
                }
                let known = self
                    .cursors
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .get(&(conversation.clone(), b.id.clone()))
                    .cloned();
                let (id, ts) = known
                    .unwrap_or_else(|| (b.id.clone(), if b.ts > 0 { b.ts } else { b.time * 1000 }));
                cmd["cursor_id"] = json!(id);
                cmd["cursor_ts"] = json!(ts);
            }
            let v = self.texts.request(cmd).await;
            answer_ok(&v)?;
            let messages: Vec<Msg> =
                serde_json::from_value(v["items"].clone()).context("messages")?;
            if let (Some(cid), Some(oldest)) = (
                v["cursor_id"].as_str(),
                messages.iter().min_by_key(|m| (m.time, m.id.clone())),
            ) {
                let ts = v["cursor_ts"].as_i64().unwrap_or(0);
                let mut cursors = self.cursors.lock().unwrap_or_else(|p| p.into_inner());
                // Only the latest page per thread matters; keep the map from growing forever.
                if cursors.len() >= 1024 {
                    cursors.clear();
                }
                cursors.insert((conversation, oldest.id.clone()), (cid.to_string(), ts));
            }
            Ok(Page {
                messages,
                more: v["more"] == true,
            })
        })
    }

    fn send(&self, out: Outgoing) -> BoxFut<'_, anyhow::Result<(Value, Option<Msg>)>> {
        Box::pin(async move {
            let v = self
                .texts
                .request(json!({"cmd": "send", "conversation": out.conversation,
                    "to": out.to.first(), "text": out.text, "attachments": out.attachments}))
                .await;
            Ok((v, None))
        })
    }

    fn read(&self, conversation: String, last: Option<String>) -> BoxFut<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let v = self
                .texts
                .request(json!({"cmd": "read", "conversation": conversation, "message": last}))
                .await;
            answer_ok(&v)
        })
    }

    fn react(
        &self,
        conversation: String,
        message: String,
        emoji: String,
        remove: bool,
    ) -> BoxFut<'_, anyhow::Result<()>> {
        Box::pin(async move {
            let v = self
                .texts
                .request(json!({"cmd": "react", "conversation": conversation,
                    "message": message, "emoji": emoji, "remove": remove}))
                .await;
            answer_ok(&v)
        })
    }

    fn download(&self, att: Attachment, dest: PathBuf) -> BoxFut<'_, anyhow::Result<PathBuf>> {
        Box::pin(async move {
            let Some(key) = att.key.filter(|k| !k.is_empty()) else {
                bail!("no media key for this attachment");
            };
            let v = self
                .texts
                .request(json!({"cmd": "download", "media_id": att.id, "key": key, "path": dest}))
                .await;
            answer_ok(&v)?;
            Ok(dest)
        })
    }
}

// ---------------------------------------------------------------------------------------------
// The phone's SMS database (§9.3)

#[derive(Default)]
struct Waiters {
    threads: VecDeque<oneshot::Sender<Value>>,
    messages: HashMap<String, VecDeque<oneshot::Sender<Value>>>,
    sends: HashMap<String, oneshot::Sender<Value>>,
    files: HashMap<String, oneshot::Sender<Result<PathBuf, String>>>,
}

/// Talks `text.*` to the phone through the manager (`send` / `file.get` / `file.send` control
/// commands); the hub feeds the phone's answers back through [`PhoneSource::on_event`].
pub struct PhoneSource {
    tx: mpsc::Sender<Ev>,
    ready: watch::Receiver<bool>,
    waiters: Mutex<Waiters>,
    timeout: Duration,
    file_timeout: Duration,
}

/// What a phone event meant for the hub. (Short-lived, one at a time: the size gap between
/// variants doesn't matter.)
#[allow(clippy::large_enum_variant)]
pub enum PhoneEvent {
    /// `text.received`: a new message (or one sent from the phone).
    Received(Msg),
    Other,
}

pub fn phone_message(m: &link_proto::TextMessage) -> Msg {
    Msg {
        id: m.id.clone(),
        tmp_id: String::new(),
        conversation: m.thread.clone(),
        from_me: m.from_me,
        sender: m.address.clone(),
        sender_name: String::new(),
        text: m.body.clone(),
        time: m.time,
        ts: m.time,
        status: m.status.clone(),
        attachments: m
            .attachments
            .iter()
            .map(|a| Attachment {
                id: a.id.clone(),
                mime: a.mime.clone(),
                size: a.size,
                name: a.name.clone(),
                path: None,
                key: None,
            })
            .collect(),
        reactions: vec![],
        conversation_name: String::new(),
    }
}

pub fn phone_thread(t: &link_proto::Thread) -> Conversation {
    let name = if !t.names.iter().all(String::is_empty) && !t.names.is_empty() {
        t.names
            .iter()
            .zip(t.addresses.iter())
            .map(|(n, a)| if n.is_empty() { a.clone() } else { n.clone() })
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        t.addresses.join(", ")
    };
    Conversation {
        id: t.id.clone(),
        name,
        snippet: t.snippet.clone(),
        time: t.time,
        unread: t.unread,
        rcs: false,
        group: t.addresses.len() > 1,
        addresses: t.addresses.clone(),
        names: t.names.clone(),
    }
}

impl PhoneSource {
    pub fn new(tx: mpsc::Sender<Ev>, ready: watch::Receiver<bool>) -> PhoneSource {
        PhoneSource {
            tx,
            ready,
            waiters: Mutex::default(),
            timeout: Duration::from_secs(30),
            file_timeout: Duration::from_secs(300),
        }
    }

    pub fn with_timeout(mut self, t: Duration) -> PhoneSource {
        self.timeout = t;
        self
    }

    pub fn ready(&self) -> bool {
        *self.ready.borrow()
    }

    pub fn ready_watch(&self) -> watch::Receiver<bool> {
        self.ready.clone()
    }

    async fn control(&self, req: Value) -> anyhow::Result<Value> {
        let (tx, rx) = oneshot::channel();
        self.tx
            .send(Ev::Control { req, reply: tx })
            .await
            .map_err(|_| anyhow!("daemon stopping"))?;
        let v = rx.await.map_err(|_| anyhow!("daemon stopping"))?;
        answer_ok(&v)?;
        Ok(v)
    }

    async fn to_phone(&self, t: &str, b: Value) -> anyhow::Result<()> {
        if !self.ready() {
            bail!("the phone is not connected");
        }
        self.control(json!({"cmd": "send", "t": t, "b": b})).await?;
        Ok(())
    }

    async fn wait<T>(&self, rx: oneshot::Receiver<T>, t: Duration) -> anyhow::Result<T> {
        match tokio::time::timeout(t, rx).await {
            Ok(Ok(v)) => Ok(v),
            _ => Err(anyhow!("no answer from the phone")),
        }
    }

    /// A phone or file event from the daemon's event bus.
    pub async fn on_event(&self, e: &Value) -> PhoneEvent {
        match e["event"].as_str().unwrap_or_default() {
            "phone" => {}
            "file.fetched" => {
                if let Some(x) = e["xfer_id"].as_str() {
                    if let Some(w) = self.waiters.lock().await.files.remove(x) {
                        let _ = w.send(Ok(PathBuf::from(e["path"].as_str().unwrap_or_default())));
                    }
                }
                return PhoneEvent::Other;
            }
            "file.failed" | "file.cancelled" => {
                if let Some(x) = e["xfer_id"].as_str() {
                    if let Some(w) = self.waiters.lock().await.files.remove(x) {
                        let _ = w.send(Err(e["error"].as_str().unwrap_or("failed").to_string()));
                    }
                }
                return PhoneEvent::Other;
            }
            _ => return PhoneEvent::Other,
        }
        let b = &e["b"];
        match e["t"].as_str().unwrap_or_default() {
            "text.threads" => {
                if let Some(w) = self.waiters.lock().await.threads.pop_front() {
                    let _ = w.send(b.clone());
                }
            }
            "text.messages" => {
                let thread = b["thread"].as_str().unwrap_or_default().to_string();
                let mut g = self.waiters.lock().await;
                if let Some(w) = g.messages.get_mut(&thread).and_then(VecDeque::pop_front) {
                    let _ = w.send(b.clone());
                }
                g.messages.retain(|_, q| !q.is_empty());
            }
            "text.send.result" => {
                let id = b["client_id"].as_str().unwrap_or_default().to_string();
                if let Some(w) = self.waiters.lock().await.sends.remove(&id) {
                    let _ = w.send(b.clone());
                }
            }
            "text.received" => {
                if let Ok(r) = serde_json::from_value::<link_proto::TextReceived>(b.clone()) {
                    return PhoneEvent::Received(phone_message(&r.message));
                }
            }
            _ => {}
        }
        PhoneEvent::Other
    }
}

impl MessageSource for PhoneSource {
    fn kind(&self) -> SourceKind {
        SourceKind::Phone
    }

    fn conversations(&self, limit: u32) -> BoxFut<'_, anyhow::Result<Vec<Conversation>>> {
        Box::pin(async move {
            let (tx, rx) = oneshot::channel();
            self.waiters.lock().await.threads.push_back(tx);
            self.to_phone("text.threads.get", json!({"before": null, "limit": limit}))
                .await?;
            let b = self.wait(rx, self.timeout).await?;
            let t: link_proto::Threads = serde_json::from_value(b).context("text.threads")?;
            Ok(t.threads.iter().map(phone_thread).collect())
        })
    }

    fn messages(
        &self,
        conversation: String,
        limit: u32,
        before: Option<Before>,
    ) -> BoxFut<'_, anyhow::Result<Page>> {
        Box::pin(async move {
            let (tx, rx) = oneshot::channel();
            self.waiters
                .lock()
                .await
                .messages
                .entry(conversation.clone())
                .or_default()
                .push_back(tx);
            self.to_phone(
                "text.messages.get",
                json!({"thread": conversation, "before": before.map(|b| b.time), "limit": limit}),
            )
            .await?;
            let b = self.wait(rx, self.timeout).await?;
            let m: link_proto::Messages = serde_json::from_value(b).context("text.messages")?;
            Ok(Page {
                messages: m.messages.iter().map(phone_message).collect(),
                more: m.more,
            })
        })
    }

    fn send(&self, out: Outgoing) -> BoxFut<'_, anyhow::Result<(Value, Option<Msg>)>> {
        Box::pin(async move {
            if out.to.is_empty() {
                bail!("no recipient");
            }
            // Attachments go first as files; text.send names them by xfer_id.
            let mut xfers = Vec::new();
            for p in &out.attachments {
                let v = self
                    .control(json!({"cmd": "file.send", "path": p}))
                    .await
                    .with_context(|| format!("attachment {}", p.display()))?;
                xfers.push(v["xfer_id"].as_str().unwrap_or_default().to_string());
            }
            let client_id = format!("c-{}", crate::store::random_hex(8));
            let (tx, rx) = oneshot::channel();
            self.waiters
                .lock()
                .await
                .sends
                .insert(client_id.clone(), tx);
            self.to_phone(
                "text.send",
                json!({"client_id": client_id, "addresses": out.to, "body": out.text, "attachments": xfers}),
            )
            .await?;
            let wait = if xfers.is_empty() {
                self.timeout
            } else {
                self.file_timeout
            };
            let b = self.wait(rx, wait).await?;
            let r: link_proto::TextSendResult =
                serde_json::from_value(b).context("text.send.result")?;
            let msg = r.message.as_ref().map(phone_message);
            let conv = msg
                .as_ref()
                .map(|m| m.conversation.clone())
                .or(out.conversation);
            Ok((
                json!({"ok": r.ok, "error": r.error, "client_id": client_id, "conversation": conv,
                       "status": if r.ok { "SUCCESS" } else { "FAILED" }}),
                msg,
            ))
        })
    }

    fn read(&self, conversation: String, _last: Option<String>) -> BoxFut<'_, anyhow::Result<()>> {
        Box::pin(async move {
            self.to_phone("text.read", json!({"thread": conversation}))
                .await
        })
    }

    fn react(&self, _: String, _: String, _: String, _: bool) -> BoxFut<'_, anyhow::Result<()>> {
        Box::pin(async { bail!("reactions need Google Messages") })
    }

    fn download(&self, att: Attachment, dest: PathBuf) -> BoxFut<'_, anyhow::Result<PathBuf>> {
        Box::pin(async move {
            if !self.ready() {
                bail!("the phone is not connected");
            }
            let xfer = crate::store::random_hex(16);
            let (tx, rx) = oneshot::channel();
            self.waiters.lock().await.files.insert(xfer.clone(), tx);
            if let Err(e) = self
                .control(json!({"cmd": "file.get", "ref": att.id, "dest": dest, "xfer_id": xfer}))
                .await
            {
                self.waiters.lock().await.files.remove(&xfer);
                return Err(e);
            }
            match self.wait(rx, self.file_timeout).await {
                Ok(Ok(p)) => Ok(p),
                Ok(Err(e)) => Err(anyhow!("attachment transfer failed: {e}")),
                Err(e) => {
                    self.waiters.lock().await.files.remove(&xfer);
                    Err(e)
                }
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn source_selection() {
        use SourceKind::*;
        // Google paired and up: Google, even with the phone's SMS database available.
        assert_eq!(select(true, true, false, true), Some(Google));
        // Google still connecting (grace period): stay on Google.
        assert_eq!(select(true, false, false, true), Some(Google));
        // Google down for long and the phone offers texts: fall back to the phone.
        assert_eq!(select(true, false, true, true), Some(Phone));
        // Not paired with Google: the phone.
        assert_eq!(select(false, false, false, true), Some(Phone));
        // Nothing answers: Google's cache if paired, else nothing.
        assert_eq!(select(true, false, true, false), Some(Google));
        assert_eq!(select(false, false, false, false), None);
    }

    #[test]
    fn records_parse_from_both_engines() {
        let c: Conversation =
            serde_json::from_value(json!({"id": "1", "name": "Sam", "unread": true, "rcs": true}))
                .unwrap();
        assert_eq!(c.unread, 1);
        let t = link_proto::Thread {
            id: "7".into(),
            addresses: vec!["+1555".into(), "+1666".into()],
            names: vec!["Sam".into(), String::new()],
            snippet: "hi".into(),
            time: 5,
            unread: 2,
        };
        let c = phone_thread(&t);
        assert_eq!(c.name, "Sam, +1666");
        assert!(c.group);
        // The media key is never published.
        let m: Msg = serde_json::from_value(json!({"id": "m", "conversation": "1",
            "attachments": [{"id": "a", "mime": "image/png", "key": "c2VjcmV0"}]}))
        .unwrap();
        assert_eq!(m.attachments[0].key.as_deref(), Some("c2VjcmV0"));
        let out = serde_json::to_value(&m).unwrap();
        assert!(out["attachments"][0].get("key").is_none());
        assert!(out["attachments"][0]["path"].is_null());
    }
}
