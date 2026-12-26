//! `edex-linkd`: the laptop side of eDEX Link (docs/link/PROTOCOL.md).
//!
//! One task, the [`Manager`], owns the pairing store, each pair's session and the set of
//! authenticated links. Link tasks (LAN/tailnet TCP today; Bluetooth and relay plug in the same
//! way) do TLS and framing and pass frames to the manager over a channel. The manager picks the
//! active link (lan → bt → tailnet → relay), replays the outbox after every `hello`, sends acks
//! and keepalives, persists the session, and publishes what the phone sends as JSON events on the
//! control socket (`edex-de` and the `edex-link` CLI).

pub mod actions;
pub mod bt;
pub mod control;
pub mod files;
pub mod net;
pub mod phone;
pub mod relay;
pub mod store;
pub mod texts;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, RwLock};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tokio::sync::{broadcast, mpsc, oneshot};
use tracing::{info, warn};

use link_proto::frame::Frame;
use link_proto::session::{HelloOutcome, Incoming, Session};
use link_proto::{
    Envelope, Hello, LinkCandidates, LinkUse, Message, PairRequest, PairResult, Ping,
};

use store::{random_hex, Pair, Store};

pub const FEATURES: &[&str] = &[
    "status", "notif", "clip", "files", "find", "texts", "media", "calls",
];

/// Link types in priority order (PROTOCOL.md §6).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LinkKind {
    Lan,
    Bt,
    P2p,
    Tailnet,
    Relay,
}

impl LinkKind {
    pub fn as_str(self) -> &'static str {
        match self {
            LinkKind::Lan => "lan",
            LinkKind::Bt => "bt",
            LinkKind::P2p => "p2p",
            LinkKind::Tailnet => "tailnet",
            LinkKind::Relay => "relay",
        }
    }
}

/// What goes to a link task.
#[derive(Debug)]
pub enum LinkOut {
    Json(String),
    Frame(Frame),
    Close,
}

/// Daemon settings.
#[derive(Debug, Clone)]
pub struct Config {
    pub state_dir: PathBuf,
    pub control_socket: PathBuf,
    pub listen: std::net::SocketAddr,
    pub relay: Option<String>,
    /// Keepalive interval on links (PROTOCOL.md §5.4).
    pub keepalive: Duration,
    /// Address candidates override (tests); `None` = discover from the system.
    pub candidates: Option<LinkCandidates>,
    /// Confirm pairings without the user (interop testing only; `EDEX_LINK_AUTO_CONFIRM=1`).
    pub auto_confirm: bool,
    /// Where received files go (`None`: ~/Downloads/eDEX Link).
    pub download_dir: Option<PathBuf>,
    /// Act on the desktop: the phone's clipboard onto the Wayland clipboard, ringing for
    /// "find my laptop". Off in tests.
    pub desktop_actions: bool,
}

impl Config {
    pub fn from_env() -> Config {
        let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
        let data =
            std::env::var("XDG_DATA_HOME").unwrap_or_else(|_| format!("{home}/.local/share"));
        let runtime = std::env::var("XDG_RUNTIME_DIR").unwrap_or_else(|_| "/tmp".into());
        Config {
            state_dir: PathBuf::from(data).join("edex-link"),
            control_socket: PathBuf::from(runtime).join("edex-link.sock"),
            listen: std::net::SocketAddr::from(([0, 0, 0, 0], link_proto::PORT)),
            relay: Some(link_proto::RELAY_URL.to_string()),
            keepalive: Duration::from_secs(link_proto::KEEPALIVE_ACTIVE_S),
            candidates: None,
            auto_confirm: false,
            download_dir: None,
            desktop_actions: true,
        }
    }
}

/// The open pairing window (PROTOCOL.md §7).
#[derive(Debug, Clone)]
pub struct PairWindow {
    pub code: String,
    pub expires: Instant,
}

/// What TLS may accept right now, shared with the link tasks' verifier.
#[derive(Default)]
pub struct Policy {
    pub paired: Vec<String>,
    pub window: Option<PairWindow>,
}

impl Policy {
    pub fn window_open(&self) -> Option<&PairWindow> {
        self.window.as_ref().filter(|w| Instant::now() < w.expires)
    }
}

