//! Client for the Aetheris app protocol, as a paired **desktop** device: pairing and token rotation,
//! threads and their events, writing, attachments, voice, the event stream and the device channel.
//!
//! Everything is blocking (run it on worker threads). Written from the protocol document
//! (`docs/protocol.md` of the Aetheris app) only.

pub mod admin;
mod client;
pub mod control;
pub mod secret;
pub mod sse;
pub mod timeline;
pub mod tree;

pub use client::Client;

use serde::{Deserialize, Deserializer, Serialize};
use serde_json::Value;

// ---------------------------------------------------------------------------------------------
// Errors
// ---------------------------------------------------------------------------------------------

/// What went wrong with a request.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// `401`: bad, expired or revoked token (the device was removed on the website).
    Unauthorized,
    /// `403`: the device lacks a scope (`scope` names it when the server said which).
    Forbidden { scope: Option<String> },
    /// `404`: unknown thread, question, attachment or request (or voice is off, for `tts`).
    NotFound,
    /// `409`: the state does not allow it; the server's `error` text.
    Conflict(String),
    /// Any other non-success status, with the server's `error` text (or the body).
    Http(u16, String),
    /// Could not connect, TLS failed, the connection broke, or the URL is unusable.
    Network(String),
    /// The response (or input) could not be understood.
    Parse(String),
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Unauthorized => write!(f, "not authorised (the token is invalid or expired)"),
            Error::Forbidden { scope: Some(s) } => write!(f, "this device lacks the {s} scope"),
            Error::Forbidden { scope: None } => write!(f, "forbidden"),
            Error::NotFound => write!(f, "not found"),
            Error::Conflict(m) => write!(f, "conflict: {m}"),
            Error::Http(code, m) if m.is_empty() => write!(f, "HTTP {code}"),
            Error::Http(code, m) => write!(f, "HTTP {code}: {m}"),
            Error::Network(m) => write!(f, "network error: {m}"),
            Error::Parse(m) => write!(f, "invalid response: {m}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

// ---------------------------------------------------------------------------------------------
// Instance URL
// ---------------------------------------------------------------------------------------------

fn is_loopback(host: &str) -> bool {
    matches!(host, "localhost" | "127.0.0.1" | "[::1]")
}

fn valid_host(host: &str) -> bool {
    if let Some(inner) = host.strip_prefix('[').and_then(|h| h.strip_suffix(']')) {
        return inner.parse::<std::net::Ipv6Addr>().is_ok();
    }
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.split('.').all(|label| {
        !label.is_empty()
            && label.len() <= 63
            && !label.starts_with('-')
            && !label.ends_with('-')
            && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    })
}

/// Normalises what the owner typed into an instance base URL: `"aetheris.example.com/"` →
/// `"https://aetheris.example.com"`. `https://` is always used, except that `http://` is kept for
/// `localhost`, `127.0.0.1` and `[::1]` (also chosen when such a host is typed without a scheme); an
/// `http://` URL for any other host is upgraded. A port and a path prefix are kept, trailing slashes,
/// query and fragment dropped. Empty input, other schemes, credentials and malformed hosts are errors.
pub fn normalise_url(input: &str) -> Result<String> {
    let bad = |why: &str| Error::Parse(format!("not an instance URL ({why}): {input:?}"));
    let s = input.trim();
    if s.is_empty() {
        return Err(bad("empty"));
    }
    if s.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(bad("contains spaces"));
    }
    let (scheme, rest) = match s.find("://") {
        Some(i) => {
            let scheme = s[..i].to_ascii_lowercase();
            if scheme != "https" && scheme != "http" {
                return Err(bad("only https:// is supported"));
            }
            (Some(scheme), &s[i + 3..])
        }
        None => (None, s),
    };
    let rest = rest.split(['?', '#']).next().unwrap_or("");
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], &rest[i..]),
        None => (rest, ""),
    };
    if authority.contains('@') {
        return Err(bad("credentials are not allowed"));
    }
    // Split host and port; IPv6 literals are bracketed.
    let (host, port) = if authority.starts_with('[') {
        match authority.find(']') {
            Some(end) => {
                let host = &authority[..=end];
                match &authority[end + 1..] {
                    "" => (host, None),
                    p => match p.strip_prefix(':') {
                        Some(p) => (host, Some(p)),
                        None => return Err(bad("malformed host")),
                    },
                }
            }
            None => return Err(bad("malformed host")),
        }
    } else {
        match authority.rsplit_once(':') {
            Some((h, p)) => (h, Some(p)),
            None => (authority, None),
        }
    };
    let host = host.to_ascii_lowercase();
    if !valid_host(&host) {
        return Err(bad("malformed host"));
    }
    let port = match port {
        None => None,
        Some(p) => match p.parse::<u16>() {
            Ok(n) if n > 0 && p.chars().all(|c| c.is_ascii_digit()) => Some(n),
            _ => return Err(bad("bad port")),
        },
    };
    let scheme = if is_loopback(&host) {
        scheme.unwrap_or_else(|| "http".into())
    } else {
        "https".into()
    };
    let path = path.trim_end_matches('/');
    if path.contains("//") {
        return Err(bad("malformed path"));
    }
    let mut out = format!("{scheme}://{host}");
    if let Some(p) = port {
        out.push_str(&format!(":{p}"));
    }
    out.push_str(path);
    Ok(out)
}

