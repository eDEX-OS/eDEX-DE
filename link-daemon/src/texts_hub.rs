//! The texts hub: one cache ([`crate::texts_cache`]) in front of the two engines
//! ([`crate::texts_source`]), serving the `texts.*` control commands and events. The shell never
//! learns which engine answers except through `source` in `texts.status` / `texts.state`.
//!
//! Commands (JSON on the control socket):
//! - `texts.status` → `{ok, source, paired, connected, google_paired, google_connected,
//!   phone_texts, phone}`. `paired` = texts are available (Google paired, or the phone's SMS
//!   database in use); `connected` = the active engine answers now.
//! - `texts.conversations {limit}` → `{ok, source, items:[Conversation], cached}` at once from the
//!   cache; a background refresh follows with a `texts.conversations` event when anything changed.
//! - `texts.messages {conversation, limit, before?}` (`before`: a message id cursor, or unix ms)
//!   → `{ok, source, conversation, items:[Msg] (oldest first), more, cursor, cached}`. The newest
//!   page refreshes in the background (`texts.messages` event with the same shape).
//! - `texts.send {conversation | to, text, attachments?:[path]}` → `{ok, status, conversation, …}`.
//! - `texts.read {conversation}`, `texts.react {conversation, message, emoji, remove?}`,
//!   `texts.download {attachment}` → `{ok, path}`, `texts.unpair`, `texts.pair_google`,
//!   `texts.pair_qr` (Google only).
//!
//! Events: `texts.state` (the status shape), `texts.message {source, message, new}` (new and
//! changed messages; `message.conversation_name` and `message.sender_name` are always filled for
//! reply toasts), `texts.conversations`, `texts.messages`, `texts.attachment {source, message,
//! conversation, attachment}` (a download finished), and from Google pairing `texts.emoji`,
//! `texts.qr`, `texts.paired`, `texts.error`.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex as StdMutex};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, watch, Mutex, Semaphore};
use tracing::{info, warn};

use crate::texts::{SessionStore, Texts};
use crate::texts_cache::{Cache, Upsert};
use crate::texts_source::{
    select, Attachment, Before, GoogleSource, MessageSource, Msg, Outgoing, PhoneEvent,
    PhoneSource, SourceKind,
};
use crate::Shared;

/// Google down for this long (paired but not connected) → the phone's SMS database takes over.
const GOOGLE_GRACE: Duration = Duration::from_secs(60);
/// libgm's "phone responding" flag often stays false while requests work fine, so a Google answer
/// (a successful request or an incoming event) within this window also counts as connected.
const GOOGLE_ANSWER_FRESH: Duration = Duration::from_secs(600);
/// How often an idle hub asks Google something small to learn whether it answers.
const GOOGLE_PROBE_EVERY: Duration = Duration::from_secs(30);
/// Attachments up to this size are fetched as soon as they are seen.
const AUTO_DOWNLOAD_MAX: u64 = 25 * 1024 * 1024;

struct Sel {
    google: Value,
    google_down_since: Option<Instant>,
    current: Option<SourceKind>,
    /// Last time Google answered (a request succeeded or it sent an event).
    google_answered: Option<Instant>,
    google_probed: Option<Instant>,
}

impl Sel {
    /// Google counts as connected when libgm says so or it answered recently.
    fn google_connected(&self) -> bool {
        self.google["connected"] == true
            || self
                .google_answered
                .is_some_and(|t| t.elapsed() < GOOGLE_ANSWER_FRESH)
    }
}

struct Inner {
    cache: StdMutex<Cache>,
    google: Option<GoogleSource>,
    phone: PhoneSource,
    events: broadcast::Sender<String>,
    texts_google: Arc<AtomicBool>,
    sel: Mutex<Sel>,
    attachments: PathBuf,
    downloads: Semaphore,
    /// Attachments being fetched (source:id), so one is fetched once.
    fetching: StdMutex<std::collections::HashSet<String>>,
}

#[derive(Clone)]
pub struct Hub(Arc<Inner>);

