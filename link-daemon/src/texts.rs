//! Texts through Google Messages (M2): the `edex-link-gm` sidecar (libgm, AGPL, a separate
//! process) supervised by the daemon. Its pairing session lives in the Secret Service
//! (`application=edex-de service=edex-link-gm url=google-messages`), never in files.
//!
//! [`Texts`] only runs the sidecar: requests get their answer by id; everything else the sidecar
//! says (messages, pairing steps, errors nobody waits for) plus `{"event":"state",…}` on every
//! connection change goes to the `ups` channel, which the texts hub ([`crate::texts_hub`]) turns
//! into the public `texts.*` events.

use std::collections::HashMap;
use std::path::PathBuf;
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{mpsc, oneshot, Mutex};
use tracing::{info, warn};

const SECRET_SERVICE: &str = "edex-link-gm";
const SECRET_KEY: &str = "google-messages";
const SECRET_LABEL: &str = "eDEX Link: Google Messages pairing";
/// Requests the phone must answer (through Google) get this long.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(70);

/// Where the sidecar binary is: `EDEX_LINK_GM`, the package's libexec dir, or the user's.
pub fn sidecar_path() -> Option<PathBuf> {
    if let Ok(p) = std::env::var("EDEX_LINK_GM") {
        return Some(p.into());
    }
    let home = std::env::var("HOME").unwrap_or_default();
    [
        "/usr/lib/edex-de/edex-link-gm".to_string(),
        format!("{home}/.local/share/edex-link/bin/edex-link-gm"),
    ]
    .into_iter()
    .map(PathBuf::from)
    .find(|p| p.exists())
}

/// Session storage; the Secret Service in the daemon, a map in tests.
pub trait SessionStore: Send + Sync + 'static {
    fn load(&self) -> Option<String>;
    fn store(&self, blob: &str);
    fn delete(&self);
}

pub struct Keyring;

impl SessionStore for Keyring {
    fn load(&self) -> Option<String> {
        aetheris_client::secret::load_secret(SECRET_SERVICE, SECRET_KEY)
            .map_err(|e| warn!("texts: reading the keyring: {e:#}"))
            .ok()
            .flatten()
    }
    fn store(&self, blob: &str) {
        if let Err(e) =
            aetheris_client::secret::store_secret(SECRET_SERVICE, SECRET_KEY, SECRET_LABEL, blob)
        {
            warn!("texts: saving the session to the keyring: {e:#}");
        }
    }
    fn delete(&self) {
        let _ = aetheris_client::secret::delete_secret(SECRET_SERVICE, SECRET_KEY);
    }
}

/// In-memory session store (tests; `EDEX_LINK_TEXTS_MEMORY=1`).
#[derive(Default)]
pub struct MemoryStore(std::sync::Mutex<Option<String>>);

impl SessionStore for MemoryStore {
    fn load(&self) -> Option<String> {
        self.0.lock().expect("store").clone()
    }
    fn store(&self, blob: &str) {
        *self.0.lock().expect("store") = Some(blob.into());
    }
    fn delete(&self) {
        *self.0.lock().expect("store") = None;
    }
}

type Pending = Arc<Mutex<HashMap<String, oneshot::Sender<Value>>>>;

/// Handle to the running sidecar.
#[derive(Clone)]
pub struct Texts {
    tx: mpsc::Sender<Value>,
    pending: Pending,
    state: Arc<Mutex<Value>>,
    timeout: Duration,
}

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

impl Texts {
    /// Start supervising the sidecar at `bin`; what it says unasked goes to `ups`.
    pub fn start(
        bin: PathBuf,
        store: Arc<dyn SessionStore>,
        ups: mpsc::UnboundedSender<Value>,
    ) -> Texts {
        let (tx, rx) = mpsc::channel::<Value>(64);
        let pending: Pending = Arc::default();
        let state = Arc::new(Mutex::new(
            json!({"paired": false, "connected": false, "phone": null}),
        ));
        tokio::spawn(supervise(
            bin,
            store,
            ups,
            rx,
            pending.clone(),
            state.clone(),
        ));
        Texts {
            tx,
            pending,
            state,
            timeout: REQUEST_TIMEOUT,
        }
    }

    /// Shorter request timeout (tests).
    pub fn with_timeout(mut self, t: Duration) -> Texts {
        self.timeout = t;
        self
    }

    pub async fn status(&self) -> Value {
        self.state.lock().await.clone()
    }

