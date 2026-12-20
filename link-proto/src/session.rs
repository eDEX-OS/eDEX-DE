//! The session layer (PROTOCOL.md §5) as pure state, without I/O: sequence numbers, acks, the
//! outbox, duplicate/gap handling, and resume or reset on `hello`. The daemon and the fake phone
//! wrap it with links and persistence ([`Session::snapshot`] / [`Session::restore`]).

use std::collections::VecDeque;

use serde::{Deserialize, Serialize};

use crate::{Envelope, Hello, Message, SessionReset};

/// What the session decided about an incoming envelope.
#[derive(Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // one per frame, never stored
pub enum Incoming {
    /// A new reliable message (process it), or an unsequenced one (control).
    Deliver(Message),
    /// Already processed (a replay after a link switch): ignore.
    Duplicate,
    /// Arrived after a gap: dropped; the peer replays it in order.
    Gap,
}

/// Persistable session state.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub id: String,
    pub next_seq: u64,
    pub last_rx: u64,
    /// Unacknowledged reliable frames: (seq, envelope JSON).
    pub outbox: Vec<(u64, String)>,
}

#[derive(Debug, Clone)]
pub struct Session {
    id: String,
    next_seq: u64,
    last_rx: u64,
    /// Highest seq the peer acknowledged.
    peer_acked: u64,
    outbox: VecDeque<(u64, String)>,
    /// An ack is owed to the peer (send `ack` within 200 ms if nothing else goes out).
    ack_owed: bool,
}

impl Session {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            next_seq: 1,
            last_rx: 0,
            peer_acked: 0,
            outbox: VecDeque::new(),
            ack_owed: false,
        }
    }

    pub fn id(&self) -> &str {
        &self.id
    }

    pub fn last_rx(&self) -> u64 {
        self.last_rx
    }

    pub fn ack_owed(&self) -> bool {
        self.ack_owed
    }

    /// Unacknowledged reliable frames.
    pub fn pending(&self) -> usize {
        self.outbox.len()
    }

    /// Wrap an outgoing message: reliable ones get the next seq and go into the outbox. Every
    /// frame carries the current ack.
    pub fn send(&mut self, msg: Message) -> Envelope {
        self.ack_owed = false;
        if msg.is_reliable() {
            let seq = self.next_seq;
            self.next_seq += 1;
            let env = Envelope::new(seq, Some(self.last_rx), msg);
            self.outbox.push_back((seq, env.to_json()));
            env
        } else {
            Envelope::new(0, Some(self.last_rx), msg)
        }
    }

    /// Handle an incoming envelope: apply its ack, then decide on its contents.
    pub fn receive(&mut self, env: Envelope) -> Incoming {
        if let Some(ack) = env.ack {
            self.apply_ack(ack);
        }
        if env.seq == 0 {
            return Incoming::Deliver(env.msg);
        }
        if env.seq <= self.last_rx {
            self.ack_owed = true; // re-ack so the peer can drop it
            return Incoming::Duplicate;
        }
        if env.seq > self.last_rx + 1 {
            return Incoming::Gap;
        }
        self.last_rx = env.seq;
        self.ack_owed = true;
        Incoming::Deliver(env.msg)
    }

    fn apply_ack(&mut self, ack: u64) {
        if ack > self.peer_acked {
            self.peer_acked = ack;
        }
        while self
            .outbox
            .front()
            .is_some_and(|(s, _)| *s <= self.peer_acked)
        {
            self.outbox.pop_front();
        }
    }

    /// The outbox frames the peer hasn't seen (after its `hello` said `last_rx`), as JSON with
    /// the current ack patched in, in order.
    pub fn replay(&mut self, peer_last_rx: u64) -> Vec<String> {
        self.apply_ack(peer_last_rx);
        self.ack_owed = false;
        self.outbox
            .iter()
            .map(|(_, json)| {
                let mut e = Envelope::parse(json).expect("outbox holds valid envelopes");
                e.ack = Some(self.last_rx);
                e.to_json()
            })
            .collect()
    }

    /// The fields of our `hello`.
    pub fn hello(&self, base: Hello) -> Hello {
        Hello {
            session: self.id.clone(),
            last_rx: self.last_rx,
            ..base
        }
    }

    /// After both `hello`s: `Resume(frames)` to send (same session), or the laptop's
    /// `session.reset` to send when the ids differ (`new_id` is used then). The phone just waits
    /// for `session.reset` when the ids differ ([`Session::reset`]).
    pub fn on_peer_hello(&mut self, peer: &Hello, i_am_laptop: bool, new_id: &str) -> HelloOutcome {
        if peer.session == self.id {
            HelloOutcome::Resume(self.replay(peer.last_rx))
        } else if i_am_laptop {
            self.reset(new_id);
            HelloOutcome::Reset(self.send(Message::SessionReset(SessionReset {
                session: new_id.to_string(),
            })))
        } else {
            HelloOutcome::AwaitReset
        }
    }

    /// Start a new session: seq and last_rx back to 0, outbox dropped (feature ids keep replays
    /// after a reset idempotent).
    pub fn reset(&mut self, new_id: &str) {
        *self = Session::new(new_id);
    }

    pub fn snapshot(&self) -> Snapshot {
        Snapshot {
            id: self.id.clone(),
            next_seq: self.next_seq,
            last_rx: self.last_rx,
            outbox: self.outbox.iter().cloned().collect(),
        }
    }

    pub fn restore(s: Snapshot) -> Self {
        let peer_acked = s.outbox.first().map_or(s.next_seq - 1, |(seq, _)| seq - 1);
        Self {
            id: s.id,
            next_seq: s.next_seq,
            last_rx: s.last_rx,
            peer_acked,
            outbox: s.outbox.into(),
            ack_owed: false,
        }
    }
}