/// Manager input.
pub enum Ev {
    /// A link authenticated as a paired phone.
    Up {
        id: u64,
        kind: LinkKind,
        fp: String,
        tx: mpsc::Sender<LinkOut>,
    },
    In {
        id: u64,
        frame: Frame,
    },
    Down {
        id: u64,
    },
    /// A pairing request passed the code check; the user must confirm (reply: the pair.result body).
    PairPending {
        fp: String,
        req: PairRequest,
        sas: String,
        reply: oneshot::Sender<Option<PairResult>>,
    },
    Control {
        req: Value,
        reply: oneshot::Sender<Value>,
    },
}

struct LinkHandle {
    kind: LinkKind,
    fp: String,
    tx: mpsc::Sender<LinkOut>,
    ready: bool,
    last_rx: Instant,
    last_ping: Instant,
    ping_n: u32,
}

struct PendingPair {
    fp: String,
    req: PairRequest,
    sas: String,
    reply: oneshot::Sender<Option<PairResult>>,
}

#[derive(Debug, PartialEq)]
enum Health {
    Fine,
    Ping,
    Dead,
}

/// §5.4 on one link, with the peer pinging every `every`: dead after 2 intervals + 5 s without a
/// frame; a ping of our own only when nothing was received (and we didn't ping) for an interval.
/// So while the phone's ping/pong flows, the laptop adds none (no second radio wake on the phone).
fn link_health(now: Instant, last_rx: Instant, last_ping: Instant, every: Duration) -> Health {
    if now.duration_since(last_rx) > every * 2 + Duration::from_secs(5) {
        Health::Dead
    } else if now.duration_since(last_rx.max(last_ping)) >= every {
        Health::Ping
    } else {
        Health::Fine
    }
}

/// The phone's announced keepalive, within sane bounds.
fn peer_keepalive(keepalive_s: u64) -> Duration {
    Duration::from_secs(keepalive_s.clamp(5, 900))
}

pub struct Manager {
    cfg: Config,
    store: Store,
    policy: Arc<RwLock<Policy>>,
    events: broadcast::Sender<String>,
    sessions: HashMap<String, Session>,
    links: HashMap<u64, LinkHandle>,
    active: HashMap<String, u64>,
    status: HashMap<String, Value>,
    pending: Option<PendingPair>,
    dirty: bool,
    files: files::Files,
    ringer: Option<actions::Ringer>,
    /// The addresses last sent in `link.candidates`, re-checked every few seconds so the phone
    /// learns a new LAN address (another Wi-Fi, DHCP renew) without a new pairing offer.
    announced: Option<LinkCandidates>,
    next_addr_check: Instant,
    /// The phone's keepalive interval from its `link.policy` (§6.5), per paired phone; until it
    /// says, `cfg.keepalive`.
    peer_keepalive: HashMap<String, Duration>,
}

/// Handles the rest of the daemon uses.
#[derive(Clone)]
pub struct Shared {
    pub tx: mpsc::Sender<Ev>,
    pub policy: Arc<RwLock<Policy>>,
    pub events: broadcast::Sender<String>,
    pub identity: link_net::Identity,
    /// Texts through Google Messages (the sidecar), when it is installed.
    pub texts: Option<texts::Texts>,
}

impl Manager {
    pub fn new(cfg: Config) -> anyhow::Result<(Manager, Shared, mpsc::Receiver<Ev>)> {
        let store = Store::open(&cfg.state_dir)?;
        let policy = Arc::new(RwLock::new(Policy {
            paired: store.state.pairs.iter().map(|p| p.fp.clone()).collect(),
            window: None,
        }));
        let (tx, rx) = mpsc::channel(1024);
        let (events, _) = broadcast::channel(1024);
        let sessions = store
            .state
            .pairs
            .iter()
            .map(|p| (p.fp.clone(), Session::restore(p.session.clone())))
            .collect();
        let shared = Shared {
            tx,
            policy: policy.clone(),
            events: events.clone(),
            identity: store.identity.clone(),
            texts: None,
        };
        let files = cfg
            .download_dir
            .clone()
            .map(files::Files::with_dir)
            .unwrap_or_default();
        Ok((
            Manager {
                cfg,
                store,
                policy,
                events,
                sessions,
                links: HashMap::new(),
                active: HashMap::new(),
                status: HashMap::new(),
                pending: None,
                dirty: false,
                files,
                ringer: None,
                announced: None,
                next_addr_check: Instant::now(),
                peer_keepalive: HashMap::new(),
            },
            shared,
            rx,
        ))
    }

