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
    tx: mpsc::Sender<Option<Frame>>,
    kind: String,
}

struct Inner {
    session: Session,
    links: HashMap<u64, Link>,
    active: Option<u64>,
    next_id: u64,
    /// Files being received: offer and the bytes so far.
    incoming: HashMap<String, (link_proto::FileOffer, Vec<u8>)>,
    /// Files being sent: name → bytes.
    outgoing: HashMap<String, Vec<u8>>,
    /// File chunk bytes received per link type.
    chunk_bytes: HashMap<String, u64>,
    /// Withhold `file.progress` (tests: stalls the laptop's send window).
    hold_progress: bool,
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
                    incoming: HashMap::new(),
                    outgoing: HashMap::new(),
                    chunk_bytes: HashMap::new(),
                    hold_progress: false,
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
        let (tx, mut rx) = mpsc::channel::<Option<Frame>>(256);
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
            let _ = tx.send(Some(Frame::Json(hello.to_json()))).await;
            id
        };
        tokio::spawn(async move {
            while let Some(Some(frame)) = rx.recv().await {
                if wr.write_all(&frame.encode().expect("frame")).await.is_err() {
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
                    match f {
                        Frame::Json(t) => {
                            if let Ok(env) = Envelope::parse(&t) {
                                me.on_envelope(id, env).await;
                            }
                        }
                        Frame::Binary { header, data } => me.on_chunk(id, header, data).await,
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
                            let _ = l.tx.send(Some(Frame::Json(f))).await;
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
                        let _ = l.tx.send(Some(Frame::Json(f))).await;
                    }
                }
            }
            Message::Ping(p) => {
                let pong = Envelope::new(0, Some(g.session.last_rx()), Message::Pong(p.clone()));
                if let Some(l) = g.links.get(&id) {
                    let _ = l.tx.send(Some(Frame::Json(pong.to_json()))).await;
                }
                return;
            }
            Message::Pong(_) | Message::Ack(_) => return,
            Message::FileOffer(o) => {
                g.incoming
                    .insert(o.xfer_id.clone(), (o.clone(), Vec::new()));
                let env = g.session.send(Message::FileAccept(link_proto::FileAccept {
                    xfer_id: o.xfer_id.clone(),
                    offset: 0,
                }));
                if let Some(l) = g.active.and_then(|a| g.links.get(&a)) {
                    let _ = l.tx.send(Some(Frame::Json(env.to_json()))).await;
                }
            }
            Message::FileAccept(a) => {
                // Stream the file from the accepted offset over the active link.
                if let (Some(data), Some(l)) = (
                    g.outgoing.get(&a.xfer_id).cloned(),
                    g.active.and_then(|x| g.links.get(&x)),
                ) {
                    let tx = l.tx.clone();
                    let xfer = a.xfer_id.clone();
                    let from = a.offset as usize;
                    tokio::spawn(async move {
                        let mut off = from;
                        while off < data.len() {
                            let end = (off + link_proto::CHUNK).min(data.len());
                            let header = serde_json::json!({"xfer_id": xfer, "offset": off});
                            if tx
                                .send(Some(Frame::Binary {
                                    header,
                                    data: data[off..end].to_vec(),
                                }))
                                .await
                                .is_err()
                            {
                                break;
                            }
                            off = end;
                        }
                    });
                }
            }
            _ => {}
        }
        // Ack reliable messages at once (the real phone batches within 200 ms).
        if g.session.ack_owed() {
            let ack = g.session.send(Message::Ack(Default::default()));
            if let Some(l) = g.links.get(&id) {
                let _ = l.tx.send(Some(Frame::Json(ack.to_json()))).await;
            }
        }
        let _ = self.received.send(msg);
    }

    async fn on_chunk(&self, link: u64, header: serde_json::Value, data: Vec<u8>) {
        let Ok(h) = serde_json::from_value::<link_proto::ChunkHeader>(header) else {
            return;
        };
        let mut g = self.inner.lock().await;
        let hold = g.hold_progress;
        if let Some(kind) = g.links.get(&link).map(|l| l.kind.clone()) {
            *g.chunk_bytes.entry(kind).or_default() += data.len() as u64;
        }
        let Some((offer, buf)) = g.incoming.get_mut(&h.xfer_id) else {
            return;
        };
        if h.offset as usize != buf.len() {
            return;
        }
        buf.extend_from_slice(&data);
        let (got, size) = (buf.len() as u64, offer.size);
        let mut out = Vec::new();
        if !hold && (got % (1 << 20) < data.len() as u64 || got == size) {
            out.push(Message::FileProgress(link_proto::FileProgress {
                xfer_id: h.xfer_id.clone(),
                received: got,
            }));
        }
        if got == size {
            use sha2::Digest;
            let ok = link_proto::hex(&sha2::Sha256::digest(&buf[..])) == offer.sha256;
            out.push(Message::FileDone(link_proto::FileDone {
                xfer_id: h.xfer_id.clone(),
                ok,
                error: (!ok).then(|| "sha256".into()),
            }));
            let (offer, bytes) = g.incoming.remove(&h.xfer_id).expect("present");
            let _ = self.received.send(Message::Unknown {
                t: "fake.file_received".into(),
                b: serde_json::json!({"name": offer.name, "size": bytes.len(), "ok": ok}),
            });
        }
        for m in out {
            let env = g.session.send(m);
            if let Some(l) = g.active.and_then(|a| g.links.get(&a)) {
                let _ = l.tx.send(Some(Frame::Json(env.to_json()))).await;
            }
        }
    }

    /// Offer a file to the laptop (`file.offer`; chunks follow its `file.accept`).
    pub async fn send_file(&self, name: &str, data: Vec<u8>) -> String {
        self.send_file_as(&crate::store::random_hex(16), name, data)
            .await
    }

    /// Offer a file under a given `xfer_id` (the answer to the laptop's `file.get`).
    pub async fn send_file_as(&self, xfer: &str, name: &str, data: Vec<u8>) -> String {
        use sha2::Digest;
        let xfer = xfer.to_string();
        let offer = link_proto::FileOffer {
            xfer_id: xfer.clone(),
            name: name.into(),
            size: data.len() as u64,
            mime: String::new(),
            sha256: link_proto::hex(&sha2::Sha256::digest(&data)),
            mtime: 0,
        };
        self.inner.lock().await.outgoing.insert(xfer.clone(), data);
        self.send(Message::FileOffer(offer)).await;
        xfer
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
            let _ = l.tx.send(Some(Frame::Json(env.to_json()))).await;
        }
    }

    pub async fn active_kind(&self) -> Option<String> {
        let g = self.inner.lock().await;
        g.active
            .and_then(|a| g.links.get(&a))
            .map(|l| l.kind.clone())
    }

    /// Withhold `file.progress` while `hold` (the laptop's send window stalls); on release, report
    /// what arrived so far.
    pub async fn hold_progress(&self, hold: bool) {
        let mut g = self.inner.lock().await;
        g.hold_progress = hold;
        if hold {
            return;
        }
        let progress: Vec<Message> = g
            .incoming
            .iter()
            .map(|(x, (_, buf))| {
                Message::FileProgress(link_proto::FileProgress {
                    xfer_id: x.clone(),
                    received: buf.len() as u64,
                })
            })
            .collect();
        for m in progress {
            let env = g.session.send(m);
            if let Some(l) = g.active.and_then(|a| g.links.get(&a)) {
                let _ = l.tx.send(Some(Frame::Json(env.to_json()))).await;
            }
        }
    }

    /// File chunk bytes that arrived on links of type `kind`.
    pub async fn chunk_bytes(&self, kind: &str) -> u64 {
        self.inner
            .lock()
            .await
            .chunk_bytes
            .get(kind)
            .copied()
            .unwrap_or(0)
    }

    pub async fn pending(&self) -> usize {
        self.inner.lock().await.session.pending()
    }
}
