//! The blocking HTTP client (ureq, rustls).

use std::io::Read;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use ureq::http::Response;
use ureq::Body;

use crate::sse::{SseEvent, SseParser};
use crate::{
    parse_channel_event, parse_event, Attachment, ChannelEvent, DeviceInfo, DeviceResult, Error,
    Event, Instance, Paired, Presence, Result, Thread,
};

/// Per-read timeout on the SSE streams: the server pings every 15 s, so 20 s of silence means the
/// connection is dead.
pub const STREAM_READ_TIMEOUT: Duration = Duration::from_secs(20);
/// Per-read timeout on ordinary requests (speech-to-text can take a while).
const READ_TIMEOUT: Duration = Duration::from_secs(120);
const CONNECT_TIMEOUT: Duration = Duration::from_secs(15);
/// Largest body read into memory (attachments are capped at 10 MB, audio is small).
const MAX_BODY: u64 = 64 * 1024 * 1024;

/// A client for one instance, optionally authenticated with a device token.
#[derive(Clone)]
pub struct Client {
    base: String,
    token: Option<String>,
    agent: ureq::Agent,
    stream_agent: ureq::Agent,
}

impl std::fmt::Debug for Client {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Client")
            .field("base", &self.base)
            .field("token", &self.token.as_ref().map(|_| "<redacted>"))
            .finish()
    }
}

fn user_agent() -> String {
    format!("eDEX-DE/{}", env!("CARGO_PKG_VERSION"))
}

fn agent(read_timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .http_status_as_error(false)
        .user_agent(user_agent())
        .timeout_connect(Some(CONNECT_TIMEOUT))
        .timeout_per_read(Some(read_timeout))
        .timeout_per_write(Some(Duration::from_secs(60)))
        .build()
        .into()
}

/// Percent-encodes a path segment or query value (RFC 3986 unreserved characters pass through).
pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'.' | b'_' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

/// Decodes `%XX` escapes and `+` (as a space) in a query value.
pub(crate) fn percent_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                // Two hex digits exactly (`from_str_radix` would also take a sign: "%+1").
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3])
                    .ok()
                    .filter(|h| h.bytes().all(|c| c.is_ascii_hexdigit()));
                match hex.and_then(|h| u8::from_str_radix(h, 16).ok()) {
                    Some(v) => {
                        out.push(v);
                        i += 3;
                        continue;
                    }
                    None => out.push(b'%'),
                }
            }
            b'+' => out.push(b' '),
            b => out.push(b),
        }
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn network(e: ureq::Error) -> Error {
    Error::Network(e.to_string())
}

fn header(resp: &Response<Body>, name: &str) -> Option<String> {
    resp.headers()
        .get(name)
        .and_then(|v| v.to_str().ok())
        .map(str::to_string)
}

/// Maps a non-success status and its `{"error", "scope"}` body to an [`Error`].
pub(crate) fn status_error(status: u16, body: &str) -> Error {
    let parsed: Option<Value> = serde_json::from_str(body).ok();
    let field = |k: &str| {
        parsed
            .as_ref()
            .and_then(|v| v.get(k))
            .and_then(Value::as_str)
            .map(str::to_string)
    };
    let message = field("error").unwrap_or_else(|| {
        let t = body.trim();
        t.chars().take(300).collect()
    });
    match status {
        401 => Error::Unauthorized,
        // "Confirm with your passkey" (a grant a device can't make): keep the server's words.
        403 if field("scope").is_none()
            && parsed
                .as_ref()
                .and_then(|v| v.get("reauth"))
                .and_then(Value::as_bool)
                == Some(true) =>
        {
            Error::Http(403, message)
        }
        403 => Error::Forbidden {
            scope: field("scope"),
        },
        404 => Error::NotFound,
        409 => Error::Conflict(message),
        _ => Error::Http(status, message),
    }
}

fn check(mut resp: Response<Body>) -> Result<Response<Body>> {
    let status = resp.status().as_u16();
    if (200..300).contains(&status) {
        return Ok(resp);
    }
    let body = resp
        .body_mut()
        .with_config()
        .limit(64 * 1024)
        .lossy_utf8(true)
        .read_to_string()
        .unwrap_or_default();
    Err(status_error(status, &body))
}

