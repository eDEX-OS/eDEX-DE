//! A fake phone: the phone side of PROTOCOL.md over the same code paths, for tests and for the
//! `edex-link-fake-phone` tool. It pairs from a QR URI, keeps several links at once, follows the
//! laptop's `link.use`, replays its outbox after every `hello`, and can kill links on demand.

use std::collections::HashMap;
use std::sync::Arc;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::sync::{mpsc, Mutex};

use link_proto::frame::{Decoder, Frame};
use link_proto::pairing::PairUri;
use link_proto::session::{HelloOutcome, Incoming, Session};
use link_proto::{Envelope, Hello, Message, PairRequest};

/// A paired fake phone's persistent state.
#[derive(Clone, Debug)]
pub struct PhonePairing {
    pub identity: link_net::Identity,
    pub device_id: String,
    pub laptop_fp: String,
    pub session: String,
}

/// Pair with the laptop over `io` using the QR `uri`. Returns once the laptop confirmed (or an
/// error if it refused). `on_sas` gets the 6-digit check the screen would show.
pub async fn pair<S>(
    io: S,
    uri: &str,
    name: &str,
    on_sas: impl FnOnce(&str),
) -> anyhow::Result<PhonePairing>
where
    S: AsyncRead + AsyncWrite + Unpin,
{
    let u = PairUri::parse(uri)?;
    let identity = link_net::Identity::generate(name)?;
    let device_id = crate::store::random_hex(16);
    let tls = link_net::connect(link_net::client_config(&identity, &u.fp)?, io).await?;
    let mut f = link_net::FramedStream::new(tls);
    on_sas(&link_proto::pairing::sas(&u.fp, &identity.fp, &u.code)?);
    f.send(&Envelope::new(
        0,
        None,
        Message::PairRequest(PairRequest {
            code: u.code.clone(),
            device_id: device_id.clone(),
            name: name.into(),
            model: "fake".into(),
            os: "test".into(),
            app: "fake-phone".into(),
        }),
    ))
    .await?;
    match f.recv_envelope().await?.msg {
        Message::PairResult(r) if r.ok => Ok(PhonePairing {
            identity,
            device_id,
            laptop_fp: u.fp,
            session: r.session.unwrap_or_default(),
        }),
        Message::PairResult(r) => anyhow::bail!("refused: {:?}", r.error),
        other => anyhow::bail!("unexpected {}", other.type_name()),
    }
}

struct Link {
    tx: mpsc::Sender<Option<String>>,
    kind: String,
}

struct Inner {
    session: Session,
    links: HashMap<u64, Link>,
    active: Option<u64>,
    next_id: u64,
}

/// A running fake phone.
#[derive(Clone)]
pub struct Phone {
    p: PhonePairing,
    inner: Arc<Mutex<Inner>>,
    received: mpsc::UnboundedSender<Message>,
}

impl Phone {
    /// Returns the phone and the stream of messages it receives (feature messages and
    /// `link.use`/`link.candidates`).
    pub fn new(p: PhonePairing) -> (Phone, mpsc::UnboundedReceiver<Message>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let session = Session::new(p.session.clone());
        (
            Phone {
                p,
                inner: Arc::new(Mutex::new(Inner {
                    session,
                    links: HashMap::new(),
                    active: None,
                    next_id: 1,
                })),
                received: tx,
            },
            rx,
        )
    }

    fn hello(&self, s: &Session, kind: &str) -> Hello {
        s.hello(Hello {
            proto: 1,
            min_proto: 1,
            device_id: self.p.device_id.clone(),
            name: "fake phone".into(),
            kind: "phone".into(),
            app: "fake-phone".into(),
            link: kind.into(),
            session: String::new(),
            last_rx: 0,
            features: crate::FEATURES.iter().map(|s| s.to_string()).collect(),
        })
    }