    fn emit(&self, event: &str, mut v: Value) {
        v["event"] = json!(event);
        let _ = self.events.send(v.to_string());
    }

    pub async fn run(mut self, mut rx: mpsc::Receiver<Ev>) {
        let mut tick = tokio::time::interval(Duration::from_millis(100));
        let mut last_save = Instant::now();
        loop {
            tokio::select! {
                ev = rx.recv() => match ev {
                    Some(ev) => self.handle(ev).await,
                    None => break,
                },
                _ = tick.tick() => {
                    self.on_tick().await;
                    if self.dirty && last_save.elapsed() > Duration::from_secs(1) {
                        self.persist();
                        last_save = Instant::now();
                    }
                }
            }
        }
        self.persist();
    }

    fn persist(&mut self) {
        for p in self.store.state.pairs.iter_mut() {
            if let Some(s) = self.sessions.get(&p.fp) {
                p.session = s.snapshot();
            }
        }
        if let Err(e) = self.store.save() {
            warn!("saving state: {e:#}");
        }
        self.dirty = false;
    }

    fn sync_policy(&self) {
        let mut p = self.policy.write().expect("policy lock");
        p.paired = self
            .store
            .state
            .pairs
            .iter()
            .map(|p| p.fp.clone())
            .collect();
    }

    async fn send_link(&self, id: u64, out: LinkOut) {
        if let Some(l) = self.links.get(&id) {
            let _ = l.tx.send(out).await;
        }
    }

    /// Send a message to the phone `fp`: reliable ones are sequenced and kept for replay; they go
    /// out now on the active link if there is one.
    async fn send_msg(&mut self, fp: &str, msg: Message) {
        let Some(s) = self.sessions.get_mut(fp) else {
            return;
        };
        let env = s.send(msg);
        self.dirty = true;
        if let Some(id) = self.active.get(fp).copied() {
            self.send_link(id, LinkOut::Json(env.to_json())).await;
        }
    }

    fn base_hello(&self, kind: LinkKind) -> Hello {
        Hello {
            proto: link_proto::PROTO,
            min_proto: link_proto::MIN_PROTO,
            device_id: self.store.state.device_id.clone(),
            name: self.store.state.name.clone(),
            kind: "laptop".into(),
            app: format!("edex-linkd {}", env!("CARGO_PKG_VERSION")),
            link: kind.as_str().into(),
            session: String::new(),
            last_rx: 0,
            features: FEATURES.iter().map(|s| s.to_string()).collect(),
        }
    }

    async fn handle(&mut self, ev: Ev) {
        match ev {
            Ev::Up { id, kind, fp, tx } => {
                info!(id, kind = kind.as_str(), "link up");
                let now = Instant::now();
                self.links.insert(
                    id,
                    LinkHandle {
                        kind,
                        fp: fp.clone(),
                        tx,
                        ready: false,
                        last_rx: now,
                        last_ping: now,
                        ping_n: 0,
                    },
                );
                if let Some(s) = self.sessions.get(&fp) {
                    let hello = s.hello(self.base_hello(kind));
                    self.send_link(
                        id,
                        LinkOut::Json(
                            Envelope::new(0, Some(s.last_rx()), Message::Hello(hello)).to_json(),
                        ),
                    )
                    .await;
                }
            }
            Ev::Down { id } => {
                if let Some(l) = self.links.remove(&id) {
                    info!(id, kind = l.kind.as_str(), "link down");
                    if self.active.get(&l.fp) == Some(&id) {
                        self.active.remove(&l.fp);
                        self.select_active(&l.fp).await;
                    }
                }
            }
            Ev::In { id, frame } => self.on_frame(id, frame).await,
            Ev::PairPending {
                fp,
                req,
                sas,
                reply,
            } => {
                self.emit(
                    "pair.sas",
                    json!({"sas": sas, "name": req.name, "model": req.model}),
                );
                self.pending = Some(PendingPair {
                    fp,
                    req,
                    sas,
                    reply,
                });
                if self.cfg.auto_confirm {
                    warn!("auto-confirming the pairing (EDEX_LINK_AUTO_CONFIRM)");
                    let _ = self.control(json!({"cmd": "pair.confirm"})).await;
                }
            }
            Ev::Control { req, reply } => {
                let answer = self.control(req).await;
                let _ = reply.send(answer);
            }
        }
    }

