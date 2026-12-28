//! Links over TCP (LAN and tailnet on port 47820): TLS accept with the shared policy, the pairing
//! exchange for a new phone (PROTOCOL.md §7.2), then a link task per connection. The same
//! [`run_link`] serves any other byte stream (Bluetooth RFCOMM, relay tunnel).

use std::net::{IpAddr, SocketAddr};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::Arc;
use std::time::Duration;

use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::net::TcpListener;
use tokio::sync::{mpsc, oneshot};
use tracing::{info, warn};

use link_proto::frame::{Decoder, Frame};
use link_proto::{Envelope, HostPort, LinkCandidates, Message, PairResult};

use crate::{Ev, LinkKind, LinkOut, Shared};

static NEXT_LINK: AtomicU64 = AtomicU64::new(1);

/// Tailscale's address ranges (100.64.0.0/10, fd7a:115c:a1e0::/48).
pub fn is_tailnet(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            let o = v4.octets();
            o[0] == 100 && (o[1] & 0xc0) == 64
        }
        IpAddr::V6(v6) => {
            let s = v6.segments();
            s[0] == 0xfd7a && s[1] == 0x115c && s[2] == 0xa1e0
        }
    }
}

/// The link type of a TCP connection: `p2p` when it arrived on the laptop's Wi-Fi Direct /
/// hotspot address, `tailnet` from Tailscale's ranges, else `lan`.
pub fn classify(peer: IpAddr, local: Option<IpAddr>, p2p: &[IpAddr]) -> LinkKind {
    if local.is_some_and(|l| p2p.contains(&l)) {
        LinkKind::P2p
    } else if is_tailnet(peer) {
        LinkKind::Tailnet
    } else {
        LinkKind::Lan
    }
}

pub async fn serve_tcp(
    addr: SocketAddr,
    shared: Shared,
) -> anyhow::Result<impl std::future::Future<Output = ()>> {
    let listener = TcpListener::bind(addr).await?;
    info!(%addr, "listening");
    Ok(async move {
        loop {
            match listener.accept().await {
                Ok((stream, peer)) => {
                    let _ = stream.set_nodelay(true);
                    let local = stream.local_addr().map(|a| a.ip().to_canonical()).ok();
                    let kind = classify(peer.ip().to_canonical(), local, &shared.radio.p2p_addrs());
                    if shared.disable.is_off(kind) {
                        info!(%peer, kind = kind.as_str(), "connection on a disabled link type: dropped");
                        continue;
                    }
                    let shared = shared.clone();
                    tokio::spawn(async move {
                        if let Err(e) = accept_link(stream, kind, shared).await {
                            info!(%peer, "connection ended: {e:#}");
                        }
                    });
                }
                Err(e) => {
                    warn!("accept: {e}");
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            }
        }
    })
}

/// TLS on an incoming stream of any kind, then pairing or a session link.
pub async fn accept_link<S>(io: S, kind: LinkKind, shared: Shared) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    accept_link_then(io, kind, shared, |_| {}).await
}

/// [`accept_link`], calling `on_known(fp)` once the peer has proved it is (or just became) the
/// paired phone.
pub async fn accept_link_then<S>(
    io: S,
    kind: LinkKind,
    shared: Shared,
    on_known: impl FnOnce(&str) + Send,
) -> anyhow::Result<()>
where
    S: AsyncRead + AsyncWrite + Unpin + Send + 'static,
{
    let policy = shared.policy.clone();
    let accept: link_net::ClientPolicy = Arc::new(move |fp: &str| {
        let p = policy.read().expect("policy");
        p.paired.iter().any(|x| x == fp) || p.window_open().is_some()
    });
    let cfg = link_net::server_config(&shared.identity, accept)?;
    let (tls, fp) =
        tokio::time::timeout(Duration::from_secs(15), link_net::accept(cfg, io)).await??;
    let paired = shared.policy.read().expect("policy").paired.contains(&fp);
    let (mut rd, mut wr) = tokio::io::split(tls);
    let mut dec = Decoder::default();
    if !paired {
        pair_exchange(&mut rd, &mut wr, &mut dec, &fp, &shared).await?;
    }
    on_known(&fp);
    run_link(rd, wr, dec, kind, fp, shared).await;
    Ok(())
}