    /// Send a command; wait for the sidecar's answer with the same id (or an error).
    pub async fn request(&self, mut cmd: Value) -> Value {
        let id = format!("d{}", NEXT_ID.fetch_add(1, Ordering::Relaxed));
        cmd["id"] = json!(id);
        let (tx, rx) = oneshot::channel();
        self.pending.lock().await.insert(id.clone(), tx);
        if self.tx.send(cmd).await.is_err() {
            self.pending.lock().await.remove(&id);
            return json!({"ok": false, "error": "texts not running"});
        }
        match tokio::time::timeout(self.timeout, rx).await {
            Ok(Ok(v)) => v,
            _ => {
                self.pending.lock().await.remove(&id);
                json!({"ok": false, "error": "no answer from the phone"})
            }
        }
    }

    /// Fire and forget (pairing: its events arrive on the event stream).
    pub async fn send(&self, cmd: Value) -> bool {
        self.tx.send(cmd).await.is_ok()
    }
}

async fn supervise(
    bin: PathBuf,
    store: Arc<dyn SessionStore>,
    ups: mpsc::UnboundedSender<Value>,
    mut cmds: mpsc::Receiver<Value>,
    pending: Pending,
    state: Arc<Mutex<Value>>,
) {
    let mut backoff = Duration::from_secs(1);
    loop {
        let started = std::time::Instant::now();
        let mut child = match tokio::process::Command::new(&bin)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            // The sidecar's own log (warnings, libgm errors) lands in the daemon's journal.
            .stderr(Stdio::inherit())
            .kill_on_drop(true)
            .spawn()
        {
            Ok(c) => c,
            Err(e) => {
                warn!("texts: cannot start {}: {e}", bin.display());
                tokio::time::sleep(Duration::from_secs(30)).await;
                continue;
            }
        };
        let mut stdin = child.stdin.take().expect("piped");
        let mut lines = BufReader::new(child.stdout.take().expect("piped")).lines();
        // A stored session reconnects at once.
        let session = {
            let s = store.clone();
            tokio::task::spawn_blocking(move || s.load())
                .await
                .ok()
                .flatten()
        };
        if let Some(blob) = session.and_then(|b| serde_json::from_str::<Value>(&b).ok()) {
            let mut s = state.lock().await;
            s["paired"] = json!(true);
            let _ = ups.send(state_event(&s));
            drop(s);
            let _ = stdin
                .write_all(format!("{}\n", json!({"cmd": "load", "session": blob})).as_bytes())
                .await;
        }
        loop {
            tokio::select! {
                cmd = cmds.recv() => {
                    let Some(cmd) = cmd else { return };
                    if stdin.write_all(format!("{cmd}\n").as_bytes()).await.is_err() {
                        break;
                    }
                }
                line = lines.next_line() => {
                    let Ok(Some(line)) = line else { break };
                    let Ok(v) = serde_json::from_str::<Value>(&line) else { continue };
                    on_event(v, &store, &ups, &pending, &state).await;
                }
            }
        }
        let _ = child.kill().await;
        {
            let mut s = state.lock().await;
            s["connected"] = json!(false);
            let _ = ups.send(state_event(&s));
        }
        warn!("texts: the sidecar stopped; restarting");
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_secs(1);
        }
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(60));
    }
}

fn state_event(s: &Value) -> Value {
    let mut e = s.clone();
    e["event"] = json!("state");
    e
}