pub(crate) fn read_json<T: DeserializeOwned>(mut resp: Response<Body>) -> Result<T> {
    let bytes = resp
        .body_mut()
        .with_config()
        .limit(MAX_BODY)
        .read_to_vec()
        .map_err(network)?;
    serde_json::from_slice(&bytes).map_err(|e| Error::Parse(e.to_string()))
}

#[derive(Deserialize)]
struct ThreadsBody {
    threads: Vec<Thread>,
}

#[derive(Deserialize)]
struct EventsBody {
    #[serde(deserialize_with = "lenient_events")]
    events: Vec<Event>,
    #[serde(default)]
    more: bool,
}

/// A list of events where one this client can't read is skipped (as the stream does), instead of
/// failing the whole page.
fn lenient_events<'de, D: serde::Deserializer<'de>>(
    d: D,
) -> std::result::Result<Vec<Event>, D::Error> {
    let raw = Option::<Vec<Value>>::deserialize(d)?.unwrap_or_default();
    Ok(raw
        .into_iter()
        .filter_map(|v| match serde_json::from_value::<Event>(v) {
            Ok(e) => Some(e),
            Err(e) => {
                tracing::debug!("aetheris: skipping an unreadable event: {e}");
                None
            }
        })
        .collect())
}

#[derive(Deserialize)]
struct MeBody {
    device: DeviceInfo,
}

#[derive(Deserialize)]
struct RotateBody {
    token: String,
    #[serde(default)]
    expires_at: Option<f64>,
}

#[derive(Deserialize)]
struct SentBody {
    #[serde(default)]
    event_id: Option<u64>,
}

#[derive(Deserialize)]
struct ControlBody {
    #[serde(default)]
    text: Option<String>,
}

#[derive(Deserialize)]
struct UploadBody {
    attachment: Attachment,
}

#[derive(Deserialize)]
struct SttBody {
    #[serde(default)]
    text: Option<String>,
}

impl Client {
    /// A client for `base_url` (a normalised instance URL, see [`crate::normalise_url`]).
    pub fn new(base_url: &str, token: Option<String>) -> Client {
        Client {
            base: base_url.trim_end_matches('/').to_string(),
            token,
            agent: agent(READ_TIMEOUT),
            stream_agent: agent(STREAM_READ_TIMEOUT),
        }
    }

    pub fn set_token(&mut self, token: Option<String>) {
        self.token = token;
    }

    pub fn base_url(&self) -> &str {
        &self.base
    }

