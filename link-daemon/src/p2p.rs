//! Wi-Fi Direct / hotspot on demand (PROTOCOL.md §6.4) and the bulk rule (§6.4, §6.5).
//!
//! - [`bulk_plan`]: which link a file's chunks go on (the fastest authenticated one) and whether
//!   a fast link must be raised first.
//! - [`P2p`]: the negotiation as a pure state machine: inputs (a bulk need, backend results, the
//!   phone's `link.p2p.*` messages, ticks) → [`Action`]s the manager carries out. The radio work is
//!   behind [`Backend`] (NetworkManager in [`crate::nm`], a fake in tests).
//!
//! Order of attempts for a big file with only `bt` (or the relay): the laptop raises a group
//! (`link.p2p.offer mode:p2p`); if it can't, or the phone answers `ok:false`, it asks the phone for
//! a hotspot (`link.p2p.request`) and joins it; if that fails too the transfer falls back to the
//! relay, then trickles over `bt`. The group is torn down after 60 s without bulk traffic.

use std::future::Future;
use std::net::IpAddr;
use std::pin::Pin;
use std::time::{Duration, Instant};

use link_proto::{Message, OkResult, P2pOffer, P2pRequest};

use crate::LinkKind;

/// Tear the group/hotspot down after this long without bulk traffic.
pub const IDLE_TEARDOWN: Duration = Duration::from_secs(60);
/// A setup step (group start, phone's answer, the phone dialing in, joining) may take this long.
pub const SETUP_TIMEOUT: Duration = Duration::from_secs(45);
/// After a failure, don't try again for this long (unless the network changes).
pub const RETRY_AFTER: Duration = Duration::from_secs(300);
/// Default `bulk_max_bt_bytes` (§6.5).
pub const BULK_MAX_BT_DEFAULT: u64 = 25 * 1024 * 1024;

/// Link speed rank for bulk data: p2p > lan > tailnet > relay > bt.
pub fn speed_rank(k: LinkKind) -> u8 {
    match k {
        LinkKind::P2p => 0,
        LinkKind::Lan => 1,
        LinkKind::Tailnet => 2,
        LinkKind::Relay => 3,
        LinkKind::Bt => 4,
    }
}

/// Chunk size on a link (§6.2: 16 KiB on Bluetooth).
pub fn chunk_size(k: LinkKind) -> usize {
    if k == LinkKind::Bt {
        link_proto::CHUNK_BT
    } else {
        link_proto::CHUNK
    }
}

/// How far a file sender may run ahead of the receiver on a link (smaller on the relay, so
/// control messages don't wait behind megabytes of file data there).
pub fn send_window(k: LinkKind) -> u64 {
    if k == LinkKind::Relay {
        crate::files::RELAY_WINDOW
    } else {
        crate::files::WINDOW
    }
}

/// Where a file's chunks go.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Plan {
    /// The link to send on (`None`: hold the transfer for now).
    pub link: Option<u64>,
    /// Raise Wi-Fi Direct / the hotspot.
    pub raise_p2p: bool,
}

/// The bulk rule for one file of `size` bytes over the authenticated `links` (id, kind).
/// `p2p_failed`: raising a fast link already failed (or is impossible); `started`: bytes of this
/// file were already acknowledged (a running transfer keeps going while a better link is raised).
pub fn bulk_plan(
    links: &[(u64, LinkKind)],
    size: u64,
    bulk_max_bt: u64,
    p2p_failed: bool,
    started: bool,
) -> Plan {
    let Some(&(id, kind)) = links.iter().min_by_key(|(id, k)| (speed_rank(*k), *id)) else {
        return Plan {
            link: None,
            raise_p2p: false,
        };
    };
    if size <= bulk_max_bt {
        return Plan {
            link: Some(id),
            raise_p2p: false,
        };
    }
    match kind {
        LinkKind::P2p | LinkKind::Lan | LinkKind::Tailnet => Plan {
            link: Some(id),
            raise_p2p: false,
        },
        // The relay works but is slow and metered: use it while a direct link is raised.
        LinkKind::Relay => Plan {
            link: Some(id),
            raise_p2p: !p2p_failed,
        },
        // Bluetooth alone: don't start a big file on it until p2p/hotspot is known not to work.
        LinkKind::Bt if p2p_failed => Plan {
            link: Some(id),
            raise_p2p: false,
        },
        LinkKind::Bt => Plan {
            link: started.then_some(id),
            raise_p2p: true,
        },
    }
}

