//! Relay client (PROTOCOL.md §10): authenticate with the device key, register the pair, join it,
//! and turn every epoch into a byte stream that the normal TLS link code runs over. The laptop
//! is the TLS server here too, so the relay only ever forwards ciphertext.
//!
//! [`laptop_task`] keeps the laptop present on the relay for its paired phone and, while a pairing
//! window is open, waits on the pairing rendezvous. The fake phone uses [`Relay`] directly.

use std::time::Duration;

use futures_util::{SinkExt, StreamExt};
use serde_json::{json, Value};
use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
use tokio::sync::mpsc;
use tokio_tungstenite::tungstenite::Message as Ws;
use tracing::{info, warn};

use crate::{LinkKind, Shared};

/// While joined, a WebSocket ping after this long without sending anything: the reverse proxy in
/// front of the relay drops sockets idle for 90 s (nginx's proxy_read_timeout; the 600 s it was
/// meant to have was never set), and with no phone present nothing else crosses the laptop's
/// leg. At 270 s the laptop was cut off and re-registered every ~91 s. 60 s, as the phone does.
const WS_PING_EVERY: Duration = Duration::from_secs(60);
const PROXY_IDLE: Duration = Duration::from_secs(90);
const _: () = assert!(WS_PING_EVERY.as_secs() < PROXY_IDLE.as_secs());
/// Re-registering while the phone's side of the pair is missing: 2 s, doubling to a minute.
/// Each answer is a register message too, so a minute also keeps the socket inside the proxy's
/// idle timeout.
const REGISTER_RETRY_MIN: Duration = Duration::from_secs(2);
const REGISTER_RETRY_MAX: Duration = Duration::from_secs(60);

type WsStream =
    tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<tokio::net::TcpStream>>;

/// A connected relay session.
pub struct Relay {
    ws: WsStream,
    pub fp: Option<String>,
}

/// One epoch of the pair: the byte stream to run TLS over.
pub struct Epoch {
    pub stream: DuplexStream,
    pub epoch: u64,
}

impl Relay {
    /// Connect; authenticate when `id` is given (rendezvous works without).
    pub async fn connect(url: &str, id: Option<&link_net::Identity>) -> anyhow::Result<Relay> {
        let (mut ws, _) = tokio::time::timeout(
            Duration::from_secs(15),
            tokio_tungstenite::connect_async(url),
        )
        .await??;
        let ch = next_text(&mut ws).await?;
        let mut fp = None;
        if let Some(id) = id {
            let nonce = link_proto::unb64(ch["nonce"].as_str().unwrap_or_default())?;
            let mut msg = link_relay_context();
            msg.extend_from_slice(&nonce);
            let sig = id.sign(&msg)?;
            send(&mut ws, json!({"t":"auth","cert": link_proto::b64(&id.cert_der),"sig": link_proto::b64(&sig)})).await?;
            let ok = next_text(&mut ws).await?;
            anyhow::ensure!(ok["t"] == "ok", "relay refused auth: {ok}");
            fp = ok["fp"].as_str().map(str::to_string);
        }
        Ok(Relay { ws, fp })
    }

    /// Register until the pair is active on the relay (the other device registers too, maybe
    /// later), checking every 2 s.
    pub async fn register_until_active(
        &mut self,
        pair_id: &str,
        peer_fp: &str,
    ) -> anyhow::Result<()> {
        while !self.register(pair_id, peer_fp).await? {
            tokio::time::sleep(Duration::from_secs(2)).await;
        }
        Ok(())
    }

    pub async fn register(&mut self, pair_id: &str, peer_fp: &str) -> anyhow::Result<bool> {
        send(
            &mut self.ws,
            json!({"t":"register","pair_id": pair_id,"peer_fp": peer_fp}),
        )
        .await?;
        let r = next_text(&mut self.ws).await?;
        anyhow::ensure!(r["t"] == "registered", "register: {r}");
        Ok(r["active"] == true)
    }

    pub async fn unregister(&mut self, pair_id: &str) -> anyhow::Result<()> {
        send(&mut self.ws, json!({"t":"unregister","pair_id": pair_id})).await?;
        let _ = next_text(&mut self.ws).await?;
        Ok(())
    }