    pub fn token(&self) -> Option<&str> {
        self.token.as_deref()
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.base)
    }

    fn auth<B>(&self, req: ureq::RequestBuilder<B>) -> ureq::RequestBuilder<B> {
        match &self.token {
            Some(t) => req.header("Authorization", format!("Bearer {t}")),
            None => req,
        }
    }

    pub(crate) fn get(&self, path: &str) -> Result<Response<Body>> {
        let req = self
            .auth(self.agent.get(self.url(path)))
            .header("Accept", "application/json");
        check(req.call().map_err(network)?)
    }

    pub(crate) fn get_json<T: DeserializeOwned>(&self, path: &str) -> Result<T> {
        read_json(self.get(path)?)
    }

    pub(crate) fn put_json(&self, path: &str, body: &Value) -> Result<Response<Body>> {
        let bytes = serde_json::to_vec(body).map_err(|e| Error::Parse(e.to_string()))?;
        let req = self
            .auth(self.agent.put(self.url(path)))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        check(req.send(&bytes[..]).map_err(network)?)
    }

    pub(crate) fn post_json(&self, path: &str, body: &Value) -> Result<Response<Body>> {
        let bytes = serde_json::to_vec(body).map_err(|e| Error::Parse(e.to_string()))?;
        let req = self
            .auth(self.agent.post(self.url(path)))
            .header("Content-Type", "application/json")
            .header("Accept", "application/json");
        check(req.send(&bytes[..]).map_err(network)?)
    }

    fn post_bytes(
        &self,
        path: &str,
        bytes: &[u8],
        mime: &str,
        filename: Option<&str>,
    ) -> Result<Response<Body>> {
        let mut req = self
            .auth(self.agent.post(self.url(path)))
            .header("Content-Type", mime)
            .header("Accept", "application/json");
        if let Some(name) = filename {
            req = req.header("X-Filename", percent_encode(name));
        }
        check(req.send(bytes).map_err(network)?)
    }

    /// `GET /api/instance`: checks an instance URL before pairing (no token needed).
    pub fn instance(&self) -> Result<Instance> {
        self.get_json("/api/instance")
    }

    /// `POST /api/device/pair` as a `desktop`. Store the token (see [`crate::secret`]) and use it with
    /// [`Client::set_token`].
    pub fn pair(&self, code: &str, name: &str) -> Result<Paired> {
        let code = code.trim();
        let body = json!({"code": code, "name": name, "kind": "desktop"});
        read_json(self.post_json("/api/device/pair", &body)?)
    }

    /// `GET /api/device/me`.
    pub fn me(&self) -> Result<DeviceInfo> {
        Ok(self.get_json::<MeBody>("/api/device/me")?.device)
    }

    /// `POST /api/device/rotate` → the new token and its expiry. The old token stops working at once:
    /// store the new one before dropping the old.
    pub fn rotate(&self) -> Result<(String, Option<f64>)> {
        let r: RotateBody = read_json(self.post_json("/api/device/rotate", &json!({}))?)?;
        Ok((r.token, r.expires_at))
    }

    /// `GET /api/a/info` (name, version, owner, voice, discord).
    pub fn info(&self) -> Result<Value> {
        self.get_json("/api/a/info")
    }

    /// `GET /api/a/threads`: `main` first, then projects by last activity, archived ones last.
    pub fn threads(&self) -> Result<Vec<Thread>> {
        Ok(self
            .get_json::<ThreadsBody>("/api/a/threads?rooms=1")?
            .threads)
    }

    /// `GET /api/a/threads/{id}/events`: up to `limit` (1–500) events older than `before` (or the
    /// newest), oldest first, and whether there are more.
    pub fn events(
        &self,
        thread: &str,
        before: Option<u64>,
        limit: u32,
    ) -> Result<(Vec<Event>, bool)> {
        let mut path = format!(
            "/api/a/threads/{}/events?limit={}",
            percent_encode(thread),
            limit.clamp(1, 500)
        );
        if let Some(b) = before {
            path.push_str(&format!("&before={b}"));
        }
        let body: EventsBody = self.get_json(&path)?;
        Ok((body.events, body.more))
    }

    /// `GET /api/a/search`: messages containing `q` (3+ characters), newest first.
    pub fn search(&self, q: &str, thread: Option<&str>, limit: u32) -> Result<Vec<Event>> {
        let mut path = format!(
            "/api/a/search?q={}&limit={}",
            percent_encode(q),
            limit.clamp(1, 50)
        );
        if let Some(t) = thread {
            path.push_str(&format!("&thread={}", percent_encode(t)));
        }
        #[derive(Deserialize)]
        struct B {
            #[serde(deserialize_with = "lenient_events")]
            events: Vec<Event>,
        }
        Ok(self.get_json::<B>(&path)?.events)
    }

    /// `POST /api/a/threads/{id}/messages` → the stored message's event id. `to` is `"worker"` or
    /// `"aetheris"` (project threads); `attachments` are ids from [`Client::upload`] (at most 8).
    /// Resend a failed message with the same `client_id` so the backend can dedupe.
    /// `POST /api/a/threads/{id}/messages` → the event id. `surface` says where the owner wrote it
    /// (`desktop-sidebar`, `desktop-app`, `launcher-search`; protocol "Surfaces"); a server that
    /// doesn't know the field (`422`) gets the message again without it.
    #[allow(clippy::too_many_arguments)]
    pub fn send_message(
        &self,
        thread: &str,
        text: &str,
        client_id: &str,
        to: Option<&str>,
        attachments: &[String],
        surface: Option<&str>,
    ) -> Result<u64> {
        let mut body = json!({"text": text, "client_id": client_id});
        if let Some(to) = to {
            body["to"] = json!(to);
        }
        if !attachments.is_empty() {
            body["attachments"] = json!(attachments);
        }
        let path = format!("/api/a/threads/{}/messages", percent_encode(thread));
        let with_surface = surface.map(|s| {
            let mut b = body.clone();
            b["surface"] = json!(s);
            b
        });
        let resp = match with_surface {
            Some(b) => match self.post_json(&path, &b) {
                Err(Error::Http(422, _)) => self.post_json(&path, &body),
                other => other,
            },
            None => self.post_json(&path, &body),
        };
        let sent: SentBody = read_json(resp?)?;
        sent.event_id
            .ok_or_else(|| Error::Parse("no event_id in the reply".into()))
    }

    /// `POST /api/a/threads/{id}/control` (`interrupt`, `stop`, `pause`, `resume`, `archive`,
    /// `unarchive`) → the server's text.
    pub fn control(&self, thread: &str, action: &str) -> Result<String> {
        let path = format!("/api/a/threads/{}/control", percent_encode(thread));
        let r: ControlBody = read_json(self.post_json(&path, &json!({"action": action}))?)?;
        Ok(r.text.unwrap_or_default())
    }

    /// `GET /api/a/control`: the owner controls' state, or `None` when the backend has no control
    /// routes (`404`, an older backend: the controls stay hidden).
    pub fn control_state(&self) -> Result<Option<crate::control::ControlState>> {
        match self.get_json::<Value>("/api/a/control") {
            Ok(v) => Ok(Some(crate::control::parse_control(&v))),
            Err(Error::NotFound) => Ok(None),
            Err(e) => Err(e),
        }
    }

    /// `POST /api/a/control/hold` `{"action": "stop" | "resume", "reason"?}` → the reply
    /// (`{"ok", "hold", "killed"?, "tools"?, "dropped"?}`). "stop" hard-kills Aetheris's running
    /// turn; the hold clears on the owner's next message or on "resume".
    pub fn hold(&self, action: &str, reason: Option<&str>) -> Result<Value> {
        let mut body = json!({"action": action});
        if let Some(r) = reason.map(str::trim).filter(|r| !r.is_empty()) {
            body["reason"] = json!(r);
        }
        read_json(self.post_json("/api/a/control/hold", &body)?)
    }

    /// `POST /api/a/control/stop-agents` `{"confirm": true}` → the server's text. Only after the
    /// owner confirmed.
    pub fn stop_agents(&self) -> Result<String> {
        let body = json!({"confirm": true});
        let r: ControlBody = read_json(self.post_json("/api/a/control/stop-agents", &body)?)?;
        Ok(r.text.unwrap_or_default())
    }

    /// `POST /api/a/control/read-now` `{}`: interrupts what Aetheris is doing and answers every
    /// waiting message now → the server's text.
    pub fn read_now(&self) -> Result<String> {
        let r: ControlBody = read_json(self.post_json("/api/a/control/read-now", &json!({}))?)?;
        Ok(r.text.unwrap_or_default())
    }

    /// `POST /api/device/presence`: tells the server this desktop's chat is (or is no longer)
    /// in use, so it holds the other clients' notifications meanwhile. The answer also says whether
    /// this desktop should hold its own.
    pub fn presence(&self, active: bool) -> Result<Presence> {
        let body = json!({"client": "edex", "active": active});
        let r: Value = read_json(self.post_json("/api/device/presence", &body)?)?;
        crate::parse_presence(&r).ok_or_else(|| Error::Parse("presence: not an object".into()))
    }

    /// `GET /api/device/presence`: the same answer without changing anything.
    pub fn presence_state(&self) -> Result<Presence> {
        let r: Value = self.get_json("/api/device/presence")?;
        crate::parse_presence(&r).ok_or_else(|| Error::Parse("presence: not an object".into()))
    }

    /// `POST /api/a/questions/{qid}/answer`. A bare option number picks that option;
    /// [`Error::Conflict`] when it was already answered.
    pub fn answer(&self, qid: &str, answer: &str) -> Result<()> {
        let path = format!("/api/a/questions/{}/answer", percent_encode(qid));
        self.post_json(&path, &json!({"answer": answer}))?;
        Ok(())
    }

    /// `POST /api/a/attachments` with the raw bytes. The server decides the type from the bytes.
    pub fn upload(&self, bytes: Vec<u8>, mime: &str, filename: &str) -> Result<Attachment> {
        let name = (!filename.is_empty()).then_some(filename);
        let resp = self.post_bytes("/api/a/attachments", &bytes, mime, name)?;
        Ok(read_json::<UploadBody>(resp)?.attachment)
    }

    /// `GET /api/a/attachments/{id}` → the bytes and their `Content-Type`.
    pub fn attachment(&self, id: &str) -> Result<(Vec<u8>, String)> {
        let path = format!("/api/a/attachments/{}", percent_encode(id));
        let req = self.auth(self.agent.get(self.url(&path)));
        let mut resp = check(req.call().map_err(network)?)?;
        let mime =
            header(&resp, "content-type").unwrap_or_else(|| "application/octet-stream".into());
        let bytes = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(network)?;
        Ok((bytes, mime))
    }

    /// `GET /api/a/status` (availability, budget, workers).
    pub fn status(&self) -> Result<Value> {
        self.get_json("/api/a/status")
    }

    /// `GET /api/a/usage`: the weekly usage object plus `candidates`.
    pub fn usage(&self) -> Result<Value> {
        self.get_json("/api/a/usage")
    }

    /// `GET /api/settings`: the owner's app settings (`voiceReplies`, `dictation`, …).
    pub fn settings(&self) -> Result<Value> {
        self.get_json("/api/settings")
    }

    /// `POST /api/a/stt` with the raw audio → the transcribed text (empty for under 0.1 s).
    pub fn stt(&self, audio: Vec<u8>, mime: &str) -> Result<String> {
        let resp = self.post_bytes("/api/a/stt", &audio, mime, None)?;
        Ok(read_json::<SttBody>(resp)?.text.unwrap_or_default())
    }

    /// `POST /api/a/tts` → audio bytes and their type (`audio/ogg` or `audio/mpeg`).
    /// [`Error::NotFound`] when voice is off on the backend.
    pub fn tts(&self, text: &str) -> Result<(Vec<u8>, String)> {
        let mut resp = self.post_json("/api/a/tts", &json!({"text": text}))?;
        let mime = header(&resp, "content-type")
            .map(|m| m.split(';').next().unwrap_or("").trim().to_string())
            .filter(|m| !m.is_empty())
            .unwrap_or_else(|| "audio/ogg".into());
        let bytes = resp
            .body_mut()
            .with_config()
            .limit(MAX_BODY)
            .read_to_vec()
            .map_err(network)?;
        Ok((bytes, mime))
    }

    /// `POST /api/device/results`: answers a channel request (exactly once per request).
    pub fn post_result(&self, r: &DeviceResult) -> Result<()> {
        let body = serde_json::to_value(r).map_err(|e| Error::Parse(e.to_string()))?;
        self.post_json("/api/device/results", &body)?;
        Ok(())
    }

    fn open_sse(&self, path: &str) -> Result<Response<Body>> {
        let req = self
            .auth(self.stream_agent.get(self.url(path)))
            .header("Accept", "text/event-stream")
            .header("Cache-Control", "no-cache");
        check(req.call().map_err(network)?)
    }

    /// Blocking: `GET /api/a/stream?since=…`, calling `on_event` for every event (persisted and live
    /// deltas). Returns when the connection ends (closed, broken, or silent for
    /// [`STREAM_READ_TIMEOUT`]) or `stop` is set (checked after every read; the server pings every
    /// 15 s), with the last persisted id seen (else `since`): pass it to the next call to resume.
    /// Errors only when the stream cannot be opened (e.g. [`Error::Unauthorized`]).
    pub fn stream(
        &self,
        since: Option<u64>,
        stop: &AtomicBool,
        on_event: &mut dyn FnMut(Event),
    ) -> Result<Option<u64>> {
        let path = match since {
            Some(s) => format!("/api/a/stream?since={s}"),
            None => "/api/a/stream".to_string(),
        };
        let resp = self.open_sse(&path)?;
        let mut last = since;
        read_sse(resp, stop, &mut |sse| match parse_event(&sse.data) {
            Ok(ev) => {
                if let Some(id) = ev
                    .id
                    .or_else(|| sse.id.as_deref().and_then(|i| i.parse().ok()))
                {
                    last = Some(last.map_or(id, |l| l.max(id)));
                }
                on_event(ev);
            }
            Err(e) => tracing::debug!("aetheris stream: skipping event {:?}: {e}", sse.event),
        });
        Ok(last)
    }

    /// Blocking: `GET /api/device/channel?caps=…` (`exec`, `screenshot`, `clipboard`, `notify`,
    /// `open_url`), calling `on_event` for `hello`, `request` and `cancel`. Same end and `stop`
    /// semantics as [`Client::stream`].
    pub fn channel(
        &self,
        caps: &[&str],
        stop: &AtomicBool,
        on_event: &mut dyn FnMut(ChannelEvent),
    ) -> Result<()> {
        let caps: Vec<String> = caps.iter().map(|c| percent_encode(c)).collect();
        let path = format!("/api/device/channel?caps={}", caps.join(","));
        let resp = self.open_sse(&path)?;
        read_sse(
            resp,
            stop,
            &mut |sse| match parse_channel_event(&sse.event, &sse.data) {
                Some(ev) => on_event(ev),
                None => tracing::debug!("aetheris channel: ignoring {:?}", sse.event),
            },
        );
        Ok(())
    }
}