async fn read_frame<R: AsyncRead + Unpin>(rd: &mut R, dec: &mut Decoder) -> anyhow::Result<Frame> {
    let mut buf = vec![0u8; 64 * 1024];
    loop {
        if let Some(f) = dec.next_frame()? {
            return Ok(f);
        }
        let n = rd.read(&mut buf).await?;
        if n == 0 {
            anyhow::bail!("closed");
        }
        dec.push(&buf[..n]);
    }
}

async fn write_frame<W: AsyncWrite + Unpin>(wr: &mut W, f: &Frame) -> anyhow::Result<()> {
    wr.write_all(&f.encode()?).await?;
    wr.flush().await?;
    Ok(())
}

async fn pair_exchange<R, W>(
    rd: &mut R,
    wr: &mut W,
    dec: &mut Decoder,
    fp: &str,
    shared: &Shared,
) -> anyhow::Result<()>
where
    R: AsyncRead + Unpin,
    W: AsyncWrite + Unpin,
{
    let Frame::Json(text) =
        tokio::time::timeout(Duration::from_secs(30), read_frame(rd, dec)).await??
    else {
        anyhow::bail!("expected pair.request");
    };
    let Message::PairRequest(req) = Envelope::parse(&text)?.msg else {
        anyhow::bail!("expected pair.request");
    };
    let code = shared
        .policy
        .read()
        .expect("policy")
        .window_open()
        .map(|w| w.code.clone());
    let refuse = |error: &str| {
        Envelope::new(
            0,
            None,
            Message::PairResult(PairResult {
                ok: false,
                error: Some(error.into()),
                device_id: None,
                name: None,
                session: None,
                pair_id: None,
                relay: None,
            }),
        )
    };
    if code.as_deref() != Some(req.code.as_str()) {
        write_frame(wr, &Frame::Json(refuse("code").to_json())).await?;
        anyhow::bail!("wrong pairing code");
    }
    let sas = link_proto::pairing::sas(&shared.identity.fp, fp, &req.code)?;
    info!(name = %req.name, %sas, "pairing request: confirm the code on the laptop");
    let (tx, rx) = oneshot::channel();
    shared
        .tx
        .send(Ev::PairPending {
            fp: fp.to_string(),
            req,
            sas,
            reply: tx,
        })
        .await?;
    let result = tokio::time::timeout(Duration::from_secs(180), rx).await;
    match result {
        Ok(Ok(Some(res))) => {
            write_frame(
                wr,
                &Frame::Json(Envelope::new(0, None, Message::PairResult(res)).to_json()),
            )
            .await?;
            Ok(())
        }
        _ => {
            write_frame(wr, &Frame::Json(refuse("rejected").to_json())).await?;
            anyhow::bail!("pairing not confirmed");
        }
    }
}

/// A link's outgoing frames in two lanes: control (JSON, close) before file chunks (binary
/// frames), each in order. The file window bounds the chunk lane.
#[derive(Default)]
struct OutQueue {
    control: std::collections::VecDeque<LinkOut>,
    bulk: std::collections::VecDeque<LinkOut>,
}

impl OutQueue {
    fn push(&mut self, out: LinkOut) {
        match out {
            LinkOut::Frame(Frame::Binary { .. }) => self.bulk.push_back(out),
            _ => self.control.push_back(out),
        }
    }

    fn pop(&mut self) -> Option<LinkOut> {
        self.control.pop_front().or_else(|| self.bulk.pop_front())
    }
}