    /// Join the pair's room (or a rendezvous with `rendezvous = true`), then hand out one
    /// [`Epoch`] per time both sides are present, until the relay connection ends.
    pub async fn run(
        mut self,
        room: &str,
        rendezvous: bool,
        epochs: mpsc::Sender<Epoch>,
    ) -> anyhow::Result<()> {
        let join = if rendezvous {
            json!({"t":"rendezvous","id": room})
        } else {
            json!({"t":"join","pair_id": room})
        };
        send(&mut self.ws, join).await?;
        let (sink, mut stream) = self.ws.split();
        let (out_tx, out_rx) = mpsc::channel::<Vec<u8>>(256);
        let writer = tokio::spawn(write_loop(sink, out_rx, WS_PING_EVERY));
        // The current epoch's side of the bridge.
        let mut pump: Option<tokio::task::JoinHandle<()>> = None;
        let mut to_local: Option<mpsc::Sender<Vec<u8>>> = None;
        while let Some(msg) = stream.next().await {
            match msg? {
                Ws::Text(t) => {
                    let v: Value = serde_json::from_str(&t)?;
                    match v["t"].as_str() {
                        Some("peer") => {
                            // Any change ends the old epoch's stream.
                            if let Some(p) = pump.take() {
                                p.abort();
                            }
                            to_local = None;
                            if v["present"] == true {
                                let epoch = v["epoch"].as_u64().unwrap_or(0);
                                let (local, remote) = tokio::io::duplex(1 << 20);
                                let (tx, rx) = mpsc::channel::<Vec<u8>>(256);
                                to_local = Some(tx);
                                pump = Some(tokio::spawn(bridge(local, rx, out_tx.clone())));
                                if epochs
                                    .send(Epoch {
                                        stream: remote,
                                        epoch,
                                    })
                                    .await
                                    .is_err()
                                {
                                    break;
                                }
                            }
                        }
                        Some("error") => warn!("relay: {v}"),
                        _ => {}
                    }
                }
                Ws::Binary(b) => {
                    if let Some(tx) = &to_local {
                        let _ = tx.send(b.to_vec()).await;
                    }
                }
                Ws::Close(_) => break,
                _ => {}
            }
        }
        if let Some(p) = pump {
            p.abort();
        }
        writer.abort();
        Ok(())
    }
}

/// Send the epoch bytes as binary messages, and a ping whenever nothing was sent for `ping_every`.
async fn write_loop<S>(mut sink: S, mut out_rx: mpsc::Receiver<Vec<u8>>, ping_every: Duration)
where
    S: futures_util::Sink<Ws> + Unpin,
{
    loop {
        let m = match tokio::time::timeout(ping_every, out_rx.recv()).await {
            Ok(Some(b)) => Ws::Binary(b.into()),
            Ok(None) => break,
            Err(_) => Ws::Ping(Default::default()),
        };
        if sink.send(m).await.is_err() {
            break;
        }
    }
}

/// Copy between the local end of an epoch's duplex and the WebSocket.
async fn bridge(
    mut local: DuplexStream,
    mut from_ws: mpsc::Receiver<Vec<u8>>,
    to_ws: mpsc::Sender<Vec<u8>>,
) {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        tokio::select! {
            n = local.read(&mut buf) => match n {
                Ok(0) | Err(_) => break,
                Ok(n) => if to_ws.send(buf[..n].to_vec()).await.is_err() { break },
            },
            b = from_ws.recv() => match b {
                Some(b) => if local.write_all(&b).await.is_err() { break },
                None => break,
            },
        }
    }
}

fn link_relay_context() -> Vec<u8> {
    b"edexlink-relay-v1".to_vec()
}

async fn send(ws: &mut WsStream, v: Value) -> anyhow::Result<()> {
    ws.send(Ws::Text(v.to_string().into())).await?;
    Ok(())
}

async fn next_text(ws: &mut WsStream) -> anyhow::Result<Value> {
    loop {
        match tokio::time::timeout(Duration::from_secs(15), ws.next()).await? {
            Some(Ok(Ws::Text(t))) => return Ok(serde_json::from_str(&t)?),
            Some(Ok(_)) => continue,
            Some(Err(e)) => return Err(e.into()),
            None => anyhow::bail!("relay closed"),
        }
    }
}

/// Keep the laptop on the relay: registered and joined for each paired phone, and on the
/// pairing rendezvous while a window is open. Reconnects with backoff (1 s → 60 s).
pub async fn laptop_task(url: String, shared: Shared) {
    let _rendezvous = tokio::spawn(rendezvous_task(url.clone(), shared.clone()));
    let mut backoff = Duration::from_secs(1);
    let mut resume = shared.radio.resume.subscribe();
    let mut net = shared.radio.net.subscribe();
    loop {
        let pairs: Vec<String> = shared.policy.read().expect("policy").paired.clone();
        let Some(phone_fp) = pairs.first().cloned() else {
            tokio::time::sleep(Duration::from_secs(2)).await;
            continue;
        };
        let pair_id =
            link_proto::pairing::pair_id(&shared.identity.fp, &phone_fp).unwrap_or_default();
        let started = std::time::Instant::now();
        let result: anyhow::Result<()> = async {
            let mut relay = Relay::connect(&url, Some(&shared.identity)).await?;
            // Until the phone has registered too; each answer goes to the manager, which
            // drops a pair the phone has unregistered since. The phone registers only at its
            // first relay check (no other link, or a big file), which can be days after
            // pairing: back off to once a minute instead of asking every 2 s meanwhile.
            let mut wait = REGISTER_RETRY_MIN;
            loop {
                let active = relay.register(&pair_id, &phone_fp).await?;
                let _ = shared
                    .tx
                    .send(crate::Ev::RelayRegistered {
                        fp: phone_fp.clone(),
                        active,
                    })
                    .await;
                if active {
                    break;
                }
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(REGISTER_RETRY_MAX);
            }
            info!("relay: pair active, waiting for the phone");
            let (tx, mut rx) = mpsc::channel::<Epoch>(4);
            let pid = pair_id.clone();
            let runner = tokio::spawn(async move { relay.run(&pid, false, tx).await });
            let watch_shared = shared.clone();
            loop {
                tokio::select! {
                    e = rx.recv() => match e {
                        Some(e) => {
                            info!(epoch = e.epoch, "relay: phone present");
                            let s = watch_shared.clone();
                            tokio::spawn(async move {
                                if let Err(err) = crate::net::accept_link(e.stream, LinkKind::Relay, s).await {
                                    info!("relay link ended: {err:#}");
                                }
                            });
                        }
                        None => break,
                    },
                    // After sleep the WebSocket is likely dead: reconnect now.
                    _ = resume.changed() => {
                        info!("relay: resumed, reconnecting");
                        runner.abort();
                        break;
                    }
                    // A different (or no) pairing: start over.
                    _ = tokio::time::sleep(Duration::from_secs(2)) => {
                        if watch_shared.policy.read().expect("policy").paired.first() != Some(&phone_fp) {
                            runner.abort();
                            break;
                        }
                    }
                }
            }
            Ok(())
        }
        .await;
        if let Err(e) = result {
            warn!("relay: {e:#}");
        }
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_secs(1);
        }
        // Network changes and resume reset the backoff (PLAN §3.3).
        tokio::select! {
            _ = tokio::time::sleep(backoff) => {
                backoff = (backoff * 2).min(Duration::from_secs(60));
            }
            _ = net.changed() => backoff = Duration::from_secs(1),
            _ = resume.changed() => backoff = Duration::from_secs(1),
        }
    }
}