impl Hub {
    /// Open the cache at `<state>/texts.sqlite`, start the sidecar (when installed) and the
    /// background tasks.
    pub fn start(
        state_dir: &Path,
        shared: &Shared,
        sidecar: Option<(PathBuf, Arc<dyn SessionStore>)>,
    ) -> anyhow::Result<Hub> {
        let cache = Cache::open(&state_dir.join("texts.sqlite"))?;
        let (ups_tx, ups) = mpsc::unbounded_channel();
        let google =
            sidecar.map(|(bin, store)| GoogleSource::new(Texts::start(bin, store, ups_tx)));
        let phone = PhoneSource::new(shared.tx.clone(), shared.phone_texts.clone());
        Ok(Hub::with_parts(
            cache,
            google,
            phone,
            shared,
            state_dir.join("attachments"),
            ups,
        ))
    }

    /// The hub around given parts (tests: an in-memory cache, a stand-in sidecar).
    pub fn with_parts(
        cache: Cache,
        google: Option<GoogleSource>,
        phone: PhoneSource,
        shared: &Shared,
        attachments: PathBuf,
        ups: mpsc::UnboundedReceiver<Value>,
    ) -> Hub {
        let phone_ready = phone.ready_watch();
        let hub = Hub(Arc::new(Inner {
            cache: StdMutex::new(cache),
            google,
            phone,
            events: shared.events.clone(),
            texts_google: shared.texts_google.clone(),
            sel: Mutex::new(Sel {
                google: json!({"paired": false, "connected": false}),
                google_down_since: None,
                current: None,
                google_answered: None,
                google_probed: None,
            }),
            attachments,
            downloads: Semaphore::new(2),
            fetching: StdMutex::default(),
        }));
        // Subscribe before anything can be asked of the phone.
        let bus = shared.events.subscribe();
        tokio::spawn(hub.clone().google_loop(ups));
        tokio::spawn(hub.clone().phone_loop(bus));
        tokio::spawn(hub.clone().select_loop(phone_ready));
        hub
    }

    fn emit(&self, event: &str, mut v: Value) {
        v["event"] = json!(event);
        let _ = self.0.events.send(v.to_string());
    }

    fn cache(&self) -> std::sync::MutexGuard<'_, Cache> {
        self.0.cache.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn source(&self, k: SourceKind) -> Option<&dyn MessageSource> {
        match k {
            SourceKind::Google => self.0.google.as_ref().map(|g| g as &dyn MessageSource),
            SourceKind::Phone => Some(&self.0.phone),
        }
    }

    pub async fn current(&self) -> Option<SourceKind> {
        self.0.sel.lock().await.current
    }

    // -- source selection -----------------------------------------------------------------------

    async fn status_value(&self) -> Value {
        let s = self.0.sel.lock().await;
        let gp = s.google["paired"] == true;
        let gc = s.google_connected();
        let phone = self.0.phone.ready();
        let (paired, connected) = match s.current {
            Some(SourceKind::Google) => (true, gc),
            Some(SourceKind::Phone) => (true, phone),
            None => (false, false),
        };
        json!({
            "source": s.current.map(SourceKind::as_str),
            "paired": paired,
            "connected": connected,
            "google_paired": gp,
            "google_connected": gc,
            "google_installed": self.0.google.is_some(),
            "phone_texts": phone,
            "phone": s.google.get("phone").cloned().unwrap_or(Value::Null),
        })
    }

    /// Recompute the engine; emit `texts.state` when anything visible changed.
    async fn reselect(&self, last: &mut Value) {
        let new = {
            let mut s = self.0.sel.lock().await;
            let gp = s.google["paired"] == true;
            let gc = s.google_connected();
            if gp
                && !gc
                && self.0.google.is_some()
                && s.google_probed
                    .is_none_or(|t| t.elapsed() >= GOOGLE_PROBE_EVERY)
            {
                s.google_probed = Some(Instant::now());
                let h = self.clone();
                tokio::spawn(async move { h.probe_google().await });
            }
            if gc || !gp {
                s.google_down_since = None;
            } else if s.google_down_since.is_none() {
                s.google_down_since = Some(Instant::now());
            }
            let down_long = s
                .google_down_since
                .is_some_and(|t| t.elapsed() >= GOOGLE_GRACE);
            let cur = select(gp, gc, down_long, self.0.phone.ready());
            let changed = cur != s.current;
            s.current = cur;
            self.0
                .texts_google
                .store(cur == Some(SourceKind::Google) && gc, Ordering::Relaxed);
            if changed {
                info!(source = ?cur.map(SourceKind::as_str), "texts: source");
                self.cache()
                    .set_meta("source", cur.map(SourceKind::as_str).unwrap_or(""));
            }
            changed
        };
        let st = self.status_value().await;
        if st != *last {
            *last = st.clone();
            self.emit("texts.state", st);
            if new {
                // The new engine fills the list in the background.
                let h = self.clone();
                tokio::spawn(async move { h.refresh_conversations(30).await });
            }
        }
    }