/// Parses a pairing link (`aetheris://pair?server=<PUBLIC_URL>&code=<code>`, the Devices page's QR)
/// into the normalised server URL and the code.
pub fn parse_pair_link(link: &str) -> Option<(String, String)> {
    let query = link.trim().strip_prefix("aetheris://pair?")?;
    let mut server = None;
    let mut code = None;
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        let v = client::percent_decode(v);
        match k {
            "server" => server = Some(v),
            "code" => code = Some(v),
            _ => {}
        }
    }
    let server = normalise_url(&server?).ok()?;
    let code = code.filter(|c| !c.is_empty())?;
    Some((server, code))
}

// ---------------------------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------------------------

fn null_as_default<'de, D, T>(d: D) -> std::result::Result<T, D::Error>
where
    D: Deserializer<'de>,
    T: Default + Deserialize<'de>,
{
    Ok(Option::<T>::deserialize(d)?.unwrap_or_default())
}

/// A string, or a number written as its decimal text (the server's device ids are integers).
fn string_or_number<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<String, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::String(s)) => s,
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    })
}

fn lenient_u64<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<Option<u64>, D::Error> {
    Ok(match Option::<Value>::deserialize(d)? {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    })
}

/// The instance, from `GET /api/instance` (or the `instance` of a pairing; `version` is then empty).
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Instance {
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub url: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub version: String,
}

/// This device as the server knows it.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct DeviceInfo {
    /// The server sends an integer; kept as text so either form works.
    #[serde(default, deserialize_with = "string_or_number")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub scopes: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub caps: Vec<String>,
    /// Unix seconds when the token stops working, or `None` (never).
    #[serde(default)]
    pub expires_at: Option<f64>,
}

/// The result of pairing.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct Paired {
    pub token: String,
    pub device: DeviceInfo,
    #[serde(default)]
    pub instance: Instance,
}

/// Something that happened in a thread. `id` is present on persisted events only (live deltas have
/// none); `turn` groups the events of one turn.
#[derive(Clone, Debug, serde::Deserialize, serde::Serialize, PartialEq)]
pub struct Event {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id: Option<u64>,
    pub ts: f64,
    pub thread: String,
    pub kind: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub turn: Option<String>,
    #[serde(default)]
    pub data: serde_json::Value,
}

impl Event {
    /// Whether the event is stored and replayed (it has an id).
    pub fn is_persisted(&self) -> bool {
        self.id.is_some()
    }
}

/// A project's worker. Unknown `state`s are to be treated like `idle`.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Worker {
    #[serde(default, deserialize_with = "string_or_number")]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub kind: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub state: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub activity: String,
    /// What the worker was asked to do (newer servers).
    #[serde(default, deserialize_with = "null_as_default")]
    pub task: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub turns: u64,
    #[serde(default, deserialize_with = "null_as_default")]
    pub steps: u64,
    #[serde(default)]
    pub last_activity: Option<f64>,
    /// Background work: `{jobs, waiting_on: [...]}`.
    #[serde(default)]
    pub background: Option<Value>,
}

/// A conversation: `main` or `project:<key>`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(from = "RawThread")]
pub struct Thread {
    pub id: String,
    /// `main` or `project`.
    pub kind: String,
    pub title: String,
    pub project: Option<String>,
    pub worker: Option<Worker>,
    pub paused: bool,
    pub pending_questions: u32,
    pub archived: bool,
    /// The newest event's preview line (`last.preview`).
    pub last_preview: Option<String>,
    /// The weekly usage object (on `main`, newer servers only).
    pub usage: Option<serde_json::Value>,
    /// The newest event: its time and id (unread marks).
    pub last_ts: Option<f64>,
    pub last_event_id: Option<u64>,
    /// The project's working directory (projects).
    pub cwd: Option<String>,
    /// A group room (`kind: "group"`, id `group:<gid>`; the owner's browser, or `?rooms=1`).
    pub group: Option<GroupInfo>,
    /// The project's one status tag, computed by the server (projects on newer servers).
    pub status: Option<ThreadStatus>,
    /// The owner's sidebar folder of a project (top folder first), as the web app groups it.
    pub folder: Option<FolderRef>,
    /// Guests this project is shared with ("shared with Andrew").
    pub shared_with: Vec<String>,
    /// How an archived project was archived: `done` or `later` ("saved for later").
    pub archive: Option<String>,
}