/// Under the relay's 10-minute rendezvous lifetime.
const RENDEZVOUS_REJOIN: Duration = Duration::from_secs(540);

async fn rendezvous_task(url: String, shared: Shared) {
    let mut served: Option<String> = None;
    loop {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let code = shared
            .policy
            .read()
            .expect("policy")
            .window_open()
            .map(|w| w.code.clone());
        let Some(code) = code else {
            served = None;
            continue;
        };
        if served.as_deref() == Some(code.as_str()) {
            continue;
        }
        served = Some(code.clone());
        let shared = shared.clone();
        let url = url.clone();
        tokio::spawn(serve_rendezvous(url, code, shared));
    }
}

/// Wait on the rendezvous for `code` while its window stays open. A relay that can't be reached
/// or drops the connection is retried, so a network blip doesn't silently end relay pairing for
/// the rest of the window.
async fn serve_rendezvous(url: String, code: String, shared: Shared) {
    let id = link_proto::pairing::rendezvous_id(&code);
    let still_open = |shared: &Shared| {
        shared
            .policy
            .read()
            .expect("policy")
            .window_open()
            .is_some_and(|w| w.code == code)
    };
    while still_open(&shared) {
        let relay = match Relay::connect(&url, None).await {
            Ok(r) => r,
            Err(e) => {
                info!("relay: rendezvous unavailable ({e:#}), retrying");
                tokio::time::sleep(Duration::from_secs(5)).await;
                continue;
            }
        };
        let (tx, mut rx) = mpsc::channel::<Epoch>(2);
        let rid = id.clone();
        let runner = tokio::spawn(async move { relay.run(&rid, true, tx).await });
        // Wake now and then so a closed window lets go of the relay. The relay expires a
        // rendezvous room after 10 minutes, so a longer window rejoins a fresh room before then.
        let joined = std::time::Instant::now();
        let met = loop {
            match tokio::time::timeout(Duration::from_secs(5), rx.recv()).await {
                Ok(Some(e)) => break Some(e),
                Ok(None) => break None,
                Err(_) if still_open(&shared) && joined.elapsed() < RENDEZVOUS_REJOIN => continue,
                Err(_) => break None,
            }
        };
        if let Some(e) = met {
            info!("relay: pairing rendezvous met");
            let _ = crate::net::accept_link(e.stream, LinkKind::Relay, shared).await;
            runner.abort();
            return;
        }
        runner.abort();
        tokio::time::sleep(Duration::from_secs(2)).await;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_writer_pings_only_when_idle() {
        let (seen_tx, mut seen) = mpsc::unbounded_channel::<Ws>();
        let sink = Box::pin(futures_util::sink::unfold(
            seen_tx,
            |tx, m: Ws| async move {
                tx.send(m).map_err(|_| anyhow::anyhow!("gone"))?;
                Ok::<_, anyhow::Error>(tx)
            },
        ));
        let (out_tx, out_rx) = mpsc::channel(4);
        let every = Duration::from_millis(200);
        let w = tokio::spawn(write_loop(sink, out_rx, every));
        // Busy: data only, no ping in between.
        for i in 0..5u8 {
            out_tx.send(vec![i]).await.unwrap();
            assert_eq!(seen.recv().await.unwrap(), Ws::Binary(vec![i].into()));
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        assert!(seen.try_recv().is_err());
        // Idle: a ping.
        let m = tokio::time::timeout(Duration::from_secs(2), seen.recv())
            .await
            .unwrap();
        assert!(matches!(m, Some(Ws::Ping(_))), "{m:?}");
        drop(out_tx);
        w.await.unwrap();
    }
}