    /// Note that Google answered (the select loop picks it up within 5 s).
    async fn google_answered(&self) {
        self.0.sel.lock().await.google_answered = Some(Instant::now());
    }

    /// Ask Google for one conversation: an answer means it works, whatever libgm's flag says.
    async fn probe_google(&self) {
        let Some(g) = self.0.google.as_ref() else {
            return;
        };
        if g.conversations(1).await.is_ok() {
            self.google_answered().await;
        }
    }

    async fn select_loop(self, mut phone_ready: watch::Receiver<bool>) {
        let mut last = Value::Null;
        let mut tick = tokio::time::interval(Duration::from_secs(5));
        loop {
            self.reselect(&mut last).await;
            tokio::select! {
                r = phone_ready.changed() => if r.is_err() { return },
                _ = tick.tick() => {}
            }
        }
    }

    // -- engines' unasked events ----------------------------------------------------------------

    async fn google_loop(self, mut ups: mpsc::UnboundedReceiver<Value>) {
        let mut last = Value::Null;
        while let Some(v) = ups.recv().await {
            match v["event"].as_str().unwrap_or_default() {
                "state" => {
                    let mut g = v.clone();
                    if let Some(o) = g.as_object_mut() {
                        o.remove("event");
                    }
                    self.0.sel.lock().await.google = g;
                    self.reselect(&mut last).await;
                }
                "message" => {
                    self.google_answered().await;
                    let Ok(m) = serde_json::from_value::<Msg>(v["message"].clone()) else {
                        continue;
                    };
                    // The sidecar's `notify` is false for replays and for messages already read
                    // on the phone: those are cached but not announced as new.
                    let live = v["old"] != true && v["message"]["notify"] != false;
                    self.incoming(SourceKind::Google, m, live);
                }
                "conversation" => {
                    if let Ok(c) = serde_json::from_value(v["conversation"].clone()) {
                        if self.cache().put_conversations(SourceKind::Google, &[c]) {
                            self.emit_conversations(SourceKind::Google);
                        }
                    }
                }
                "emoji" => self.emit(
                    "texts.emoji",
                    json!({"emoji": v["emoji"], "image": v["image"]}),
                ),
                "qr" => self.emit("texts.qr", json!({"url": v["url"]})),
                "paired" => self.emit("texts.paired", json!({})),
                "error" => {
                    if v["fatal"] == true {
                        // Google rejected the session: an earlier answer no longer means connected.
                        self.0.sel.lock().await.google_answered = None;
                        self.reselect(&mut last).await;
                    }
                    self.emit("texts.error", json!({"error": v["error"]}));
                }
                _ => {}
            }
        }
    }

    async fn phone_loop(self, mut bus: broadcast::Receiver<String>) {
        loop {
            let e = match bus.recv().await {
                Ok(e) => e,
                Err(broadcast::error::RecvError::Lagged(_)) => continue,
                Err(_) => return,
            };
            // Cheap filter first: our own texts.* events come through here too.
            if !(e.contains("\"text.") || e.contains("\"file.")) {
                continue;
            }
            let Ok(v) = serde_json::from_str::<Value>(&e) else {
                continue;
            };
            if let PhoneEvent::Received(m) = self.0.phone.on_event(&v).await {
                self.incoming(SourceKind::Phone, m, true);
            }
        }
    }

    /// A message from an engine's live stream: cache, then `texts.message` if new or changed.
    fn incoming(&self, src: SourceKind, mut m: Msg, live: bool) {
        let r = self.cache().put_message(src, &m);
        if r == Upsert::Same {
            return;
        }
        self.decorate(src, &mut m);
        let new = r == Upsert::New && live;
        self.emit(
            "texts.message",
            json!({"source": src.as_str(), "message": m, "new": new}),
        );
        self.auto_download(src, std::slice::from_ref(&m));
    }