/// A group this laptop raised (group owner).
#[derive(Debug, Clone, PartialEq)]
pub struct GroupInfo {
    pub ssid: String,
    pub passphrase: String,
    pub freq: Option<u32>,
    /// The laptop's address on the group.
    pub host: IpAddr,
}

/// What the radio can do right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Caps {
    /// Raise a Wi-Fi Direct group as owner.
    pub go: bool,
    /// Join the phone's hotspot without leaving the current Wi-Fi.
    pub join: bool,
}

pub type BoxFut<'a, T> = Pin<Box<dyn Future<Output = T> + Send + 'a>>;

/// The radio side (NetworkManager on a real laptop).
pub trait Backend: Send + Sync + 'static {
    fn caps(&self) -> BoxFut<'_, Caps>;
    fn start_group(&self) -> BoxFut<'_, anyhow::Result<GroupInfo>>;
    /// Join the hotspot; returns the laptop's address on it.
    fn join(&self, ssid: String, passphrase: String) -> BoxFut<'_, anyhow::Result<IpAddr>>;
    /// Remove the group / leave the hotspot (idempotent).
    fn teardown(&self) -> BoxFut<'_, ()>;
}

#[derive(Debug, Clone, PartialEq)]
pub enum Input {
    /// A bulk transfer needs a fast link.
    Need,
    Caps(Caps),
    Started(Result<GroupInfo, String>),
    /// `link.p2p.result` from the phone.
    PeerResult(OkResult),
    /// `link.p2p.offer` from the phone (`mode: hotspot`).
    PeerOffer(P2pOffer),
    Joined(Result<IpAddr, String>),
    /// A `p2p` link authenticated.
    LinkUp,
    /// The last `p2p` link went down.
    LinkLost,
    /// Bulk bytes moved.
    Traffic,
    /// `link.p2p.close` from the phone.
    PeerClose,
    Tick,
    /// Sleep, unpair, network change: drop everything, forget failures.
    Reset,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Ask the backend for [`Caps`].
    Probe,
    StartGroup,
    Join {
        ssid: String,
        passphrase: String,
    },
    Teardown,
    /// An unsequenced control message to the phone.
    Send(Message),
    /// The laptop's p2p addresses changed: update the listener and re-send `link.candidates`.
    Addresses(Vec<IpAddr>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Probing,
    Starting,
    /// `link.p2p.offer mode:p2p` sent; waiting for the phone to dial in.
    Offered,
    /// `link.p2p.request mode:hotspot` sent.
    AskedHotspot,
    Joining,
    Up,
    Failed,
}

pub struct P2p {
    phase: Phase,
    since: Instant,
    last_traffic: Instant,
    failed_at: Option<Instant>,
    caps: Caps,
    /// A group or hotspot connection exists and must be torn down.
    held: bool,
    addrs: Vec<IpAddr>,
    port: u16,
    /// No backend (disabled or unavailable): every need fails at once.
    disabled: bool,
}

impl P2p {
    pub fn new(port: u16, disabled: bool, now: Instant) -> P2p {
        P2p {
            phase: Phase::Idle,
            since: now,
            last_traffic: now,
            failed_at: None,
            caps: Caps::default(),
            held: false,
            addrs: Vec::new(),
            port,
            disabled,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// The laptop's address on a joined hotspot (for `link.candidates.p2p`).
    pub fn addrs(&self) -> &[IpAddr] {
        &self.addrs
    }

    /// A fast link can't be had now: bulk falls back to the relay, then `bt`.
    pub fn failed(&self, now: Instant) -> bool {
        self.disabled
            || (self.phase == Phase::Failed
                && self
                    .failed_at
                    .is_some_and(|t| now.duration_since(t) < RETRY_AFTER))
    }

    fn go(&mut self, phase: Phase, now: Instant) {
        self.phase = phase;
        self.since = now;
    }

    fn release(&mut self, out: &mut Vec<Action>) {
        if self.held {
            self.held = false;
            out.push(Action::Teardown);
        }
        if !self.addrs.is_empty() {
            self.addrs.clear();
            out.push(Action::Addresses(Vec::new()));
        }
    }

    fn fail(&mut self, now: Instant, out: &mut Vec<Action>) {
        self.release(out);
        self.go(Phase::Failed, now);
        self.failed_at = Some(now);
    }

    fn ask_hotspot(&mut self, now: Instant, out: &mut Vec<Action>) {
        if self.caps.join {
            out.push(Action::Send(Message::LinkP2pRequest(P2pRequest {
                mode: "hotspot".into(),
            })));
            self.go(Phase::AskedHotspot, now);
        } else {
            self.fail(now, out);
        }
    }

    pub fn step(&mut self, input: Input, now: Instant) -> Vec<Action> {
        let mut out = Vec::new();
        match input {
            Input::Need => {
                if self.disabled {
                    return out;
                }
                let retry = self.phase == Phase::Failed && !self.failed(now);
                if self.phase == Phase::Idle || retry {
                    self.go(Phase::Probing, now);
                    out.push(Action::Probe);
                }
            }
            Input::Caps(c) if self.phase == Phase::Probing => {
                self.caps = c;
                if c.go {
                    self.go(Phase::Starting, now);
                    out.push(Action::StartGroup);
                } else {
                    self.ask_hotspot(now, &mut out);
                }
            }
            Input::Started(r) if self.phase == Phase::Starting => match r {
                Ok(g) => {
                    self.held = true;
                    self.addrs = vec![g.host];
                    out.push(Action::Addresses(self.addrs.clone()));
                    out.push(Action::Send(Message::LinkP2pOffer(P2pOffer {
                        mode: "p2p".into(),
                        ssid: g.ssid,
                        passphrase: g.passphrase,
                        freq: g.freq,
                        host: Some(g.host.to_string()),
                        port: Some(self.port),
                    })));
                    self.last_traffic = now;
                    self.go(Phase::Offered, now);
                }
                Err(e) => {
                    tracing::info!("p2p: no group ({e}); asking the phone for a hotspot");
                    self.ask_hotspot(now, &mut out);
                }
            },
            Input::Started(Ok(_)) => {
                // Too late (timed out meanwhile): don't leave the group up.
                out.push(Action::Teardown);
            }
            Input::PeerResult(r) => match self.phase {
                Phase::Offered if !r.ok => {
                    tracing::info!(error = ?r.error, "p2p: the phone couldn't join the group");
                    self.release(&mut out);
                    self.ask_hotspot(now, &mut out);
                }
                Phase::AskedHotspot if !r.ok => {
                    tracing::info!(error = ?r.error, "p2p: the phone has no hotspot either");
                    self.fail(now, &mut out);
                }
                _ => {}
            },
            Input::PeerOffer(o) => {
                if o.mode != "hotspot" || self.disabled {
                    out.push(Action::Send(Message::LinkP2pResult(OkResult {
                        ok: false,
                        error: Some("unsupported".into()),
                    })));
                } else if matches!(
                    self.phase,
                    Phase::Idle | Phase::Failed | Phase::AskedHotspot | Phase::Probing
                ) {
                    self.go(Phase::Joining, now);
                    out.push(Action::Join {
                        ssid: o.ssid,
                        passphrase: o.passphrase,
                    });
                }
            }
            Input::Joined(r) if self.phase == Phase::Joining => match r {
                Ok(ip) => {
                    self.held = true;
                    self.addrs = vec![ip];
                    self.last_traffic = now;
                    out.push(Action::Addresses(self.addrs.clone()));
                    self.go(Phase::Up, now);
                }
                Err(e) => {
                    tracing::info!("p2p: joining the phone's hotspot failed: {e}");
                    self.held = true; // a half-made connection: remove it
                    out.push(Action::Send(Message::LinkP2pResult(OkResult {
                        ok: false,
                        error: Some(e),
                    })));
                    self.fail(now, &mut out);
                }
            },
            Input::Joined(Ok(_)) => out.push(Action::Teardown),
            Input::LinkUp => {
                if matches!(self.phase, Phase::Offered | Phase::Joining | Phase::Up) {
                    self.last_traffic = now;
                    self.go(Phase::Up, now);
                }
            }
            Input::LinkLost => {
                // The group / hotspot broke under us: don't loop on a flaky radio; bulk falls back
                // to the relay or bt and p2p is tried again later.
                if self.phase == Phase::Up {
                    tracing::info!("p2p: link lost");
                    out.push(Action::Send(Message::LinkP2pClose(Default::default())));
                    self.fail(now, &mut out);
                }
            }
            Input::Traffic => self.last_traffic = now,
            Input::PeerClose => {
                if self.phase != Phase::Failed {
                    self.release(&mut out);
                    self.go(Phase::Idle, now);
                }
            }
            Input::Tick => match self.phase {
                Phase::Probing
                | Phase::Starting
                | Phase::Offered
                | Phase::AskedHotspot
                | Phase::Joining
                    if now.duration_since(self.since) > SETUP_TIMEOUT =>
                {
                    tracing::info!(phase = ?self.phase, "p2p: setup timed out");
                    if self.phase == Phase::Offered {
                        out.push(Action::Send(Message::LinkP2pClose(Default::default())));
                    }
                    self.fail(now, &mut out);
                }
                Phase::Up if now.duration_since(self.last_traffic) > IDLE_TEARDOWN => {
                    tracing::info!("p2p: idle for 60 s, closing");
                    out.push(Action::Send(Message::LinkP2pClose(Default::default())));
                    self.release(&mut out);
                    self.go(Phase::Idle, now);
                }
                _ => {}
            },
            Input::Reset => {
                self.release(&mut out);
                self.failed_at = None;
                self.go(Phase::Idle, now);
            }
            // Results that arrive in another phase are stale.
            Input::Caps(_) | Input::Started(Err(_)) | Input::Joined(Err(_)) => {}
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use LinkKind::{Bt, Lan, Relay, Tailnet};
    const P2P: LinkKind = LinkKind::P2p;

    const MB: u64 = 1024 * 1024;

    #[test]
    fn bulk_link_selection() {
        let max = BULK_MAX_BT_DEFAULT;
        // Small files go on the fastest link, whatever it is.
        assert_eq!(
            bulk_plan(&[(1, Bt)], MB, max, false, false),
            Plan {
                link: Some(1),
                raise_p2p: false
            }
        );
        assert_eq!(
            bulk_plan(
                &[(1, Bt), (2, Relay), (3, Tailnet), (4, Lan)],
                MB,
                max,
                false,
                false
            )
            .link,
            Some(4)
        );
        assert_eq!(
            bulk_plan(&[(4, Lan), (5, P2P)], MB, max, false, false).link,
            Some(5)
        );
        // Big file, a fast link exists: just use it.
        assert_eq!(
            bulk_plan(&[(1, Bt), (3, Tailnet)], 100 * MB, max, false, false),
            Plan {
                link: Some(3),
                raise_p2p: false
            }
        );
        // Big file on bt alone: hold it and raise p2p.
        assert_eq!(
            bulk_plan(&[(1, Bt)], 100 * MB, max, false, false),
            Plan {
                link: None,
                raise_p2p: true
            }
        );
        // …a running transfer keeps trickling meanwhile.
        assert_eq!(
            bulk_plan(&[(1, Bt)], 100 * MB, max, false, true),
            Plan {
                link: Some(1),
                raise_p2p: true
            }
        );
        // Big file with the relay: use the relay while p2p is raised.
        assert_eq!(
            bulk_plan(&[(1, Bt), (2, Relay)], 100 * MB, max, false, false),
            Plan {
                link: Some(2),
                raise_p2p: true
            }
        );
        // p2p failed: relay, then bt.
        assert_eq!(
            bulk_plan(&[(1, Bt), (2, Relay)], 100 * MB, max, true, false),
            Plan {
                link: Some(2),
                raise_p2p: false
            }
        );
        assert_eq!(
            bulk_plan(&[(1, Bt)], 100 * MB, max, true, false),
            Plan {
                link: Some(1),
                raise_p2p: false
            }
        );
        // The phone's policy decides what "big" is.
        assert_eq!(bulk_plan(&[(1, Bt)], 2 * MB, MB, false, false).link, None);
        assert_eq!(
            bulk_plan(&[], MB, max, false, false),
            Plan {
                link: None,
                raise_p2p: false
            }
        );
        assert_eq!(chunk_size(Bt), 16 * 1024);
        assert_eq!(chunk_size(Lan), link_proto::CHUNK);
        assert_eq!(send_window(Relay), crate::files::RELAY_WINDOW);
        assert_eq!(send_window(Lan), crate::files::WINDOW);
        // At least two progress intervals (1 MiB): the sender keeps streaming between them.
        assert!(send_window(Relay) >= 2 * 1024 * 1024);
    }

    fn group() -> GroupInfo {
        GroupInfo {
            ssid: "DIRECT-ab-eDEX".into(),
            passphrase: "secretpass".into(),
            freq: Some(5180),
            host: "192.168.49.1".parse().unwrap(),
        }
    }

    fn sends(a: &[Action]) -> Vec<String> {
        a.iter()
            .filter_map(|x| match x {
                Action::Send(m) => Some(m.type_name().to_string()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn group_owner_path_and_idle_teardown() {
        let t0 = Instant::now();
        let mut p = P2p::new(47820, false, t0);
        assert_eq!(p.step(Input::Need, t0), vec![Action::Probe]);
        assert!(p.step(Input::Need, t0).is_empty(), "one attempt at a time");
        assert_eq!(
            p.step(
                Input::Caps(Caps {
                    go: true,
                    join: true
                }),
                t0
            ),
            vec![Action::StartGroup]
        );
        let a = p.step(Input::Started(Ok(group())), t0);
        assert_eq!(
            a[0],
            Action::Addresses(vec!["192.168.49.1".parse().unwrap()])
        );
        match &a[1] {
            Action::Send(Message::LinkP2pOffer(o)) => {
                assert_eq!(o.mode, "p2p");
                assert_eq!(o.host.as_deref(), Some("192.168.49.1"));
                assert_eq!(o.port, Some(47820));
                assert_eq!(o.freq, Some(5180));
            }
            other => panic!("{other:?}"),
        }
        assert_eq!(p.phase(), Phase::Offered);
        p.step(Input::LinkUp, t0 + Duration::from_secs(5));
        assert_eq!(p.phase(), Phase::Up);
        // Traffic keeps it up; 60 s of silence closes it.
        p.step(Input::Traffic, t0 + Duration::from_secs(50));
        assert!(p
            .step(Input::Tick, t0 + Duration::from_secs(100))
            .is_empty());
        let a = p.step(Input::Tick, t0 + Duration::from_secs(111));
        assert_eq!(sends(&a), vec!["link.p2p.close"]);
        assert!(a.contains(&Action::Teardown));
        assert!(a.contains(&Action::Addresses(vec![])));
        assert_eq!(p.phase(), Phase::Idle);
        assert!(!p.failed(t0 + Duration::from_secs(111)));
    }

    #[test]
    fn refused_offer_falls_back_to_hotspot_then_fails() {
        let t0 = Instant::now();
        let mut p = P2p::new(47820, false, t0);
        p.step(Input::Need, t0);
        p.step(
            Input::Caps(Caps {
                go: true,
                join: true,
            }),
            t0,
        );
        p.step(Input::Started(Ok(group())), t0);
        let a = p.step(
            Input::PeerResult(OkResult {
                ok: false,
                error: Some("busy".into()),
            }),
            t0,
        );
        assert!(a.contains(&Action::Teardown));
        assert_eq!(sends(&a), vec!["link.p2p.request"]);
        assert_eq!(p.phase(), Phase::AskedHotspot);
        p.step(
            Input::PeerResult(OkResult {
                ok: false,
                error: None,
            }),
            t0,
        );
        assert_eq!(p.phase(), Phase::Failed);
        assert!(p.failed(t0));
        // Retried only after a while, or after a reset.
        assert!(p.step(Input::Need, t0 + Duration::from_secs(10)).is_empty());
        assert_eq!(
            p.step(Input::Need, t0 + RETRY_AFTER + Duration::from_secs(1)),
            vec![Action::Probe]
        );
        p.step(Input::Reset, t0);
        assert_eq!(p.phase(), Phase::Idle);
    }

    #[test]
    fn no_group_owner_joins_the_phones_hotspot() {
        let t0 = Instant::now();
        let mut p = P2p::new(47820, false, t0);
        p.step(Input::Need, t0);
        let a = p.step(
            Input::Caps(Caps {
                go: false,
                join: true,
            }),
            t0,
        );
        assert_eq!(sends(&a), vec!["link.p2p.request"]);
        let a = p.step(
            Input::PeerOffer(P2pOffer {
                mode: "hotspot".into(),
                ssid: "AndroidShare_1234".into(),
                passphrase: "pw123456".into(),
                freq: None,
                host: None,
                port: None,
            }),
            t0,
        );
        assert_eq!(
            a,
            vec![Action::Join {
                ssid: "AndroidShare_1234".into(),
                passphrase: "pw123456".into()
            }]
        );
        let ip: IpAddr = "10.0.0.7".parse().unwrap();
        assert_eq!(
            p.step(Input::Joined(Ok(ip)), t0),
            vec![Action::Addresses(vec![ip])]
        );
        assert_eq!(p.addrs(), &[ip]);
        assert_eq!(p.phase(), Phase::Up);
        // The phone closes it.
        let mut q = P2p::new(47820, false, t0);
        q.step(Input::Need, t0);
        q.step(
            Input::Caps(Caps {
                go: true,
                join: false,
            }),
            t0,
        );
        q.step(Input::Started(Ok(group())), t0);
        q.step(Input::LinkUp, t0);
        let lost = q.step(Input::LinkLost, t0);
        assert_eq!(sends(&lost), vec!["link.p2p.close"]);
        assert!(lost.contains(&Action::Teardown) && q.failed(t0));
        let a = p.step(Input::PeerClose, t0);
        assert_eq!(a, vec![Action::Teardown, Action::Addresses(vec![])]);
        assert_eq!(p.phase(), Phase::Idle);
    }

    #[test]
    fn failures_and_timeouts() {
        let t0 = Instant::now();
        // No capability at all: fail at once (bulk then uses relay / bt).
        let mut p = P2p::new(47820, false, t0);
        p.step(Input::Need, t0);
        assert!(p.step(Input::Caps(Caps::default()), t0).is_empty());
        assert!(p.failed(t0));
        // Disabled: never tries.
        let mut p = P2p::new(47820, true, t0);
        assert!(p.step(Input::Need, t0).is_empty());
        assert!(p.failed(t0));
        // Joining fails: tell the phone, clean up.
        let mut p = P2p::new(47820, false, t0);
        p.step(Input::Need, t0);
        p.step(
            Input::Caps(Caps {
                go: false,
                join: true,
            }),
            t0,
        );
        p.step(
            Input::PeerOffer(P2pOffer {
                mode: "hotspot".into(),
                ssid: "x".into(),
                passphrase: "y".into(),
                freq: None,
                host: None,
                port: None,
            }),
            t0,
        );
        let a = p.step(Input::Joined(Err("no free Wi-Fi interface".into())), t0);
        assert_eq!(sends(&a), vec!["link.p2p.result"]);
        assert!(a.contains(&Action::Teardown));
        assert!(p.failed(t0));
        // The phone never dials the offered group: close it after the setup timeout.
        let mut p = P2p::new(47820, false, t0);
        p.step(Input::Need, t0);
        p.step(
            Input::Caps(Caps {
                go: true,
                join: false,
            }),
            t0,
        );
        p.step(Input::Started(Ok(group())), t0);
        assert!(p.step(Input::Tick, t0 + Duration::from_secs(10)).is_empty());
        let a = p.step(Input::Tick, t0 + SETUP_TIMEOUT + Duration::from_secs(1));
        assert_eq!(sends(&a), vec!["link.p2p.close"]);
        assert!(a.contains(&Action::Teardown));
        assert!(p.failed(t0 + SETUP_TIMEOUT + Duration::from_secs(1)));
        // A group that comes up after the timeout is removed again.
        let mut p = P2p::new(47820, false, t0);
        p.step(Input::Need, t0);
        p.step(
            Input::Caps(Caps {
                go: true,
                join: false,
            }),
            t0,
        );
        p.step(Input::Tick, t0 + SETUP_TIMEOUT + Duration::from_secs(1));
        assert_eq!(
            p.step(Input::Started(Ok(group())), t0),
            vec![Action::Teardown]
        );
    }
}