    /// Bring up a link over `io` (labelled `kind`); returns its id.
    pub async fn connect<S>(&self, io: S, kind: &str) -> anyhow::Result<u64>
    where
        S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
    {
        let tls = link_net::connect(
            link_net::client_config(&self.p.identity, &self.p.laptop_fp)?,
            io,
        )
        .await?;
        let (mut rd, mut wr) = tokio::io::split(tls);
        let (tx, mut rx) = mpsc::channel::<Option<String>>(256);
        let id = {
            let mut g = self.inner.lock().await;
            let id = g.next_id;
            g.next_id += 1;
            let hello = Envelope::new(
                0,
                Some(g.session.last_rx()),
                Message::Hello(self.hello(&g.session, kind)),
            );
            g.links.insert(
                id,
                Link {
                    tx: tx.clone(),
                    kind: kind.into(),
                },
            );
            let _ = tx.send(Some(hello.to_json())).await;
            id
        };
        tokio::spawn(async move {
            while let Some(Some(json)) = rx.recv().await {
                if wr
                    .write_all(&Frame::Json(json).encode().expect("frame"))
                    .await
                    .is_err()
                {
                    break;
                }
            }
            let _ = wr.shutdown().await;
        });
        let me = self.clone();
        tokio::spawn(async move {
            let mut dec = Decoder::default();
            let mut buf = vec![0u8; 65536];
            'outer: loop {
                while let Ok(Some(f)) = dec.next_frame() {
                    if let Frame::Json(t) = f {
                        if let Ok(env) = Envelope::parse(&t) {
                            me.on_envelope(id, env).await;
                        }
                    }
                }
                match rd.read(&mut buf).await {
                    Ok(0) | Err(_) => break 'outer,
                    Ok(n) => dec.push(&buf[..n]),
                }
            }
            me.drop_link(id).await;
        });
        Ok(id)
    }

    /// Reach the laptop through the relay: register the pair, join it, and bring up a `relay`
    /// link for every epoch. Returns when the relay connection ends.
    pub async fn connect_relay(&self, url: &str) -> anyhow::Result<()> {
        let pair_id = link_proto::pairing::pair_id(&self.p.laptop_fp, &self.p.identity.fp)?;
        let mut relay = crate::relay::Relay::connect(url, Some(&self.p.identity)).await?;
        relay
            .register_until_active(&pair_id, &self.p.laptop_fp)
            .await?;
        let (tx, mut rx) = mpsc::channel(4);
        let runner = tokio::spawn(async move { relay.run(&pair_id, false, tx).await });
        while let Some(e) = rx.recv().await {
            let me = self.clone();
            tokio::spawn(async move {
                let _ = me.connect(e.stream, "relay").await;
            });
        }
        runner.abort();
        Ok(())
    }

    async fn on_envelope(&self, id: u64, env: Envelope) {
        let mut g = self.inner.lock().await;
        let incoming = g.session.receive(env);
        let msg = match incoming {
            Incoming::Deliver(m) => m,
            _ => return,
        };
        match &msg {
            Message::Hello(peer) => {
                let peer = peer.clone();
                if let HelloOutcome::Resume(frames) = g.session.on_peer_hello(&peer, false, "") {
                    if let Some(l) = g.links.get(&id) {
                        for f in frames {
                            let _ = l.tx.send(Some(f)).await;
                        }
                    }
                }
                return;
            }
            Message::SessionReset(r) => {
                let id_new = r.session.clone();
                g.session.reset(&id_new);
            }
            Message::LinkUse(_) => {
                // The laptop announces the active link on that very link.
                g.active = Some(id);
                let frames = g.session.replay(0);
                if let Some(l) = g.active.and_then(|a| g.links.get(&a)) {
                    for f in frames {
                        let _ = l.tx.send(Some(f)).await;
                    }
                }
            }
            Message::Ping(p) => {
                let pong = Envelope::new(0, Some(g.session.last_rx()), Message::Pong(p.clone()));
                if let Some(l) = g.links.get(&id) {
                    let _ = l.tx.send(Some(pong.to_json())).await;
                }
                return;
            }
            Message::Pong(_) | Message::Ack(_) => return,
            _ => {}
        }
        // Ack reliable messages at once (the real phone batches within 200 ms).
        if g.session.ack_owed() {
            let ack = g.session.send(Message::Ack(Default::default()));
            if let Some(l) = g.links.get(&id) {
                let _ = l.tx.send(Some(ack.to_json())).await;
            }
        }
        let _ = self.received.send(msg);
    }

    async fn drop_link(&self, id: u64) {
        let mut g = self.inner.lock().await;
        g.links.remove(&id);
        if g.active == Some(id) {
            g.active = None;
        }
    }

    /// Kill link `id` abruptly (the stream is closed without goodbye).
    pub async fn kill(&self, id: u64) {
        let mut g = self.inner.lock().await;
        if let Some(l) = g.links.remove(&id) {
            let _ = l.tx.send(None).await;
        }
        if g.active == Some(id) {
            g.active = None;
        }
    }

    /// Send a feature message (reliable: sequenced, replayed until acked).
    pub async fn send(&self, msg: Message) {
        let mut g = self.inner.lock().await;
        let env = g.session.send(msg);
        if let Some(l) = g.active.and_then(|a| g.links.get(&a)) {
            let _ = l.tx.send(Some(env.to_json())).await;
        }
    }

    pub async fn active_kind(&self) -> Option<String> {
        let g = self.inner.lock().await;
        g.active
            .and_then(|a| g.links.get(&a))
            .map(|l| l.kind.clone())
    }

    pub async fn pending(&self) -> usize {
        self.inner.lock().await.session.pending()
    }
}