    /// Names for toasts and local attachment paths, from the cache.
    fn decorate(&self, src: SourceKind, m: &mut Msg) {
        let c = self.cache();
        if let Some(stored) = c.message(src, &m.id) {
            for a in m.attachments.iter_mut() {
                if let Some(s) = stored.attachments.iter().find(|s| s.id == a.id) {
                    a.path = s.path.clone();
                }
            }
        }
        let conv = c.conversation(src, &m.conversation);
        drop(c);
        if let Some(conv) = conv {
            if m.conversation_name.is_empty() {
                m.conversation_name = conv.name.clone();
            }
            if m.sender_name.is_empty() && !m.from_me {
                m.sender_name = conv
                    .addresses
                    .iter()
                    .position(|a| *a == m.sender)
                    .and_then(|i| conv.names.get(i))
                    .filter(|n| !n.is_empty())
                    .cloned()
                    // One-to-one: the other person is the conversation.
                    .unwrap_or_else(|| {
                        if !conv.group || m.sender.is_empty() {
                            conv.name.clone()
                        } else {
                            m.sender.clone()
                        }
                    });
            }
        }
        if m.sender_name.is_empty() && !m.from_me {
            m.sender_name = m.sender.clone();
        }
        if m.conversation_name.is_empty() {
            m.conversation_name = m.sender_name.clone();
        }
    }

    fn emit_conversations(&self, src: SourceKind) {
        let items = self.cache().conversations(src, 100);
        self.emit(
            "texts.conversations",
            json!({"source": src.as_str(), "items": items}),
        );
    }

    // -- refreshes ------------------------------------------------------------------------------

    async fn refresh_conversations(&self, limit: u32) -> anyhow::Result<bool> {
        let Some(k) = self.current().await else {
            return Ok(false);
        };
        let Some(src) = self.source(k) else {
            return Ok(false);
        };
        let items = src.conversations(limit).await?;
        let changed = self.cache().put_conversations(k, &items);
        if changed {
            self.emit_conversations(k);
        }
        Ok(changed)
    }

    async fn refresh_newest(&self, k: SourceKind, conv: &str, limit: u32) -> anyhow::Result<()> {
        let Some(src) = self.source(k) else {
            return Ok(());
        };
        let page = src.messages(conv.to_string(), limit, None).await?;
        let changed = self
            .cache()
            .put_page(k, conv, &page.messages, page.more, None);
        if changed {
            let reply = self.page_reply(k, conv, None, limit, false);
            self.emit("texts.messages", reply);
        }
        self.auto_download(k, &page.messages);
        Ok(())
    }

    fn page_reply(
        &self,
        k: SourceKind,
        conv: &str,
        before: Option<&Before>,
        limit: u32,
        cached: bool,
    ) -> Value {
        let page = self
            .cache()
            .page(k, conv, before.map(|b| (b.time, b.id.as_str())), limit)
            .unwrap_or_default();
        let msgs: Vec<Msg> = page
            .messages
            .into_iter()
            .map(|mut m| {
                self.decorate(k, &mut m);
                m
            })
            .collect();
        let cursor = if page.more {
            msgs.first().map(|m| json!(m.id)).unwrap_or(Value::Null)
        } else {
            Value::Null
        };
        json!({"ok": true, "source": k.as_str(), "conversation": conv, "items": msgs,
               "more": page.more, "cursor": cursor, "cached": cached})
    }

    // -- attachments ----------------------------------------------------------------------------

    fn attachment_path(&self, k: SourceKind, a: &Attachment) -> PathBuf {
        let safe: String =
            a.id.chars()
                .map(|c| {
                    if c.is_ascii_alphanumeric() || c == '-' || c == '_' {
                        c
                    } else {
                        '_'
                    }
                })
                .take(80)
                .collect();
        let ext = Path::new(&a.name)
            .extension()
            .map(|e| e.to_string_lossy().to_string())
            .filter(|e| e.len() <= 8 && e.chars().all(|c| c.is_ascii_alphanumeric()))
            .or_else(|| ext_for_mime(&a.mime).map(str::to_string));
        let name = match ext {
            Some(e) => format!("{}_{safe}.{e}", k.as_str()),
            None => format!("{}_{safe}", k.as_str()),
        };
        self.0.attachments.join(name)
    }