/// Reads SSE events until the body ends, a read fails, or `stop` is set.
fn read_sse(resp: Response<Body>, stop: &AtomicBool, handle: &mut dyn FnMut(SseEvent)) {
    let mut reader = resp.into_body().into_reader();
    let mut parser = SseParser::new();
    let mut buf = vec![0u8; 16 * 1024];
    while !stop.load(Ordering::Relaxed) {
        match reader.read(&mut buf) {
            Ok(0) => return,
            Ok(n) => {
                for ev in parser.feed(&buf[..n]) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    handle(ev);
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => {}
            Err(e) => {
                tracing::debug!("aetheris SSE connection ended: {e}");
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percent_roundtrip() {
        assert_eq!(percent_encode("project:lap board"), "project%3Alap%20board");
        assert_eq!(percent_encode("a-b_c.d~"), "a-b_c.d~");
        assert_eq!(percent_encode("é"), "%C3%A9");
        assert_eq!(percent_decode("project%3Alap%20board"), "project:lap board");
        assert_eq!(percent_decode("a+b%"), "a b%");
        assert_eq!(percent_decode("%zz%4"), "%zz%4");
        assert_eq!(percent_decode("%C3%A9"), "é");
        assert_eq!(percent_decode("a%+1b"), "a% 1b");
    }

    #[test]
    fn status_mapping() {
        assert_eq!(status_error(401, ""), Error::Unauthorized);
        assert_eq!(
            status_error(
                403,
                r#"{"error": "this device lacks the chat scope", "scope": "chat"}"#
            ),
            Error::Forbidden {
                scope: Some("chat".into())
            }
        );
        assert_eq!(status_error(403, "nope"), Error::Forbidden { scope: None });
        assert_eq!(status_error(404, r#"{"error":"x"}"#), Error::NotFound);
        assert_eq!(
            status_error(409, r#"{"error": "worker is running; interrupt or wait"}"#),
            Error::Conflict("worker is running; interrupt or wait".into())
        );
        assert_eq!(
            status_error(502, r#"{"error": "backend unreachable"}"#),
            Error::Http(502, "backend unreachable".into())
        );
        assert_eq!(
            status_error(500, " oops \n"),
            Error::Http(500, "oops".into())
        );
    }

    /// What a one-shot local server saw: method, path, Authorization header and JSON body.
    type Seen = (String, String, String, Value);

    /// Answers one request on 127.0.0.1 with `status` and `reply`, reporting what it saw.
    fn serve_once(status: u16, reply: &str) -> (String, std::thread::JoinHandle<Seen>) {
        use std::io::{BufRead, BufReader, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let base = format!("http://{}", l.local_addr().unwrap());
        let reply = reply.to_string();
        let h = std::thread::spawn(move || {
            let (mut sock, _) = l.accept().unwrap();
            let mut r = BufReader::new(sock.try_clone().unwrap());
            let mut first = String::new();
            r.read_line(&mut first).unwrap();
            let mut parts = first.split_whitespace();
            let method = parts.next().unwrap_or("").to_string();
            let path = parts.next().unwrap_or("").to_string();
            let (mut len, mut auth) = (0usize, String::new());
            loop {
                let mut h = String::new();
                r.read_line(&mut h).unwrap();
                let h = h.trim_end();
                if h.is_empty() {
                    break;
                }
                let (k, v) = h.split_once(':').unwrap_or((h, ""));
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => len = v.trim().parse().unwrap_or(0),
                    "authorization" => auth = v.trim().to_string(),
                    _ => {}
                }
            }
            let mut body = vec![0u8; len];
            r.read_exact(&mut body).unwrap();
            let body = serde_json::from_slice(&body).unwrap_or(Value::Null);
            write!(
                sock,
                "HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .unwrap();
            (method, path, auth, body)
        });
        (base, h)
    }

    fn client(base: &str) -> Client {
        Client::new(base, Some("tok".into()))
    }

    #[test]
    fn control_state_request() {
        let (base, h) = serve_once(
            200,
            r#"{"hold":{"active":true,"reason":"x"},"main":{"pending":2},"agents":{"live":1,"cap":6}}"#,
        );
        let c = client(&base).control_state().unwrap().unwrap();
        assert!(c.hold.active);
        assert_eq!((c.pending, c.live, c.cap), (2, 1, 6));
        let (m, p, a, _) = h.join().unwrap();
        assert_eq!(
            (m.as_str(), p.as_str(), a.as_str()),
            ("GET", "/api/a/control", "Bearer tok")
        );
        // An older backend: no control routes.
        let (base, h) = serve_once(404, r#"{"error":"not found"}"#);
        assert_eq!(client(&base).control_state().unwrap(), None);
        h.join().unwrap();
    }

    #[test]
    fn hold_requests() {
        let (base, h) = serve_once(200, r#"{"ok":true,"killed":true,"tools":2}"#);
        let r = client(&base).hold("stop", None).unwrap();
        assert_eq!(
            crate::control::stop_result(&r),
            "Stopped. 2 tool calls aborted."
        );
        let (m, p, _, b) = h.join().unwrap();
        assert_eq!((m.as_str(), p.as_str()), ("POST", "/api/a/control/hold"));
        assert_eq!(b, json!({"action": "stop"}));

        let (base, h) = serve_once(200, r#"{"ok":true}"#);
        client(&base).hold("resume", Some(" looping ")).unwrap();
        let (m, p, _, b) = h.join().unwrap();
        assert_eq!((m.as_str(), p.as_str()), ("POST", "/api/a/control/hold"));
        assert_eq!(b, json!({"action": "resume", "reason": "looping"}));
    }

    #[test]
    fn stop_agents_request() {
        let (base, h) = serve_once(
            200,
            r#"{"ok":true,"stopped":["a"],"text":"Stopped 1 agent."}"#,
        );
        assert_eq!(client(&base).stop_agents().unwrap(), "Stopped 1 agent.");
        let (m, p, _, b) = h.join().unwrap();
        assert_eq!(
            (m.as_str(), p.as_str()),
            ("POST", "/api/a/control/stop-agents")
        );
        assert_eq!(b, json!({"confirm": true}));
        // Without confirm the server answers 409 with would_stop: an error, nothing stopped.
        let (base, h) = serve_once(409, r#"{"error":"confirm","would_stop":["a"]}"#);
        assert_eq!(
            client(&base).stop_agents(),
            Err(Error::Conflict("confirm".into()))
        );
        h.join().unwrap();
    }

    #[test]
    fn read_now_request() {
        let (base, h) = serve_once(200, r#"{"ok":true,"text":"Reading 3 messages now."}"#);
        assert_eq!(client(&base).read_now().unwrap(), "Reading 3 messages now.");
        let (m, p, _, b) = h.join().unwrap();
        assert_eq!(
            (m.as_str(), p.as_str()),
            ("POST", "/api/a/control/read-now")
        );
        assert_eq!(b, json!({}));
    }

    #[test]
    fn thread_stop_request() {
        let (base, h) = serve_once(200, r#"{"ok":true,"text":"edex-de: stop done"}"#);
        assert_eq!(
            client(&base).control("project:edex de", "stop").unwrap(),
            "edex-de: stop done"
        );
        let (m, p, _, b) = h.join().unwrap();
        assert_eq!(
            (m.as_str(), p.as_str()),
            ("POST", "/api/a/threads/project%3Aedex%20de/control")
        );
        assert_eq!(b, json!({"action": "stop"}));
    }

    #[test]
    fn one_odd_event_does_not_fail_the_page() {
        let body: EventsBody = serde_json::from_str(
            r#"{"events":[{"id":1,"ts":1.0,"thread":"main","kind":"message","data":{}},
                {"id":2,"ts":null,"thread":"main","kind":"message"},
                {"id":3,"ts":3.0,"thread":"main","kind":"notice","data":{}}],"more":true}"#,
        )
        .unwrap();
        let ids: Vec<_> = body.events.iter().map(|e| e.id).collect();
        assert_eq!(ids, vec![Some(1), Some(3)]);
        assert!(body.more);
    }

    #[test]
    fn user_agent_has_version() {
        assert_eq!(
            user_agent(),
            format!("eDEX-DE/{}", env!("CARGO_PKG_VERSION"))
        );
    }
}