    async fn on_frame(&mut self, id: u64, frame: Frame) {
        let Some(link) = self.links.get_mut(&id) else {
            return;
        };
        link.last_rx = Instant::now();
        let (fp, kind) = (link.fp.clone(), link.kind);
        let text = match frame {
            Frame::Json(t) => t,
            // File chunks: unsequenced, from any authenticated link.
            Frame::Binary { header, data } => {
                let outs = self.files.on_chunk(&header, &data);
                self.apply_files(&fp, outs).await;
                return;
            }
        };
        let env = match Envelope::parse(&text) {
            Ok(e) => e,
            Err(e) => {
                warn!(id, "bad envelope: {e}");
                self.send_link(id, LinkOut::Close).await;
                return;
            }
        };
        let Some(session) = self.sessions.get_mut(&fp) else {
            return;
        };
        let incoming = session.receive(env);
        self.dirty = true;
        let msg = match incoming {
            Incoming::Deliver(m) => m,
            Incoming::Duplicate | Incoming::Gap => return,
        };
        match msg {
            Message::Hello(peer) => {
                if peer.proto < link_proto::MIN_PROTO {
                    warn!(id, proto = peer.proto, "peer protocol too old");
                    self.send_link(id, LinkOut::Close).await;
                    return;
                }
                let new_id = random_hex(16);
                let outcome = session.on_peer_hello(&peer, true, &new_id);
                if let Some(l) = self.links.get_mut(&id) {
                    l.ready = true;
                }
                match outcome {
                    HelloOutcome::Resume(frames) => {
                        info!(id, replay = frames.len(), "session resumed");
                        for f in frames {
                            self.send_link(id, LinkOut::Json(f)).await;
                        }
                    }
                    HelloOutcome::Reset(env) => {
                        info!(id, "session reset");
                        self.send_link(id, LinkOut::Json(env.to_json())).await;
                    }
                    HelloOutcome::AwaitReset => {}
                }
                let cands = self.candidates();
                self.announced = Some(cands.clone());
                self.send_link(
                    id,
                    LinkOut::Json(Envelope::new(0, None, Message::LinkCandidates(cands)).to_json()),
                )
                .await;
                if let Some(p) = self.store.pair_by_fp_mut(&fp) {
                    p.last_seen = now_ms();
                }
                self.select_active(&fp).await;
            }
            Message::Ping(p) => {
                self.send_link(
                    id,
                    LinkOut::Json(Envelope::new(0, None, Message::Pong(p)).to_json()),
                )
                .await;
            }
            Message::Pong(_) | Message::Ack(_) => {}
            Message::LinkPolicy(p) => {
                self.peer_keepalive
                    .insert(fp.clone(), peer_keepalive(p.keepalive_s));
                let (t, b) = Message::LinkPolicy(p).to_parts();
                self.emit("phone", json!({"t": t, "b": b, "link": kind.as_str()}));
            }
            Message::ClipSet(c) => {
                if self.cfg.desktop_actions {
                    actions::set_clipboard(&c.text);
                }
                self.emit("phone", json!({"t": "clip.set", "b": {"text": c.text, "time": c.time}, "link": kind.as_str()}));
            }
            Message::FindRing(r) => {
                if self.cfg.desktop_actions {
                    self.ringer
                        .get_or_insert_with(actions::Ringer::default)
                        .set(r.on);
                }
                self.send_msg(
                    &fp,
                    Message::FindState(link_proto::FindState { ringing: r.on }),
                )
                .await;
                self.emit(
                    "phone",
                    json!({"t": "find.ring", "b": {"on": r.on}, "link": kind.as_str()}),
                );
            }
            Message::FileOffer(o) => {
                let outs = self.files.on_offer(o);
                self.apply_files(&fp, outs).await;
            }
            Message::FileAccept(a) => {
                let link = self.chunk_link(&fp);
                let outs = self.files.on_accept(a, link);
                self.apply_files(&fp, outs).await;
            }
            Message::FileProgress(p) => {
                let outs = self.files.on_progress(p);
                self.apply_files(&fp, outs).await;
            }
            Message::FileDone(d) => {
                let outs = self.files.on_done(d);
                self.apply_files(&fp, outs).await;
            }
            Message::FileReject(r) => {
                let outs = self.files.on_reject(r);
                self.apply_files(&fp, outs).await;
            }
            Message::FileCancel(c) => {
                let outs = self.files.on_cancel(&c.xfer_id);
                self.apply_files(&fp, outs).await;
            }
            Message::PairRevoke(_) => {
                info!("phone unpaired");
                self.remove_pair(&fp).await;
            }
            other => {
                let (t, b) = other.to_parts();
                if t.starts_with("status.") {
                    self.status.insert(t.clone(), b.clone());
                }
                self.emit("phone", json!({"t": t, "b": b, "link": kind.as_str()}));
            }
        }
    }