    /// Fetch one attachment into the cache dir (or return the local copy).
    pub async fn download(&self, k: SourceKind, id: &str) -> anyhow::Result<PathBuf> {
        let Some((message, a)) = self.cache().attachment(k, id) else {
            anyhow::bail!("unknown attachment");
        };
        if let Some(p) = a.path.as_ref().map(PathBuf::from).filter(|p| p.exists()) {
            return Ok(p);
        }
        let key = format!("{}:{id}", k.as_str());
        if !self
            .0
            .fetching
            .lock()
            .expect("fetching")
            .insert(key.clone())
        {
            anyhow::bail!("already downloading");
        }
        let res = self.fetch(k, &message, a).await;
        self.0.fetching.lock().expect("fetching").remove(&key);
        res
    }

    async fn fetch(&self, k: SourceKind, message: &str, a: Attachment) -> anyhow::Result<PathBuf> {
        let src = self
            .source(k)
            .ok_or_else(|| anyhow::anyhow!("no engine for {}", k.as_str()))?;
        let dest = self.attachment_path(k, &a);
        create_private_dir(&self.0.attachments)?;
        let _permit = self.0.downloads.acquire().await?;
        let got = src.download(a.clone(), dest.clone()).await?;
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = std::fs::set_permissions(&got, std::fs::Permissions::from_mode(0o600));
        }
        let path = got.to_string_lossy().to_string();
        self.cache().set_attachment_path(k, &a.id, &path);
        let conv = self
            .cache()
            .message(k, message)
            .map(|m| m.conversation)
            .unwrap_or_default();
        let mut out = a;
        out.path = Some(path);
        self.emit(
            "texts.attachment",
            json!({"source": k.as_str(), "message": message, "conversation": conv, "attachment": out}),
        );
        Ok(got)
    }

    /// Fetch small attachments of these messages in the background.
    fn auto_download(&self, k: SourceKind, msgs: &[Msg]) {
        for m in msgs {
            for a in &m.attachments {
                if a.id.is_empty() || a.size > AUTO_DOWNLOAD_MAX {
                    continue;
                }
                let h = self.clone();
                let id = a.id.clone();
                tokio::spawn(async move {
                    if let Err(e) = h.download(k, &id).await {
                        if e.to_string() != "already downloading" {
                            warn!("texts: attachment {id}: {e:#}");
                        }
                    }
                });
            }
        }
    }

    // -- control commands -----------------------------------------------------------------------

    pub async fn command(&self, cmd: &str, req: Value) -> Value {
        match self.command_inner(cmd, req).await {
            Ok(v) => v,
            Err(e) => json!({"ok": false, "error": format!("{e:#}")}),
        }
    }

    /// A raw command to the sidecar, fire and forget (tests, debugging).
    pub async fn google_send_raw(&self, cmd: Value) -> bool {
        match &self.0.google {
            Some(g) => g.texts.send(cmd).await,
            None => false,
        }
    }

    fn google(&self) -> anyhow::Result<&Texts> {
        self.0
            .google
            .as_ref()
            .map(|g| &g.texts)
            .ok_or_else(|| anyhow::anyhow!("Google Messages is off: edex-link-gm is not installed"))
    }

    async fn need_source(&self) -> anyhow::Result<(SourceKind, &dyn MessageSource)> {
        let k = self.current().await.ok_or_else(|| {
            anyhow::anyhow!("texts are off: pair Google Messages or connect the phone")
        })?;
        let s = self
            .source(k)
            .ok_or_else(|| anyhow::anyhow!("no engine for {}", k.as_str()))?;
        Ok((k, s))
    }

    async fn command_inner(&self, cmd: &str, req: Value) -> anyhow::Result<Value> {
        let limit = |d: u32| {
            req["limit"]
                .as_u64()
                .map(|l| l.clamp(1, 500) as u32)
                .unwrap_or(d)
        };
        Ok(match cmd {
            "status" => {
                let mut s = self.status_value().await;
                s["ok"] = json!(true);
                s
            }
            "conversations" => {
                let (k, _) = self.need_source().await?;
                let limit = limit(25);
                let cached = self.cache().conversations(k, limit);
                if cached.is_empty() {
                    self.refresh_conversations(limit).await?;
                    let items = self.cache().conversations(k, limit);
                    json!({"ok": true, "source": k.as_str(), "items": items, "cached": false})
                } else {
                    let h = self.clone();
                    tokio::spawn(async move {
                        if let Err(e) = h.refresh_conversations(limit).await {
                            warn!("texts: refreshing conversations: {e:#}");
                        }
                    });
                    json!({"ok": true, "source": k.as_str(), "items": cached, "cached": true})
                }
            }
            "messages" => {
                let (k, src) = self.need_source().await?;
                let conv = req["conversation"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("texts.messages needs conversation"))?
                    .to_string();
                let limit = limit(50);
                let before = self.before(k, &conv, &req["before"])?;
                if self
                    .cache()
                    .page(
                        k,
                        &conv,
                        before.as_ref().map(|b| (b.time, b.id.as_str())),
                        limit,
                    )
                    .is_some()
                {
                    if before.is_none() {
                        let h = self.clone();
                        let c = conv.clone();
                        tokio::spawn(async move {
                            if let Err(e) = h.refresh_newest(k, &c, limit).await {
                                warn!("texts: refreshing {c}: {e:#}");
                            }
                        });
                    }
                    return Ok(self.page_reply(k, &conv, before.as_ref(), limit, true));
                }
                let page = src.messages(conv.clone(), limit, before.clone()).await?;
                let anchor = before
                    .as_ref()
                    .map(|b| b.id.as_str())
                    .filter(|s| !s.is_empty());
                self.cache()
                    .put_page(k, &conv, &page.messages, page.more, anchor);
                self.auto_download(k, &page.messages);
                // Exactly the page the engine answered (paths and names from the cache).
                let mut msgs = page.messages;
                msgs.sort_by(|a, b| (a.time, &a.id).cmp(&(b.time, &b.id)));
                for m in msgs.iter_mut() {
                    self.decorate(k, m);
                }
                let cursor = if page.more {
                    msgs.first().map(|m| json!(m.id)).unwrap_or(Value::Null)
                } else {
                    Value::Null
                };
                json!({"ok": true, "source": k.as_str(), "conversation": conv, "items": msgs,
                       "more": page.more, "cursor": cursor, "cached": false})
            }
            "send" => {
                let (k, src) = self.need_source().await?;
                let conversation = req["conversation"].as_str().map(str::to_string);
                let mut to: Vec<String> = match &req["to"] {
                    Value::String(s) if !s.is_empty() => vec![s.clone()],
                    Value::Array(a) => a
                        .iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect(),
                    _ => vec![],
                };
                if to.is_empty() {
                    if let (SourceKind::Phone, Some(c)) = (k, &conversation) {
                        to = self
                            .cache()
                            .conversation(k, c)
                            .map(|c| c.addresses)
                            .unwrap_or_default();
                    }
                }
                let attachments: Vec<PathBuf> = req["attachments"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|v| v.as_str().map(PathBuf::from))
                    .collect();
                for p in &attachments {
                    anyhow::ensure!(p.is_file(), "no such file: {}", p.display());
                }
                let text = req["text"].as_str().unwrap_or_default().to_string();
                anyhow::ensure!(
                    !text.is_empty() || !attachments.is_empty(),
                    "nothing to send"
                );
                let (mut v, msg) = src
                    .send(Outgoing {
                        conversation,
                        to,
                        text,
                        attachments,
                    })
                    .await?;
                if let Some(m) = msg {
                    self.incoming(k, m, false);
                }
                v["source"] = json!(k.as_str());
                if v.get("ok").is_none() {
                    v["ok"] = json!(v["status"] == "SUCCESS");
                }
                v
            }
            "read" => {
                let (k, src) = self.need_source().await?;
                let conv = req["conversation"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("texts.read needs conversation"))?
                    .to_string();
                let last = self.cache().newest(k, &conv).map(|m| m.id);
                src.read(conv.clone(), last).await?;
                self.cache().mark_read(k, &conv);
                self.emit_conversations(k);
                json!({"ok": true, "source": k.as_str(), "conversation": conv})
            }
            "react" => {
                let (k, src) = self.need_source().await?;
                let (Some(conv), Some(msg), Some(emoji)) = (
                    req["conversation"].as_str(),
                    req["message"].as_str(),
                    req["emoji"].as_str(),
                ) else {
                    anyhow::bail!("texts.react needs conversation, message and emoji");
                };
                src.react(conv.into(), msg.into(), emoji.into(), req["remove"] == true)
                    .await?;
                json!({"ok": true, "source": k.as_str()})
            }
            "download" => {
                let k = match req["source"].as_str().and_then(SourceKind::parse) {
                    Some(k) => k,
                    None => self.need_source().await?.0,
                };
                let id = req["attachment"]
                    .as_str()
                    .ok_or_else(|| anyhow::anyhow!("texts.download needs attachment"))?;
                let p = self.download(k, id).await?;
                json!({"ok": true, "path": p})
            }
            "unpair" => self.google()?.request(json!({"cmd": "unpair"})).await,
            // Pairing answers on the event stream (texts.emoji / texts.qr, then texts.paired).
            "pair_google" => {
                let ok = self.google()?.send(json!({"cmd": "pair_google", "id": "pair", "cookies": req["cookies"], "botguard": req["botguard"], "auth_user": req["auth_user"]})).await;
                json!({"ok": ok})
            }
            "pair_qr" => {
                json!({"ok": self.google()?.send(json!({"cmd": "pair", "id": "pair"})).await})
            }
            other => anyhow::bail!("unknown texts command {other}"),
        })
    }

    /// `before`: a message id (cursor) or unix ms.
    fn before(&self, k: SourceKind, conv: &str, v: &Value) -> anyhow::Result<Option<Before>> {
        let c = self.cache();
        Ok(match v {
            Value::Null => None,
            Value::String(id) if id.is_empty() => None,
            Value::String(id) => {
                let m = c
                    .message(k, id)
                    .ok_or_else(|| anyhow::anyhow!("unknown cursor {id}"))?;
                Some(Before {
                    time: m.time,
                    id: m.id,
                    ts: m.ts,
                })
            }
            Value::Number(n) => {
                let time = n.as_i64().unwrap_or(i64::MAX);
                // Google pages by message: the oldest cached one at or after `time` stands in.
                match (k, c.boundary(k, conv, time, "")) {
                    (SourceKind::Google, Some(m)) => Some(Before {
                        time: m.time,
                        id: m.id,
                        ts: m.ts,
                    }),
                    _ => Some(Before {
                        time,
                        id: String::new(),
                        ts: 0,
                    }),
                }
            }
            _ => anyhow::bail!("before: a message id or unix ms"),
        })
    }
}