/// A session link: frames to the manager, the manager's frames to the stream.
pub async fn run_link<R, W>(
    mut rd: R,
    mut wr: W,
    mut dec: Decoder,
    kind: LinkKind,
    fp: String,
    shared: Shared,
) where
    R: AsyncRead + Unpin + Send + 'static,
    W: AsyncWrite + Unpin + Send + 'static,
{
    let id = NEXT_LINK.fetch_add(1, Ordering::Relaxed);
    let (tx, mut rx) = mpsc::channel::<LinkOut>(256);
    if shared.tx.send(Ev::Up { id, kind, fp, tx }).await.is_err() {
        return;
    }
    let mgr = shared.tx.clone();
    let started = std::time::Instant::now();
    let rx_n = std::sync::Arc::new(AtomicU64::new(0));
    let tx_n = AtomicU64::new(0);
    let rx_count = rx_n.clone();
    // Why the link ended, for the log: short Bluetooth links have to be told apart (the peer
    // closed, a read or write failed, or this side closed it).
    let mut reader = tokio::spawn(async move {
        loop {
            match read_frame(&mut rd, &mut dec).await {
                Ok(frame) => {
                    rx_count.fetch_add(1, Ordering::Relaxed);
                    if mgr.send(Ev::In { id, frame }).await.is_err() {
                        return "manager gone".to_string();
                    }
                }
                Err(e) => return format!("read: {e:#}"),
            }
        }
    });
    let writer = async {
        let mut q = OutQueue::default();
        loop {
            // Take what is already queued so control frames pass the file chunks ahead of them.
            while let Ok(out) = rx.try_recv() {
                q.push(out);
            }
            let out = match q.pop() {
                Some(out) => out,
                None => match rx.recv().await {
                    Some(out) => out,
                    None => break,
                },
            };
            let r = match out {
                LinkOut::Json(j) => write_frame(&mut wr, &Frame::Json(j)).await,
                LinkOut::Frame(f) => write_frame(&mut wr, &f).await,
                LinkOut::Close => {
                    let _ = wr.shutdown().await;
                    return "closed here".to_string();
                }
            };
            if let Err(e) = r {
                return format!("write: {e:#}");
            }
            tx_n.fetch_add(1, Ordering::Relaxed);
        }
        let _ = wr.shutdown().await;
        "closed here".to_string()
    };
    // The link ends when either direction ends (peer closed, manager closed it, write failed).
    let cause = tokio::select! {
        c = writer => c,
        c = &mut reader => c.unwrap_or_else(|e| format!("reader: {e}")),
    };
    reader.abort();
    info!(
        id,
        kind = kind.as_str(),
        secs = started.elapsed().as_secs(),
        frames_in = rx_n.load(Ordering::Relaxed),
        frames_out = tx_n.load(Ordering::Relaxed),
        cause,
        "link ended"
    );
    let _ = shared.tx.send(Ev::Down { id }).await;
}

/// This laptop's LAN and tailnet addresses (from `ip -j addr`) and MagicDNS name.
/// Advertise `_edexlink._tcp` on the LAN (PROTOCOL.md §6.1) through Avahi's publisher, which
/// follows address changes by itself. Restarted if it exits; quietly off without Avahi.
pub async fn advertise_mdns(
    name: String,
    device_id: String,
    port: u16,
    mut resume: tokio::sync::watch::Receiver<u64>,
) {
    let mut backoff = Duration::from_secs(5);
    loop {
        let child = tokio::process::Command::new("avahi-publish-service")
            .args([
                &format!("eDEX Link {name}"),
                "_edexlink._tcp",
                &port.to_string(),
                &format!("id={device_id}"),
                "v=1",
            ])
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .kill_on_drop(true)
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) => {
                tracing::info!("mdns: avahi-publish-service unavailable ({e}); LAN discovery off");
                return;
            }
        };
        tracing::info!("mdns: advertising _edexlink._tcp");
        let started = std::time::Instant::now();
        tokio::select! {
            _ = child.wait() => {}
            // After sleep Avahi may hold a stale registration: publish afresh, no backoff.
            _ = resume.changed() => {
                let _ = child.kill().await;
                backoff = Duration::from_secs(5);
                continue;
            }
        }
        if started.elapsed() > Duration::from_secs(60) {
            backoff = Duration::from_secs(5);
        }
        tracing::warn!("mdns: publisher exited, restarting in {backoff:?}");
        tokio::time::sleep(backoff).await;
        backoff = (backoff * 2).min(Duration::from_secs(300));
    }
}

/// Container, VM and bridge interfaces (and plain tun/tap): the phone can't reach them, and it
/// tries each advertised address for 4 s before falling back to the relay. Tailscale (its own
/// `tailscale*` tun) is announced separately as `tailnet`.
fn virtual_iface(name: &str) -> bool {
    const PREFIXES: [&str; 11] = [
        "docker", "br-", "veth", "virbr", "vmnet", "lxc", "podman", "cni", "flannel", "tun", "tap",
    ];
    PREFIXES.iter().any(|p| name.starts_with(p))
}

