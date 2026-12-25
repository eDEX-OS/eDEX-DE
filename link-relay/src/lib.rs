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
use tokio::sync::{mpsc, Mutex};
use tokio_tungstenite::tungstenite::Message as Ws;
use tracing::{info, warn};

pub const AUTH_CONTEXT: &[u8] = b"edexlink-relay-v1";
const MAX_MESSAGE: usize = (1 << 20) + 8192;
const RENDEZVOUS_TTL: Duration = Duration::from_secs(600);

#[derive(Debug, Clone)]
pub struct Limits {
    /// Bytes per second per pair (token bucket), and the burst.
    pub rate: f64,
    pub burst: f64,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            rate: 4.0 * 1024.0 * 1024.0,
            burst: 16.0 * 1024.0 * 1024.0,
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
    tx: mpsc::Sender<Ws>,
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
            let _ = m.tx.send(Ws::Text(msg.clone().into())).await;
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
    let (tx, mut rx) = mpsc::channel::<Ws>(256);
    let writer = tokio::spawn(async move {
        while let Some(m) = rx.recv().await {
            if sink.send(m).await.is_err() {
                break;
            }
        }
        let _ = sink.close().await;
    });
    let conn = {
        let mut r = inner.lock().await;
        r.next_conn += 1;
        r.next_conn
    };
    let n = nonce();
    tx.send(Ws::Text(
        json!({"t":"challenge","nonce": link_proto::b64(&n)})
            .to_string()
            .into(),
    ))
    .await?;
    let mut fp: Option<String> = None;
    let mut room_key: Option<String> = None;
    let result: anyhow::Result<()> = async {
        while let Some(msg) = stream.next().await {
            match msg? {
                Ws::Text(t) => {
                    let v: Value = serde_json::from_str(&t)?;
                    let reply = control(&inner, conn, &tx, &v, &n, &mut fp, &mut room_key).await;
                    if let Some(r) = reply {
                        tx.send(Ws::Text(r.to_string().into())).await?;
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
    let _ = writer.await;
    result
}

async fn control(
    inner: &Arc<Mutex<Relay>>,
    conn: u64,
    tx: &mpsc::Sender<Ws>,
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
            r.regs
                .pairs
                .entry(pair_id.clone())
                .or_default()
                .insert(me, peer);
            let active = r.regs.active(&pair_id).is_some();
            r.save();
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
            // One member per device; a reconnect replaces the old connection.
            if let Some(f) = fp.as_ref() {
                room.members.retain(|m| m.fp.as_ref() != Some(f));
            }
            if room.members.len() >= 2 {
                return err("full");
            }
            room.members.push(Member {
                conn,
                fp: fp.clone(),
                tx: tx.clone(),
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
    let Some(tx) = room
        .members
        .iter()
        .find(|m| m.conn != conn)
        .map(|m| m.tx.clone())
    else {
        return Ok(());
    };
    drop(r);
    if !wait.is_zero() {
        tokio::time::sleep(wait).await;
    }
    let _ = tx.send(Ws::Binary(bytes.into())).await;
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