fn create_private_dir(dir: &Path) -> anyhow::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::create_dir_all(dir)?;
    std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
    Ok(())
}

fn ext_for_mime(mime: &str) -> Option<&'static str> {
    Some(match mime {
        "image/jpeg" => "jpg",
        "image/png" => "png",
        "image/gif" => "gif",
        "image/webp" => "webp",
        "image/heic" => "heic",
        "video/mp4" => "mp4",
        "video/3gpp" => "3gp",
        "audio/mpeg" => "mp3",
        "audio/amr" => "amr",
        "audio/ogg" => "ogg",
        "audio/mp4" => "m4a",
        "text/vcard" | "text/x-vcard" => "vcf",
        "application/pdf" => "pdf",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sel(connected: bool, answered: Option<Instant>) -> Sel {
        Sel {
            google: json!({"paired": true, "connected": connected}),
            google_down_since: None,
            current: None,
            google_answered: answered,
            google_probed: None,
        }
    }

    #[test]
    fn a_recent_google_answer_counts_as_connected() {
        assert!(sel(true, None).google_connected());
        assert!(!sel(false, None).google_connected());
        assert!(sel(false, Some(Instant::now())).google_connected());
        let stale = Instant::now().checked_sub(GOOGLE_ANSWER_FRESH + Duration::from_secs(1));
        if let Some(t) = stale {
            assert!(!sel(false, Some(t)).google_connected());
        }
    }
}