    /// The link file chunks go on, with its chunk size (smaller on Bluetooth).
    fn chunk_link(&self, fp: &str) -> Option<(mpsc::Sender<LinkOut>, usize)> {
        let l = self.active.get(fp).and_then(|id| self.links.get(id))?;
        let size = if l.kind == LinkKind::Bt {
            link_proto::CHUNK_BT
        } else {
            link_proto::CHUNK
        };
        Some((l.tx.clone(), size))
    }

    async fn apply_files(&mut self, fp: &str, outs: Vec<files::Out>) {
        for o in outs {
            match o {
                files::Out::Send(m) => self.send_msg(fp, m).await,
                files::Out::Event(v) => {
                    let _ = self.events.send(v.to_string());
                }
            }
        }
    }

    async fn remove_pair(&mut self, fp: &str) {
        self.peer_keepalive.remove(fp);
        self.store.state.pairs.retain(|p| p.fp != fp);
        self.sessions.remove(fp);
        self.active.remove(fp);
        let ids: Vec<u64> = self
            .links
            .iter()
            .filter(|(_, l)| l.fp == fp)
            .map(|(i, _)| *i)
            .collect();
        for id in ids {
            self.send_link(id, LinkOut::Close).await;
            self.links.remove(&id);
        }
        self.sync_policy();
        self.persist();
        self.emit("unpaired", json!({}));
    }

    /// The laptop leads: the best ready link becomes active (make-before-break: the old link
    /// stays open, it just stops carrying reliable frames).
    async fn select_active(&mut self, fp: &str) {
        let best = self
            .links
            .iter()
            .filter(|(_, l)| l.fp == fp && l.ready)
            .min_by_key(|(id, l)| (l.kind, **id))
            .map(|(id, l)| (*id, l.kind));
        let current = self.active.get(fp).copied();
        match best {
            Some((id, kind)) if current != Some(id) => {
                self.active.insert(fp.to_string(), id);
                info!(id, kind = kind.as_str(), "active link");
                self.send_link(
                    id,
                    LinkOut::Json(
                        Envelope::new(
                            0,
                            None,
                            Message::LinkUse(LinkUse {
                                link: kind.as_str().into(),
                            }),
                        )
                        .to_json(),
                    ),
                )
                .await;
                // Anything still unacked goes out on the new link too (seq dedupes it).
                if let Some(s) = self.sessions.get_mut(fp) {
                    let frames = s.replay(0);
                    for f in frames {
                        self.send_link(id, LinkOut::Json(f)).await;
                    }
                }
                self.emit("link", json!({"state": "connected", "link": kind.as_str()}));
                let link = self.chunk_link(fp);
                self.files.set_link(link);
            }
            None if current.is_none() => {
                self.emit("link", json!({"state": "offline"}));
                self.files.set_link(None);
            }
            _ => {}
        }
    }

    /// Re-announce our addresses on every ready link when they changed (PROTOCOL.md §6.1).
    async fn check_addresses(&mut self) {
        if self.cfg.candidates.is_some() || !self.links.values().any(|l| l.ready) {
            return;
        }
        let port = self.cfg.listen.port();
        let Ok(mut c) = tokio::task::spawn_blocking(move || net::local_candidates(port)).await
        else {
            return;
        };
        c.bt = bt::local_address().map(|addr| link_proto::BtCandidate {
            addr,
            rfcomm_uuid: link_proto::BT_RFCOMM_UUID.into(),
            psm: 0,
        });
        c.relay = self
            .cfg
            .relay
            .clone()
            .map(|url| link_proto::RelayCandidate { url });
        if self.announced.as_ref() == Some(&c) {
            return;
        }
        info!(lan = ?c.lan.iter().map(|h| h.host.as_str()).collect::<Vec<_>>(), "addresses changed, re-announcing");
        self.announced = Some(c.clone());
        let ids: Vec<u64> = self
            .links
            .iter()
            .filter(|(_, l)| l.ready)
            .map(|(id, _)| *id)
            .collect();
        for id in ids {
            let env = Envelope::new(0, None, Message::LinkCandidates(c.clone()));
            self.send_link(id, LinkOut::Json(env.to_json())).await;
        }
    }

