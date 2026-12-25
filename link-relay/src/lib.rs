//! The eDEX Link relay (PROTOCOL.md §10): a blind forwarder between the two halves of a pair.
//!
//! - Devices authenticate by signing a challenge with their pairing key (P-256); the relay only
//!   learns their fingerprints.
//! - A pair is active once both devices registered each other (`pair_id` = §1 over the two fps).
//! - `join` puts a device in its pair's room; when both are present the relay starts an **epoch**
//!   and forwards binary messages (the inner TLS) between them, only within that epoch.
//! - `rendezvous` rooms let a phone and a laptop meet before a pair exists (pairing on isolated
//!   networks); they expire after 10 minutes.
//!
//! No message is stored. Registrations persist in a small JSON file.

use std::collections::HashMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use futures_util::{SinkExt, StreamExt};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Mutex, Notify, OwnedSemaphorePermit, Semaphore};
use tokio_tungstenite::tungstenite::Message as Ws;
use tracing::{info, warn};

pub const AUTH_CONTEXT: &[u8] = b"edexlink-relay-v1";
const MAX_MESSAGE: usize = (1 << 20) + 8192;
const RENDEZVOUS_TTL: Duration = Duration::from_secs(600);
/// Bytes of forwarded messages that may wait in one receiver's queue; past that the sender is
/// slowed down (its reads stop), so a slow receiver can't fill the relay's memory.
const QUEUE_BYTES: usize = 4 << 20;
/// How long a finished connection may take to flush its last frames before it's dropped.
const WRITER_GRACE: Duration = Duration::from_secs(5);

/// A queued outgoing frame, holding its share of the receiver's byte budget until it's written.
type Out = (Ws, Option<OwnedSemaphorePermit>);

#[derive(Debug, Clone)]
pub struct Limits {
    /// Bytes per second per pair (token bucket), and the burst.
    pub rate: f64,
    pub burst: f64,
    /// A connection nothing was received from for this long gets a WebSocket ping…
    pub idle: Duration,
    /// …and is closed when nothing arrives within this much more (a dead or half-open socket).
    pub idle_grace: Duration,
    /// A connection that neither authenticated nor joined a rendezvous by then is closed.
    pub auth: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            rate: 4.0 * 1024.0 * 1024.0,
            burst: 16.0 * 1024.0 * 1024.0,
            idle: Duration::from_secs(330),
            idle_grace: Duration::from_secs(30),
            auth: Duration::from_secs(15),
        }
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Registrations {
    /// pair_id → (fp → the peer fp it registered).
    pairs: HashMap<String, HashMap<String, String>>,
}

impl Registrations {
    fn active(&self, pair_id: &str) -> Option<(String, String)> {
        let r = self.pairs.get(pair_id)?;
        let mut it = r.iter();
        let (a, pa) = it.next()?;
        let (b, pb) = it.next()?;
        (pa == b && pb == a && link_proto::pairing::pair_id(a, b).ok()? == pair_id)
            .then(|| (a.clone(), b.clone()))
    }
}

/// One side of a room.
struct Member {
    conn: u64,
    fp: Option<String>,
    tx: mpsc::Sender<Out>,
    /// Byte budget of `tx` (see [`QUEUE_BYTES`]).
    budget: Arc<Semaphore>,
    /// Ends the connection (replaced by the same device's reconnect, or hopelessly behind).
    kick: Arc<Notify>,
}

#[derive(Default)]
struct Room {
    members: Vec<Member>,
    epoch: u64,
    created: Option<Instant>,
    /// Token bucket for the pair.
    tokens: f64,
    refilled: Option<Instant>,
}

struct Relay {
    regs: Registrations,
    rooms: HashMap<String, Room>,
    path: Option<PathBuf>,
    limits: Limits,
    next_conn: u64,
}

impl Relay {
    fn save(&self) {
        if let Some(p) = &self.path {
            let tmp = p.with_extension("tmp");
            if std::fs::write(&tmp, serde_json::to_vec(&self.regs).unwrap_or_default()).is_ok() {
                let _ = std::fs::rename(&tmp, p);
            }
        }
    }