/// A project's folder in the owner's sidebar: the folder's id and the chain from the top folder
/// down (`path` names, `ids` ids).
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct FolderRef {
    #[serde(default)]
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub path: Vec<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub ids: Vec<String>,
}

/// A project's status tag as the server computes it (`status` on a thread): the app shows
/// `label`, colours it by `tone` and shows `detail` on a click; it never computes its own.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct ThreadStatus {
    /// `working`, `between`, `restarting`, `awaiting`, `scheduled`, `watching`, `reviewing`,
    /// `blocked`, `archived`, `alert`, … (new kinds may appear: render label and tone as given).
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub detail: String,
    /// `ok`, `info`, `warn`, `muted` or `danger`.
    #[serde(default)]
    pub tone: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub alert: bool,
}

/// A group room's shape in the thread list.
#[derive(Clone, Debug, Default, PartialEq, Deserialize)]
pub struct GroupInfo {
    #[serde(default, deserialize_with = "null_as_default")]
    pub agents: Vec<String>,
    #[serde(default)]
    pub default_agent: Option<String>,
    #[serde(default)]
    pub parent_id: Option<String>,
    #[serde(default, deserialize_with = "null_as_default")]
    pub members: Vec<String>,
}

#[derive(Deserialize)]
struct RawLast {
    #[serde(default)]
    preview: Option<String>,
    #[serde(default)]
    ts: Option<f64>,
    #[serde(default, deserialize_with = "lenient_u64")]
    event_id: Option<u64>,
}

#[derive(Deserialize)]
struct RawThread {
    id: String,
    #[serde(default)]
    kind: Option<String>,
    #[serde(default)]
    title: Option<String>,
    #[serde(default)]
    project: Option<String>,
    #[serde(default)]
    worker: Option<Worker>,
    #[serde(default, deserialize_with = "null_as_default")]
    paused: bool,
    #[serde(default, deserialize_with = "lenient_u64")]
    pending_questions: Option<u64>,
    #[serde(default, deserialize_with = "null_as_default")]
    archived: bool,
    #[serde(default)]
    last: Option<RawLast>,
    #[serde(default)]
    usage: Option<Value>,
    #[serde(default)]
    cwd: Option<String>,
    #[serde(default)]
    group: Option<GroupInfo>,
    // Lenient: a malformed status drops the tag, not the whole thread list.
    #[serde(default)]
    status: Option<Value>,
    #[serde(default)]
    folder: Option<Value>,
    #[serde(default)]
    shared_with: Option<Value>,
    #[serde(default)]
    archive: Option<Value>,
}

impl From<RawThread> for Thread {
    fn from(r: RawThread) -> Self {
        let kind = r.kind.filter(|k| !k.is_empty()).unwrap_or_else(|| {
            if r.id.starts_with("project:") {
                "project".into()
            } else {
                r.id.clone()
            }
        });
        let title = r
            .title
            .filter(|t| !t.is_empty())
            .or_else(|| r.project.clone())
            .unwrap_or_else(|| r.id.clone());
        Thread {
            id: r.id,
            kind,
            title,
            project: r.project,
            worker: r.worker,
            paused: r.paused,
            pending_questions: r.pending_questions.unwrap_or(0).min(u32::MAX as u64) as u32,
            archived: r.archived,
            last_ts: r.last.as_ref().and_then(|l| l.ts),
            last_event_id: r.last.as_ref().and_then(|l| l.event_id),
            last_preview: r.last.and_then(|l| l.preview),
            usage: r.usage.filter(|u| !u.is_null()),
            cwd: r.cwd.filter(|c| !c.is_empty()),
            group: r.group,
            status: r
                .status
                .and_then(|v| serde_json::from_value::<ThreadStatus>(v).ok())
                .filter(|st| !st.label.is_empty()),
            folder: r
                .folder
                .and_then(|v| serde_json::from_value::<FolderRef>(v).ok())
                .filter(|f| !f.ids.is_empty() && f.ids.len() == f.path.len()),
            shared_with: r
                .shared_with
                .and_then(|v| serde_json::from_value::<Vec<String>>(v).ok())
                .unwrap_or_default(),
            archive: r
                .archive
                .and_then(|v| v.as_str().map(str::to_string))
                .filter(|a| !a.is_empty()),
        }
    }
}