async fn on_event(
    v: Value,
    store: &Arc<dyn SessionStore>,
    ups: &mpsc::UnboundedSender<Value>,
    pending: &Pending,
    state: &Arc<Mutex<Value>>,
) {
    let ev = v["event"].as_str().unwrap_or_default().to_string();
    match ev.as_str() {
        // Never published: straight into the keyring.
        "session" => {
            if let Some(blob) = v.get("session").map(|b| b.to_string()) {
                let s = store.clone();
                let _ = tokio::task::spawn_blocking(move || s.store(&blob)).await;
                let mut st = state.lock().await;
                if st["paired"] != true {
                    st["paired"] = json!(true);
                    let _ = ups.send(state_event(&st));
                }
            }
            return;
        }
        "ready" => {
            let mut s = state.lock().await;
            s["connected"] = json!(true);
            let _ = ups.send(state_event(&s));
        }
        "phone" => {
            let mut s = state.lock().await;
            s["phone"] = v["responding"].clone();
            let _ = ups.send(state_event(&s));
        }
        "paired" => info!("texts: paired with Google Messages"),
        "unpaired" => {
            let s = store.clone();
            let _ = tokio::task::spawn_blocking(move || s.delete()).await;
            let mut st = state.lock().await;
            st["paired"] = json!(false);
            st["connected"] = json!(false);
            let _ = ups.send(state_event(&st));
        }
        // The sidecar's connection to Google stopped for good (credentials rejected, signed out
        // of the Google account): libgm does not reconnect, so the link is down until a re-pair.
        // The error itself still goes up below (`texts.error`).
        "error" if v["fatal"] == true => {
            let mut s = state.lock().await;
            s["connected"] = json!(false);
            let _ = ups.send(state_event(&s));
        }
        _ => {}
    }
    // Answers to requests carry their id; anything nobody waits for (pairing runs without a
    // waiter) goes up, errors included, so nothing is lost silently.
    let waiter = match v["id"].as_str() {
        Some(id) => pending.lock().await.remove(id),
        None => None,
    };
    match waiter {
        Some(tx) => {
            let mut answer = v.clone();
            answer["ok"] = json!(ev != "error" && answer.get("ok") != Some(&json!(false)));
            let _ = tx.send(answer);
        }
        None => {
            if ev == "error" {
                warn!(error = %v["error"], "texts: sidecar error");
            }
            if !matches!(ev.as_str(), "ready" | "phone" | "settings" | "hello") {
                let _ = ups.send(v);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Mem(std::sync::Mutex<Option<String>>);
    impl SessionStore for Mem {
        fn load(&self) -> Option<String> {
            self.0.lock().unwrap().clone()
        }
        fn store(&self, blob: &str) {
            *self.0.lock().unwrap() = Some(blob.into());
        }
        fn delete(&self) {
            *self.0.lock().unwrap() = None;
        }
    }

    /// A stand-in sidecar (shell script) that speaks the JSON-lines protocol.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn requests_session_and_events() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("fake-gm");
        std::fs::write(
            &bin,
            r#"#!/usr/bin/env python3
import json, sys
print(json.dumps({"event": "hello"}), flush=True)
for line in sys.stdin:
    r = json.loads(line)
    if r["cmd"] == "load":
        print(json.dumps({"event": "ready", "conversations": 2}), flush=True)
    elif r["cmd"] == "conversations":
        print(json.dumps({"event": "conversations", "id": r["id"], "items": [{"id": "1", "name": "Sam", "rcs": True}]}), flush=True)
    elif r["cmd"] == "send":
        print(json.dumps({"event": "sent", "id": r["id"], "ok": True, "status": "SUCCESS"}), flush=True)
        print(json.dumps({"event": "message", "message": {"id": "m1", "text": r["text"], "from_me": True}}), flush=True)
        print(json.dumps({"event": "session", "session": {"refreshed": True}}), flush=True)
"#,
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let store = Arc::new(Mem(std::sync::Mutex::new(Some(r#"{"old": true}"#.into()))));
        let (ups, mut rx) = mpsc::unbounded_channel();
        let t = Texts::start(bin, store.clone(), ups);
        let list = t
            .request(json!({"cmd": "conversations", "limit": 10}))
            .await;
        assert_eq!(list["ok"], true);
        assert_eq!(list["items"][0]["name"], "Sam");
        let sent = t
            .request(json!({"cmd": "send", "conversation": "1", "text": "hi"}))
            .await;
        assert_eq!(sent["status"], "SUCCESS");
        let mut saw = false;
        while let Ok(Some(e)) = tokio::time::timeout(Duration::from_secs(2), rx.recv()).await {
            assert_ne!(e["event"], "session", "the session is never published");
            if e["event"] == "message" {
                saw = true;
                break;
            }
        }
        assert!(saw);
        tokio::time::sleep(Duration::from_millis(300)).await;
        assert_eq!(store.load().as_deref(), Some(r#"{"refreshed":true}"#));
        assert_eq!(t.status().await["connected"], true);
    }

    /// A fatal listen error (Google rejected the session) marks texts disconnected.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn fatal_error_marks_disconnected() {
        let d = tempfile::tempdir().unwrap();
        let bin = d.path().join("fake-gm");
        std::fs::write(
            &bin,
            r#"#!/usr/bin/env python3
import json, sys
for line in sys.stdin:
    r = json.loads(line)
    if r["cmd"] == "load":
        print(json.dumps({"event": "ready", "conversations": 0}), flush=True)
        print(json.dumps({"event": "error", "error": "listen: 401", "fatal": True}), flush=True)
"#,
        )
        .unwrap();
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&bin, std::fs::Permissions::from_mode(0o755)).unwrap();
        let store = Arc::new(Mem(std::sync::Mutex::new(Some(r#"{"old": true}"#.into()))));
        let (ups, mut rx) = mpsc::unbounded_channel();
        let t = Texts::start(bin, store, ups);
        let mut states = vec![];
        while let Ok(Some(e)) = tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
            if e["event"] == "state" {
                states.push(e["connected"].clone());
            }
            if e["event"] == "error" {
                break;
            }
        }
        // (The hub may first hear the starting state, not yet connected.)
        assert!(states.ends_with(&[json!(true), json!(false)]), "{states:?}");
        assert_eq!(t.status().await["connected"], false);
        assert_eq!(t.status().await["paired"], true);
    }
}