    async fn on_tick(&mut self) {
        let now = Instant::now();
        if now >= self.next_addr_check {
            self.next_addr_check = now + Duration::from_secs(10);
            self.check_addresses().await;
        }
        let mut dead = Vec::new();
        let mut pings = Vec::new();
        for (id, l) in self.links.iter_mut() {
            let every = self
                .peer_keepalive
                .get(&l.fp)
                .copied()
                .unwrap_or(self.cfg.keepalive);
            match link_health(now, l.last_rx, l.last_ping, every) {
                Health::Dead => dead.push(*id),
                Health::Ping => {
                    l.last_ping = now;
                    l.ping_n = l.ping_n.wrapping_add(1);
                    pings.push((*id, l.ping_n));
                }
                Health::Fine => {}
            }
        }
        for (id, n) in pings {
            self.send_link(
                id,
                LinkOut::Json(Envelope::new(0, None, Message::Ping(Ping { n })).to_json()),
            )
            .await;
        }
        for id in dead {
            warn!(id, "link silent too long: closing");
            self.send_link(id, LinkOut::Close).await;
            self.handle(Ev::Down { id }).await;
        }
        // Acks owed for more than a tick go out on their own.
        let owed: Vec<(String, u64)> = self
            .sessions
            .iter()
            .filter(|(_, s)| s.ack_owed())
            .filter_map(|(fp, _)| self.active.get(fp).map(|id| (fp.clone(), *id)))
            .collect();
        for (fp, id) in owed {
            if let Some(s) = self.sessions.get_mut(&fp) {
                let env = s.send(Message::Ack(Default::default()));
                self.send_link(id, LinkOut::Json(env.to_json())).await;
            }
        }
        // An expired pairing window closes by itself.
        let expired = self
            .policy
            .read()
            .expect("policy")
            .window
            .as_ref()
            .is_some_and(|w| now >= w.expires);
        if expired {
            self.policy.write().expect("policy").window = None;
            self.emit("pair.closed", json!({"reason": "expired"}));
        }
    }

    fn candidates(&self) -> LinkCandidates {
        if let Some(c) = &self.cfg.candidates {
            return c.clone();
        }
        let mut c = net::local_candidates(self.cfg.listen.port());
        c.bt = bt::local_address().map(|addr| link_proto::BtCandidate {
            addr,
            rfcomm_uuid: link_proto::BT_RFCOMM_UUID.into(),
            psm: 0,
        });
        c.relay = self
            .cfg
            .relay
            .clone()
            .map(|url| link_proto::RelayCandidate { url });
        c
    }

    fn first_fp(&self) -> Option<String> {
        self.store.state.pairs.first().map(|p| p.fp.clone())
    }