/// An uploaded image or document.
#[derive(Clone, Debug, Default, PartialEq, Deserialize, Serialize)]
pub struct Attachment {
    pub id: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub name: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub mime: String,
    #[serde(default, deserialize_with = "null_as_default")]
    pub size: u64,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
}

impl Attachment {
    /// Images show inline; everything else is a document chip.
    pub fn is_image(&self) -> bool {
        self.mime.starts_with("image/")
    }
}

/// What Aetheris asks of this device over the channel.
#[derive(Clone, Debug, PartialEq, Deserialize, Serialize)]
pub struct DeviceRequest {
    pub rid: String,
    /// `exec`, `open_url`, `screenshot`, `clipboard` or `notify`.
    pub action: String,
    #[serde(default)]
    pub args: serde_json::Value,
    #[serde(default, deserialize_with = "null_as_default")]
    pub reason: String,
    /// Seconds Aetheris waits (default 300).
    #[serde(default = "default_timeout", deserialize_with = "lenient_timeout")]
    pub timeout: u64,
}

fn default_timeout() -> u64 {
    300
}

fn lenient_timeout<'de, D: Deserializer<'de>>(d: D) -> std::result::Result<u64, D::Error> {
    Ok(lenient_u64(d)?.unwrap_or(300))
}

/// An event on the device channel.
#[derive(Clone, Debug, PartialEq)]
pub enum ChannelEvent {
    /// First event: what may actually be asked (`actions`) and the device's scopes.
    Hello {
        actions: Vec<String>,
        scopes: Vec<String>,
    },
    Request(DeviceRequest),
    /// Aetheris stopped waiting: close the card, don't run it any more.
    Cancel {
        rid: String,
    },
    /// Who the owner is using right now: sent when the channel opens and whenever this device's
    /// `hold` changes.
    Presence(Presence),
}

/// The presence answer (`POST`/`GET /api/device/presence`, and the channel's `presence` event).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Presence {
    /// Another client is active: hold this client's own notifications until `held_until`.
    pub hold: bool,
    /// Unix seconds.
    pub held_until: Option<u64>,
    /// Until when this caller's heartbeats hold the others (unix seconds).
    pub pushes_held_until: Option<f64>,
    pub active: Vec<PresenceEntry>,
}

/// One active client in a [`Presence`] answer.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PresenceEntry {
    pub client: String,
    /// The device kind, or `browser`.
    pub kind: String,
    pub device_id: Option<i64>,
    /// This caller's own entry.
    pub is_self: bool,
    pub until: Option<u64>,
}

impl Presence {
    /// Whether to hold a notification at unix time `now`: `hold`, and `held_until` not passed.
    pub fn holds_at(&self, now: u64) -> bool {
        self.hold && self.held_until.is_none_or(|u| now < u)
    }
}

fn lenient_bool(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Bool(b)) => *b,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f != 0.0),
        Some(Value::String(s)) => {
            matches!(s.trim().to_ascii_lowercase().as_str(), "true" | "1" | "yes")
        }
        _ => false,
    }
}

fn lenient_u64_of(v: Option<&Value>) -> Option<u64> {
    match v {
        Some(Value::Number(n)) => n
            .as_u64()
            .or_else(|| n.as_f64().filter(|f| *f >= 0.0).map(|f| f.round() as u64)),
        Some(Value::String(s)) => s
            .trim()
            .parse::<f64>()
            .ok()
            .filter(|f| *f >= 0.0)
            .map(|f| f.round() as u64),
        _ => None,
    }
}

fn lenient_f64_of(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn lenient_i64_of(v: Option<&Value>) -> Option<i64> {
    match v {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_f64().map(|f| f.round() as i64)),
        Some(Value::String(s)) => s.trim().parse().ok(),
        _ => None,
    }
}

fn text_of(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

/// Parses a presence answer leniently: missing or odd fields fall back (`hold` false, no times,
/// no entries). `None` only when it is not a JSON object.
pub fn parse_presence(v: &Value) -> Option<Presence> {
    let o = v.as_object()?;
    let active = o
        .get("active")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter(|e| e.is_object())
                .map(|e| PresenceEntry {
                    client: text_of(e.get("client")),
                    kind: text_of(e.get("kind")),
                    device_id: lenient_i64_of(e.get("device_id")),
                    is_self: lenient_bool(e.get("self")),
                    until: lenient_u64_of(e.get("until")),
                })
                .collect()
        })
        .unwrap_or_default();
    Some(Presence {
        hold: lenient_bool(o.get("hold")),
        held_until: lenient_u64_of(o.get("held_until")),
        pushes_held_until: lenient_f64_of(o.get("pushes_held_until")),
        active,
    })
}