    /// Tell both members whether the other is there; a full room starts a new epoch.
    async fn announce(&mut self, room_key: &str) {
        let Some(room) = self.rooms.get_mut(room_key) else {
            return;
        };
        let full = room.members.len() == 2;
        if full {
            room.epoch += 1;
        }
        let msg = json!({"t":"peer","present": full,"epoch": room.epoch}).to_string();
        for m in &room.members {
            // Never wait under the relay-wide lock: a member whose queue is full is stuck (a
            // dead socket), and missing this message would leave it in the wrong epoch anyway.
            if m.tx.try_send((Ws::Text(msg.clone().into()), None)).is_err() {
                m.kick.notify_one();
            }
        }
    }
}

pub struct Server {
    inner: Arc<Mutex<Relay>>,
}

impl Server {
    pub fn new(state: Option<PathBuf>, limits: Limits) -> Server {
        let regs = state
            .as_ref()
            .and_then(|p| std::fs::read(p).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        Server {
            inner: Arc::new(Mutex::new(Relay {
                regs,
                rooms: HashMap::new(),
                path: state,
                limits,
                next_conn: 1,
            })),
        }
    }

    pub async fn serve(self, addr: SocketAddr) -> anyhow::Result<()> {
        let listener = TcpListener::bind(addr).await?;
        self.serve_on(listener).await
    }

    pub async fn serve_on(self, listener: TcpListener) -> anyhow::Result<()> {
        info!(addr = %listener.local_addr()?, "relay listening");
        let inner = self.inner;
        loop {
            let (s, peer) = listener.accept().await?;
            let inner = inner.clone();
            tokio::spawn(async move {
                if let Err(e) = connection(s, inner).await {
                    info!(%peer, "relay connection ended: {e:#}");
                }
            });
        }
    }
}

fn nonce() -> [u8; 32] {
    let mut n = [0u8; 32];
    getrandom::getrandom(&mut n).expect("randomness");
    n
}

/// Verify the `auth` answer: the certificate's key signed `AUTH_CONTEXT || nonce`. Returns its fp.
pub fn verify_auth(cert_b64: &str, sig_b64: &str, nonce: &[u8]) -> anyhow::Result<String> {
    let cert = link_proto::unb64(cert_b64)?;
    let sig = link_proto::unb64(sig_b64)?;
    let der = rustls_pki_types::CertificateDer::from(cert.as_slice());
    let ee =
        webpki::EndEntityCert::try_from(&der).map_err(|e| anyhow::anyhow!("certificate: {e:?}"))?;
    let mut msg = AUTH_CONTEXT.to_vec();
    msg.extend_from_slice(nonce);
    ee.verify_signature(webpki::aws_lc_rs::ECDSA_P256_SHA256, &msg, &sig)
        .map_err(|e| anyhow::anyhow!("signature: {e:?}"))?;
    Ok(link_proto::pairing::fingerprint(
        ee.subject_public_key_info().as_ref(),
    ))
}

async fn connection(s: TcpStream, inner: Arc<Mutex<Relay>>) -> anyhow::Result<()> {
    let ws = tokio_tungstenite::accept_async_with_config(
        s,
        Some(
            tokio_tungstenite::tungstenite::protocol::WebSocketConfig::default()
                .max_message_size(Some(MAX_MESSAGE)),
        ),
    )
    .await?;
    let (mut sink, mut stream) = ws.split();
    let (tx, mut rx) = mpsc::channel::<Out>(256);
    let mut writer = tokio::spawn(async move {
        while let Some((m, permit)) = rx.recv().await {
            let sent = sink.send(m).await;
            drop(permit);
            if sent.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let me = Endpoint {
        tx: tx.clone(),
        budget: Arc::new(Semaphore::new(QUEUE_BYTES)),
        kick: Arc::new(Notify::new()),
    };
    let (conn, limits) = {
        let mut r = inner.lock().await;
        r.next_conn += 1;
        (r.next_conn, r.limits.clone())
    };
    let n = nonce();
    tx.send((
        Ws::Text(
            json!({"t":"challenge","nonce": link_proto::b64(&n)})
                .to_string()
                .into(),
        ),
        None,
    ))
    .await?;
    let mut fp: Option<String> = None;
    let mut room_key: Option<String> = None;
    let started = tokio::time::Instant::now();
    let mut last_rx = started;
    let mut pinged = false;
    let result: anyhow::Result<()> = async {
        loop {
            let idle_at = last_rx + limits.idle + if pinged { limits.idle_grace } else { Duration::ZERO };
            let anonymous = fp.is_none() && room_key.is_none();
            tokio::select! {
                msg = stream.next() => {
                    let Some(msg) = msg else { break };
                    last_rx = tokio::time::Instant::now();
                    pinged = false;
                    match msg? {
                        Ws::Text(t) => {
                            let v: Value = serde_json::from_str(&t)?;
                            let reply = control(&inner, conn, &me, &v, &n, &mut fp, &mut room_key).await;
                            if let Some(r) = reply {
                                tx.send((Ws::Text(r.to_string().into()), None)).await?;
                            }
                        }
                        Ws::Binary(b) => {
                            let Some(key) = &room_key else { continue };
                            forward(&inner, key, conn, b.to_vec()).await?;
                        }
                        Ws::Close(_) => break,
                        _ => {}
                    }
                }
                _ = me.kick.notified() => anyhow::bail!("replaced by a newer connection"),
                _ = tokio::time::sleep_until(idle_at) => {
                    anyhow::ensure!(!pinged, "silent for too long (no answer to a ping)");
                    // try_send: a socket whose queue is full is as good as dead, and the grace
                    // timer ends it either way.
                    let _ = tx.try_send((Ws::Ping(Default::default()), None));
                    pinged = true;
                }
                _ = tokio::time::sleep_until(started + limits.auth), if anonymous => {
                    anyhow::bail!("no auth or rendezvous in time")
                }
            }
        }
        Ok(())
    }
    .await;
    if let Some(key) = room_key {
        let mut r = inner.lock().await;
        if let Some(room) = r.rooms.get_mut(&key) {
            let before = room.members.len();
            room.members.retain(|m| m.conn != conn);
            // A connection a reconnect already replaced isn't a member any more: its end must
            // not start a new epoch (that would cut the live session over the new connection).
            let removed = room.members.len() != before;
            if room.members.is_empty() {
                r.rooms.remove(&key);
            } else if removed {
                r.announce(&key).await;
            }
        }
    }
    drop(tx);
    drop(me);
    // A half-open socket can block the writer forever: don't keep the task around for it.
    if tokio::time::timeout(WRITER_GRACE, &mut writer)
        .await
        .is_err()
    {
        writer.abort();
    }
    result
}

/// What a room needs to reach one connection.
struct Endpoint {
    tx: mpsc::Sender<Out>,
    budget: Arc<Semaphore>,
    kick: Arc<Notify>,
}

async fn control(
    inner: &Arc<Mutex<Relay>>,
    conn: u64,
    me_ep: &Endpoint,
    v: &Value,
    nonce: &[u8],
    fp: &mut Option<String>,
    room_key: &mut Option<String>,
) -> Option<Value> {
    let err = |code: &str| Some(json!({"t":"error","code": code}));
    match v["t"].as_str().unwrap_or_default() {
        "auth" => match verify_auth(
            v["cert"].as_str().unwrap_or_default(),
            v["sig"].as_str().unwrap_or_default(),
            nonce,
        ) {
            Ok(f) => {
                *fp = Some(f.clone());
                Some(json!({"t":"ok","fp": f}))
            }
            Err(e) => {
                warn!("auth failed: {e:#}");
                err("auth")
            }
        },
        "register" | "unregister" => {
            let me = fp.clone()?;
            let pair_id = v["pair_id"].as_str().unwrap_or_default().to_string();
            let mut r = inner.lock().await;
            if v["t"] == "unregister" {
                if r.regs
                    .pairs
                    .get(&pair_id)
                    .is_some_and(|m| m.contains_key(&me))
                {
                    r.regs.pairs.remove(&pair_id);
                    r.save();
                }
                return Some(json!({"t":"registered","pair_id": pair_id,"active": false}));
            }
            let peer = v["peer_fp"].as_str().unwrap_or_default().to_string();
            if link_proto::pairing::pair_id(&me, &peer).ok().as_deref() != Some(pair_id.as_str()) {
                return err("pair_id");
            }
            let old = r
                .regs
                .pairs
                .entry(pair_id.clone())
                .or_default()
                .insert(me, peer.clone());
            let active = r.regs.active(&pair_id).is_some();
            // A laptop re-registers on every reconnect (and every 2 s until the phone has):
            // only a real change is written.
            if old.as_ref() != Some(&peer) {
                r.save();
            }
            Some(json!({"t":"registered","pair_id": pair_id,"active": active}))
        }
        "join" | "rendezvous" => {
            if room_key.is_some() {
                return err("already_joined");
            }
            let key = if v["t"] == "join" {
                let me = fp.clone()?;
                let pair_id = v["pair_id"].as_str().unwrap_or_default();
                let r = inner.lock().await;
                match r.regs.active(pair_id) {
                    Some((a, b)) if a == me || b == me => format!("pair:{pair_id}"),
                    _ => return err("not_registered"),
                }
            } else {
                let id = v["id"].as_str().unwrap_or_default();
                if id.len() != 64 || !id.chars().all(|c| c.is_ascii_hexdigit()) {
                    return err("bad_id");
                }
                format!("rv:{id}")
            };
            let mut r = inner.lock().await;
            let room = r.rooms.entry(key.clone()).or_default();
            if room
                .created
                .is_some_and(|c| key.starts_with("rv:") && c.elapsed() > RENDEZVOUS_TTL)
            {
                return err("expired");
            }
            room.created.get_or_insert_with(Instant::now);
            // One member per device; a reconnect replaces the old connection, which is closed
            // (it may be half-open and linger otherwise).
            if let Some(f) = fp.as_ref() {
                room.members.retain(|m| {
                    let replaced = m.fp.as_ref() == Some(f);
                    if replaced {
                        m.kick.notify_one();
                    }
                    !replaced
                });
            }
            if room.members.len() >= 2 {
                return err("full");
            }
            room.members.push(Member {
                conn,
                fp: fp.clone(),
                tx: me_ep.tx.clone(),
                budget: me_ep.budget.clone(),
                kick: me_ep.kick.clone(),
            });
            *room_key = Some(key.clone());
            r.announce(&key).await;
            None
        }
        _ => err("unknown"),
    }
}

/// How long to hold `len` bytes when the bucket has `tokens` and refills at `rate` per second.
fn throttle_delay(tokens: f64, len: usize, rate: f64) -> Duration {
    let deficit = len as f64 - tokens;
    if deficit <= 0.0 || rate <= 0.0 {
        return Duration::ZERO;
    }
    Duration::from_secs_f64(deficit / rate)
}

async fn forward(
    inner: &Arc<Mutex<Relay>>,
    key: &str,
    conn: u64,
    bytes: Vec<u8>,
) -> anyhow::Result<()> {
    let mut r = inner.lock().await;
    let limits = r.limits.clone();
    let Some(room) = r.rooms.get_mut(key) else {
        return Ok(());
    };
    if room.members.len() < 2 {
        return Ok(()); // the peer isn't there: dropped (the session layer replays)
    }
    // A connection replaced by the same device's reconnect is no longer in the room.
    if !room.members.iter().any(|m| m.conn == conn) {
        return Ok(());
    }
    let now = Instant::now();
    let since = room
        .refilled
        .map_or(0.0, |t| now.duration_since(t).as_secs_f64());
    room.tokens = if room.refilled.is_none() {
        limits.burst
    } else {
        (room.tokens + since * limits.rate).min(limits.burst)
    };
    room.refilled = Some(now);
    // Over the limit the sender is slowed down, never dropped: the bytes are the inner TLS
    // stream, and losing one message would break the link.
    let wait = throttle_delay(room.tokens, bytes.len(), limits.rate);
    room.tokens -= bytes.len() as f64;
    let Some((tx, budget)) = room
        .members
        .iter()
        .find(|m| m.conn != conn)
        .map(|m| (m.tx.clone(), m.budget.clone()))
    else {
        return Ok(());
    };
    drop(r);
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
    // Wait for room in the receiver's byte budget (a message larger than the whole budget
    // takes all of it). Closed: the receiver is gone.
    let cost = bytes.len().clamp(1, QUEUE_BYTES) as u32;
    let Ok(permit) = budget.acquire_many_owned(cost).await else {
        return Ok(());
    };
    let _ = tx.send((Ws::Binary(bytes.into()), Some(permit))).await;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn throttle_waits_for_the_missing_tokens() {
        assert_eq!(throttle_delay(1000.0, 500, 100.0), Duration::ZERO);
        assert_eq!(throttle_delay(0.0, 500, 1000.0), Duration::from_millis(500));
        assert_eq!(throttle_delay(-500.0, 500, 1000.0), Duration::from_secs(1));
    }
}