#[derive(Debug, PartialEq)]
#[allow(clippy::large_enum_variant)] // returned once per hello
pub enum HelloOutcome {
    Resume(Vec<String>),
    Reset(Envelope),
    AwaitReset,
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Clip, Ping};

    fn clip(n: i64) -> Message {
        Message::ClipSet(Clip {
            text: format!("c{n}"),
            time: n,
        })
    }

    fn hello(s: &Session) -> Hello {
        s.hello(Hello {
            proto: 1,
            min_proto: 1,
            device_id: "d".into(),
            name: "n".into(),
            kind: "laptop".into(),
            app: String::new(),
            link: "lan".into(),
            session: String::new(),
            last_rx: 0,
            features: vec![],
        })
    }

    /// Two sessions over a lossy pipe: whatever is dropped is replayed after the next hello, and
    /// nothing is delivered twice or out of order.
    #[test]
    fn lossy_link_switches_lose_and_duplicate_nothing() {
        let mut a = Session::new("s1");
        let mut b = Session::new("s1");
        let mut got = Vec::new();
        let mut rng = 0x2545F4914F6CDD1Du64;
        let mut next = || {
            rng ^= rng << 13;
            rng ^= rng >> 7;
            rng ^= rng << 17;
            rng
        };
        for round in 0..50 {
            // A burst of messages; some frames are lost on the way.
            for i in 0..10 {
                let env = a.send(clip(round * 10 + i));
                if next() % 3 != 0 {
                    if let Incoming::Deliver(Message::ClipSet(c)) =
                        b.receive(Envelope::parse(&env.to_json()).unwrap())
                    {
                        got.push(c.time);
                    }
                }
            }
            // b's ack back, sometimes lost too.
            if next() % 2 == 0 {
                let ack = b.send(Message::Ack(Default::default()));
                a.receive(ack);
            }
            // The link drops; a new one comes up: hellos, then a replays.
            let hb = hello(&b);
            match a.on_peer_hello(&hb, true, "unused") {
                HelloOutcome::Resume(frames) => {
                    for f in frames {
                        if let Incoming::Deliver(Message::ClipSet(c)) =
                            b.receive(Envelope::parse(&f).unwrap())
                        {
                            got.push(c.time);
                        }
                    }
                }
                o => panic!("{o:?}"),
            }
            let ack = b.send(Message::Ping(Ping { n: 0 }));
            a.receive(ack);
        }
        assert_eq!(got, (0..500).collect::<Vec<_>>());
        assert_eq!(a.pending(), 0);
    }

    #[test]
    fn duplicates_and_gaps() {
        let mut a = Session::new("s");
        let mut b = Session::new("s");
        let e1 = a.send(clip(1));
        let e2 = a.send(clip(2));
        let e3 = a.send(clip(3));
        assert!(matches!(b.receive(e1.clone()), Incoming::Deliver(_)));
        assert_eq!(b.receive(e1), Incoming::Duplicate);
        assert_eq!(b.receive(e3), Incoming::Gap);
        assert!(matches!(b.receive(e2), Incoming::Deliver(_)));
        assert_eq!(b.last_rx(), 2);
        assert!(b.ack_owed());
    }

    #[test]
    fn different_sessions_reset_from_the_laptop() {
        let mut laptop = Session::new("old");
        laptop.send(clip(1));
        let mut phone = Session::new("other");
        let out = laptop.on_peer_hello(&hello(&phone), true, "new");
        let HelloOutcome::Reset(env) = out else {
            panic!()
        };
        assert_eq!(laptop.id(), "new");
        assert_eq!(
            laptop.pending(),
            0,
            "the old outbox is dropped; session.reset is unsequenced"
        );
        assert_eq!(
            phone.on_peer_hello(&hello(&laptop), false, "x"),
            HelloOutcome::AwaitReset
        );
        // The phone adopts the new id when session.reset arrives.
        if let Message::SessionReset(r) = &env.msg {
            phone.reset(&r.session);
        }
        assert!(matches!(phone.receive(env), Incoming::Deliver(_)));
        assert_eq!(phone.id(), "new");
    }

    #[test]
    fn snapshot_round_trip_keeps_the_outbox() {
        let mut a = Session::new("s");
        a.send(clip(1));
        a.send(clip(2));
        a.receive(Envelope::new(0, Some(1), Message::Ack(Default::default())));
        let r = Session::restore(a.snapshot());
        assert_eq!(r.pending(), 1);
        assert_eq!(r.snapshot(), a.snapshot());
    }
}