/// The answer to a [`DeviceRequest`] (`POST /api/device/results`). `None` fields are left out.
#[derive(Clone, Debug, Default, PartialEq, Serialize)]
pub struct DeviceResult {
    pub rid: String,
    /// `approved`, `denied` or `error`.
    pub status: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub output: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stderr: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub attachment: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pattern: Option<String>,
}

// ---------------------------------------------------------------------------------------------
// Parsing helpers (shared by the client and tests)
// ---------------------------------------------------------------------------------------------

/// Parses one event's JSON (an SSE `data` payload or an element of `events`).
pub fn parse_event(data: &str) -> Result<Event> {
    serde_json::from_str(data).map_err(|e| Error::Parse(format!("event: {e}")))
}

fn strings(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|s| s.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default()
}

/// Parses a device channel SSE event (`event:` name and `data`). `None` for unknown kinds or
/// malformed payloads (they are skipped).
pub fn parse_channel_event(event: &str, data: &str) -> Option<ChannelEvent> {
    let v: Value = serde_json::from_str(data).ok()?;
    let kind = v
        .get("kind")
        .and_then(Value::as_str)
        .filter(|k| !k.is_empty())
        .unwrap_or(event);
    let body = v.get("data").cloned().unwrap_or(Value::Null);
    match kind {
        "hello" => {
            let device = body.get("device");
            Some(ChannelEvent::Hello {
                actions: strings(device.and_then(|d| d.get("actions"))),
                scopes: strings(device.and_then(|d| d.get("scopes"))),
            })
        }
        "request" => serde_json::from_value::<DeviceRequest>(body)
            .ok()
            .filter(|r| !r.rid.is_empty())
            .map(ChannelEvent::Request),
        "cancel" => body
            .get("rid")
            .and_then(Value::as_str)
            .map(|rid| ChannelEvent::Cancel { rid: rid.into() }),
        "presence" => parse_presence(&body).map(ChannelEvent::Presence),
        _ => None,
    }
}

// ---------------------------------------------------------------------------------------------
// Turn summary
// ---------------------------------------------------------------------------------------------

fn plural(n: u64, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

fn duration(secs: f64) -> String {
    let s = (secs.round() as u64).max(1);
    if s < 60 {
        format!("{s} s")
    } else if s.is_multiple_of(60) {
        format!("{} min", s / 60)
    } else {
        format!("{} min {} s", s / 60, s % 60)
    }
}

fn num(v: &Value, key: &str) -> f64 {
    match v.get(key) {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::String(s)) => s.trim().parse().unwrap_or(0.0),
        _ => 0.0,
    }
    .max(0.0)
}

/// The collapsed line for a finished turn, from its `turn_end` data (the event's `data` object, or
/// the whole event, whose `data` is then used):
/// `"Thought for 12 s, ran 3 tool calls and 1 bash script"`. Zero parts are left out ("Thought for
/// 4 s", "Ran 1 tool call"); a turn with neither says how long it took ("Finished in 3 s"). An
/// `error` or `interrupted` status is appended ("… · interrupted").
pub fn turn_summary(turn_end: &serde_json::Value) -> String {
    let d = match turn_end.get("data") {
        Some(inner) if inner.is_object() && turn_end.get("kind").is_some() => inner,
        _ => turn_end,
    };
    let thinking = num(d, "thinking_seconds");
    let tools = num(d, "tool_calls").round() as u64;
    let bash = num(d, "bash_calls").round() as u64;
    let seconds = num(d, "seconds");

    let mut calls = Vec::new();
    if tools > 0 {
        calls.push(plural(tools, "tool call", "tool calls"));
    }
    if bash > 0 {
        calls.push(plural(bash, "bash script", "bash scripts"));
    }
    let calls = calls.join(" and ");

    let mut line = match (thinking > 0.0, calls.is_empty()) {
        (true, false) => format!("Thought for {}, ran {calls}", duration(thinking)),
        (true, true) => format!("Thought for {}", duration(thinking)),
        (false, false) => format!("Ran {calls}"),
        (false, true) if seconds > 0.0 => format!("Finished in {}", duration(seconds)),
        (false, true) => "Finished".to_string(),
    };
    match d.get("status").and_then(Value::as_str) {
        Some("error") => line.push_str(" · error"),
        Some("interrupted") => line.push_str(" · interrupted"),
        _ => {}
    }
    line
}

#[cfg(test)]
mod tests;