pub fn local_candidates(port: u16) -> LinkCandidates {
    let mut c = LinkCandidates::default();
    let out = std::process::Command::new("ip")
        .args(["-j", "addr"])
        .output();
    if let Ok(out) = out {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
            for iface in v.as_array().into_iter().flatten() {
                let name = iface["ifname"].as_str().unwrap_or_default();
                // p2p-* interfaces are Wi-Fi Direct groups (announced as `p2p`, not `lan`).
                if name == "lo"
                    || name.starts_with("p2p-")
                    || virtual_iface(name)
                    || iface["operstate"] == "DOWN"
                {
                    continue;
                }
                for a in iface["addr_info"].as_array().into_iter().flatten() {
                    let Some(ip) = a["local"].as_str().and_then(|s| s.parse::<IpAddr>().ok())
                    else {
                        continue;
                    };
                    if a["scope"] != "global" {
                        continue;
                    }
                    let hp = HostPort {
                        host: ip.to_string(),
                        port,
                    };
                    if is_tailnet(ip) || name.starts_with("tailscale") {
                        c.tailnet.push(hp);
                    } else if ip.is_ipv4() {
                        c.lan.push(hp);
                    }
                }
            }
        }
    }
    if let Ok(out) = std::process::Command::new("tailscale")
        .args(["status", "--json"])
        .output()
    {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(&out.stdout) {
            if let Some(dns) = v["Self"]["DNSName"]
                .as_str()
                .map(|s| s.trim_end_matches('.'))
                .filter(|s| !s.is_empty())
            {
                c.tailnet.push(HostPort {
                    host: dns.to_string(),
                    port,
                });
            }
        }
    }
    c
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_frames_pass_queued_file_chunks() {
        let chunk = |n: u64| {
            LinkOut::Frame(Frame::Binary {
                header: serde_json::json!({"offset": n}),
                data: vec![0; 4],
            })
        };
        let mut q = OutQueue::default();
        q.push(chunk(0));
        q.push(chunk(1));
        q.push(LinkOut::Json("p2p.request".into()));
        q.push(chunk(2));
        q.push(LinkOut::Json("pong".into()));
        let order: Vec<String> = std::iter::from_fn(|| q.pop())
            .map(|o| match o {
                LinkOut::Json(j) => j,
                LinkOut::Frame(Frame::Binary { header, .. }) => {
                    format!("chunk {}", header["offset"])
                }
                _ => "other".into(),
            })
            .collect();
        assert_eq!(
            order,
            ["p2p.request", "pong", "chunk 0", "chunk 1", "chunk 2"]
        );
    }

    #[test]
    fn virtual_interfaces_are_not_candidates() {
        for name in [
            "docker0",
            "br-3f2a1b",
            "veth12ab",
            "virbr0",
            "vmnet8",
            "lxcbr0",
            "podman0",
            "cni0",
            "flannel.1",
            "tun0",
            "tap0",
        ] {
            assert!(virtual_iface(name), "{name}");
        }
        for name in ["wlan0", "wlp2s0", "eth0", "enp3s0", "tailscale0", "wg0"] {
            assert!(!virtual_iface(name), "{name}");
        }
    }

    #[test]
    fn tailnet_ranges() {
        assert!(is_tailnet("100.90.62.61".parse().unwrap()));
        assert!(is_tailnet("100.127.0.1".parse().unwrap()));
        assert!(!is_tailnet("100.128.0.1".parse().unwrap()));
        assert!(!is_tailnet("192.168.25.77".parse().unwrap()));
        assert!(is_tailnet("fd7a:115c:a1e0::1".parse().unwrap()));
    }

    #[test]
    fn p2p_connections_are_labelled() {
        let p2p: Vec<IpAddr> = vec!["192.168.49.1".parse().unwrap()];
        let phone: IpAddr = "192.168.49.23".parse().unwrap();
        assert_eq!(classify(phone, Some(p2p[0]), &p2p), LinkKind::P2p);
        let lan: IpAddr = "192.168.25.77".parse().unwrap();
        assert_eq!(
            classify("192.168.25.9".parse().unwrap(), Some(lan), &p2p),
            LinkKind::Lan
        );
        assert_eq!(
            classify(
                "100.101.96.54".parse().unwrap(),
                Some("100.90.62.61".parse().unwrap()),
                &p2p
            ),
            LinkKind::Tailnet
        );
    }
}