    async fn control(&mut self, req: Value) -> Value {
        let cmd = req["cmd"].as_str().unwrap_or_default().to_string();
        match cmd.as_str() {
            "status" => {
                let pairs: Vec<Value> = self
                    .store
                    .state
                    .pairs
                    .iter()
                    .map(|p| {
                        let link = self.active.get(&p.fp).and_then(|id| self.links.get(id)).map(|l| l.kind.as_str());
                        let standby: Vec<&str> = self.links.values().filter(|l| l.fp == p.fp && l.ready && Some(l.kind.as_str()) != link).map(|l| l.kind.as_str()).collect();
                        json!({"name": p.name, "device_id": p.device_id, "link": link, "standby": standby,
                               "pending": self.sessions.get(&p.fp).map(|s| s.pending()), "last_seen": p.last_seen})
                    })
                    .collect();
                json!({"ok": true, "device_id": self.store.state.device_id, "name": self.store.state.name,
                       "fp": self.store.identity.fp, "pairs": pairs, "status": self.status,
                       "pairing": self.policy.read().expect("policy").window_open().is_some()})
            }
            "pair.start" => {
                let mut rnd = [0u8; 16];
                getrandom::getrandom(&mut rnd).expect("randomness");
                let code = link_proto::pairing::code_from_random(&rnd);
                // the offer stays open 10 min by default; `ttl_s` (1 min .. 24 h) for pairing later
                let ttl = req["ttl_s"].as_u64().unwrap_or(600).clamp(60, 86_400);
                self.policy.write().expect("policy").window = Some(PairWindow {
                    code: code.clone(),
                    expires: Instant::now() + Duration::from_secs(ttl),
                });
                let c = self.candidates();
                let uri = link_proto::pairing::PairUri {
                    device_id: self.store.state.device_id.clone(),
                    name: self.store.state.name.clone(),
                    fp: self.store.identity.fp.clone(),
                    code: code.clone(),
                    port: self.cfg.listen.port(),
                    hosts: c
                        .lan
                        .iter()
                        .chain(c.tailnet.iter())
                        .map(|h| h.host.clone())
                        .collect(),
                    bt: c.bt.as_ref().map(|b| b.addr.clone()),
                    relay: self.cfg.relay.clone(),
                }
                .to_uri();
                self.emit("pair.open", json!({"uri": uri}));
                json!({"ok": true, "uri": uri, "code": code, "expires_s": ttl})
            }
            "pair.cancel" => {
                self.policy.write().expect("policy").window = None;
                if let Some(p) = self.pending.take() {
                    let _ = p.reply.send(None);
                }
                self.emit("pair.closed", json!({"reason": "cancelled"}));
                json!({"ok": true})
            }
            "pair.confirm" | "pair.reject" => {
                let Some(p) = self.pending.take() else {
                    return json!({"ok": false, "error": "no pairing waiting"});
                };
                // The phone stopped waiting (its request timed out or the link dropped): pairing
                // now would drop the current phone for one that was told "rejected".
                if p.reply.is_closed() {
                    self.policy.write().expect("policy").window = None;
                    self.emit("pair.closed", json!({"reason": "timeout"}));
                    return json!({"ok": false, "error": "the phone stopped waiting"});
                }
                if cmd == "pair.reject" {
                    let _ = p.reply.send(None);
                    self.policy.write().expect("policy").window = None;
                    self.emit("pair.closed", json!({"reason": "rejected"}));
                    return json!({"ok": true});
                }
                let session_id = random_hex(16);
                let pair_id = link_proto::pairing::pair_id(&self.store.identity.fp, &p.fp)
                    .unwrap_or_default();
                // One phone: a new pairing replaces every earlier one (its links are closed, its
                // session dropped), so commands and the relay go to the phone paired last.
                let old: Vec<String> = self
                    .store
                    .state
                    .pairs
                    .iter()
                    .map(|x| x.fp.clone())
                    .collect();
                for fp in old {
                    self.remove_pair(&fp).await;
                }
                self.store.state.pairs.push(Pair {
                    fp: p.fp.clone(),
                    device_id: p.req.device_id.clone(),
                    name: p.req.name.clone(),
                    pair_id: pair_id.clone(),
                    session: Session::new(session_id.clone()).snapshot(),
                    last_seen: now_ms(),
                });
                self.sessions
                    .insert(p.fp.clone(), Session::new(session_id.clone()));
                self.sync_policy();
                self.policy.write().expect("policy").window = None;
                self.persist();
                let _ = p.reply.send(Some(PairResult {
                    ok: true,
                    error: None,
                    device_id: Some(self.store.state.device_id.clone()),
                    name: Some(self.store.state.name.clone()),
                    session: Some(session_id),
                    pair_id: Some(pair_id),
                    relay: self.cfg.relay.clone(),
                }));
                self.emit("paired", json!({"name": p.req.name, "sas": p.sas}));
                json!({"ok": true})
            }
            "unpair" => match self.first_fp() {
                Some(fp) => {
                    self.send_msg(&fp, Message::PairRevoke(Default::default()))
                        .await;
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    self.remove_pair(&fp).await;
                    json!({"ok": true})
                }
                None => json!({"ok": false, "error": "not paired"}),
            },
            "file.send" => {
                let Some(fp) = self.first_fp() else {
                    return json!({"ok": false, "error": "not paired"});
                };
                let path = std::path::PathBuf::from(req["path"].as_str().unwrap_or_default());
                // Hashing a big file takes a moment: off the async workers.
                let offer = tokio::task::block_in_place(|| self.files.offer(&path));
                match offer {
                    Ok(m) => {
                        let xfer = match &m {
                            Message::FileOffer(o) => o.xfer_id.clone(),
                            _ => String::new(),
                        };
                        self.send_msg(&fp, m).await;
                        json!({"ok": true, "xfer_id": xfer})
                    }
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                }
            }
            // Any feature message to the phone: {"cmd":"send","t":"find.ring","b":{"on":true}}.
            "send" => {
                let Some(fp) = self.first_fp() else {
                    return json!({"ok": false, "error": "not paired"});
                };
                let t = req["t"].as_str().unwrap_or_default();
                match Message::from_parts(t, req.get("b").cloned().unwrap_or_else(|| json!({}))) {
                    Ok(Message::Unknown { .. }) => {
                        json!({"ok": false, "error": format!("unknown type {t}")})
                    }
                    Ok(m) if !m.is_reliable() => {
                        json!({"ok": false, "error": "control messages can't be sent"})
                    }
                    Ok(m) => {
                        let queued = !self.active.contains_key(&fp);
                        self.send_msg(&fp, m).await;
                        json!({"ok": true, "queued": queued})
                    }
                    Err(e) => json!({"ok": false, "error": e.to_string()}),
                }
            }
            _ => json!({"ok": false, "error": format!("unknown cmd {cmd}")}),
        }
    }
}

pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Run the daemon until the process ends.
pub async fn run(cfg: Config) -> anyhow::Result<()> {
    let (mgr, mut shared, rx) = Manager::new(cfg.clone())?;
    info!(fp = %shared.identity.fp, "edex-linkd starting");
    match texts::sidecar_path() {
        Some(bin) => {
            info!(bin = %bin.display(), "texts: Google Messages sidecar");
            // EDEX_LINK_TEXTS_MEMORY=1 (tests): keep the session in memory, not in the keyring.
            let store: std::sync::Arc<dyn texts::SessionStore> =
                if std::env::var("EDEX_LINK_TEXTS_MEMORY").is_ok_and(|v| v == "1") {
                    std::sync::Arc::new(texts::MemoryStore::default())
                } else {
                    std::sync::Arc::new(texts::Keyring)
                };
            shared.texts = Some(texts::Texts::start(bin, store, shared.events.clone()));
        }
        None => info!("texts: edex-link-gm not installed; texts through Google Messages are off"),
    }
    let lan = net::serve_tcp(cfg.listen, shared.clone()).await?;
    let ctl = control::serve(cfg.control_socket.clone(), shared.clone()).await?;
    tokio::spawn(lan);
    tokio::spawn(ctl);
    if let Some(url) = cfg.relay.clone() {
        tokio::spawn(relay::laptop_task(url, shared.clone()));
    }
    // LAN discovery (PROTOCOL.md §6.1) through Avahi; EDEX_LINK_MDNS=0 keeps it off.
    if std::env::var("EDEX_LINK_MDNS").map_or(true, |v| v != "0") {
        tokio::spawn(net::advertise_mdns(
            mgr.store.state.name.clone(),
            mgr.store.state.device_id.clone(),
            cfg.listen.port(),
        ));
    }
    // EDEX_LINK_BT=0 keeps Bluetooth off.
    if std::env::var("EDEX_LINK_BT").map_or(true, |v| v != "0") {
        tokio::spawn(bt::serve(shared.clone()));
    }
    mgr.run(rx).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_laptop_pings_only_when_the_phone_went_quiet() {
        let t0 = Instant::now();
        let every = Duration::from_secs(240);
        let s = Duration::from_secs;
        // The phone pinged 10 s ago: nothing to do, even though our last ping is old.
        assert_eq!(
            link_health(t0 + s(300), t0 + s(290), t0, every),
            Health::Fine
        );
        // Quiet for an interval: one ping, then wait for an answer instead of pinging again.
        assert_eq!(link_health(t0 + s(240), t0, t0, every), Health::Ping);
        assert_eq!(
            link_health(t0 + s(300), t0, t0 + s(240), every),
            Health::Fine
        );
        assert_eq!(
            link_health(t0 + s(480), t0, t0 + s(240), every),
            Health::Ping
        );
        // Dead-link timing is unchanged: 2 intervals + 5 s.
        assert_eq!(
            link_health(t0 + s(485), t0, t0 + s(480), every),
            Health::Fine
        );
        assert_eq!(
            link_health(t0 + s(486), t0, t0 + s(480), every),
            Health::Dead
        );
    }

    #[test]
    fn the_phone_keepalive_is_bounded() {
        assert_eq!(peer_keepalive(240), Duration::from_secs(240));
        assert_eq!(peer_keepalive(0), Duration::from_secs(5));
        assert_eq!(peer_keepalive(u64::MAX), Duration::from_secs(900));
    }
}
