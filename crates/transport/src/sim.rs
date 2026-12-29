//! An in-process link (spec 07b §2): both ends share a clock and a pair of
//! [`SimLink`]s, so a test or the headless runner can run a client and a
//! server over latency, jitter and loss without sockets. Reliable events
//! take the link's latency but are never lost or reordered.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::rc::Rc;

use fate_net::events::Event;
use fate_net::sim_link::{LinkConfig, SimLink};

use crate::stats::{LinkStats, StatsTracker, TransportKind};
use crate::{Incoming, Transport};

struct Dir {
    link: SimLink,
    events: VecDeque<(u64, Event)>,
}

struct Shared {
    now_us: u64,
    /// `[0]` carries a → b, `[1]` b → a.
    dirs: [Dir; 2],
    latency_us: u64,
}

/// One end of a simulated pair.
pub struct SimTransport {
    shared: Rc<RefCell<Shared>>,
    side: usize,
    stats: RefCell<StatsTracker>,
}

/// The shared clock of a pair.
#[derive(Clone)]
pub struct SimClock(Rc<RefCell<Shared>>);

impl SimClock {
    /// Moves time to `now_us`.
    pub fn set(&self, now_us: u64) {
        self.0.borrow_mut().now_us = now_us;
    }

    /// The time, µs.
    pub fn now(&self) -> u64 {
        self.0.borrow().now_us
    }
}

/// A connected pair over `cfg` (both directions), seeded.
pub fn pair(cfg: LinkConfig, seed: u64) -> (SimTransport, SimTransport, SimClock) {
    let shared = Rc::new(RefCell::new(Shared {
        now_us: 0,
        dirs: [
            Dir {
                link: SimLink::new(cfg, seed),
                events: VecDeque::new(),
            },
            Dir {
                link: SimLink::new(cfg, seed ^ 0x5eed),
                events: VecDeque::new(),
            },
        ],
        latency_us: cfg.latency_us,
    }));
    let end = |side| SimTransport {
        shared: shared.clone(),
        side,
        stats: RefCell::new(StatsTracker::new(TransportKind::Sim)),
    };
    let (a, b) = (end(0), end(1));
    {
        let rtt = 2.0 * cfg.latency_us as f32 / 1000.0;
        a.stats.borrow_mut().set_rtt_ms(rtt);
        b.stats.borrow_mut().set_rtt_ms(rtt);
    }
    (a, b, SimClock(shared))
}

impl Transport for SimTransport {
    fn send_datagram(&self, bytes: &[u8]) {
        let mut s = self.shared.borrow_mut();
        let now = s.now_us;
        s.dirs[self.side].link.send(now, bytes);
        self.stats.borrow_mut().on_send(bytes.len());
    }

    fn send_reliable(&self, e: &Event) {
        let mut s = self.shared.borrow_mut();
        let at = s.now_us + s.latency_us;
        s.dirs[self.side].events.push_back((at, e.clone()));
        let mut st = self.stats.borrow_mut();
        st.stats.events_out += 1;
    }

    fn poll(&mut self) -> Vec<Incoming> {
        let mut out = Vec::new();
        let mut s = self.shared.borrow_mut();
        let now = s.now_us;
        let dir = &mut s.dirs[1 - self.side];
        let mut st = self.stats.borrow_mut();
        while let Some(b) = dir.link.poll(now) {
            st.on_datagram(&b, now);
            out.push(Incoming::Datagram(b));
        }
        while dir.events.front().is_some_and(|(at, _)| *at <= now) {
            let (_, e) = dir.events.pop_front().expect("front exists");
            st.stats.events_in += 1;
            out.push(Incoming::Event(e));
        }
        out
    }

    fn stats(&self) -> LinkStats {
        self.stats.borrow().stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_net::NetId;

    #[test]
    fn a_pair_delivers_after_the_latency() {
        let (a, mut b, clock) = pair(
            LinkConfig {
                latency_us: 50_000,
                ..LinkConfig::IDEAL
            },
            1,
        );
        a.send_datagram(&[1, 2, 3]);
        a.send_reliable(&Event::Despawn { id: NetId(4) });
        clock.set(49_999);
        assert!(b.poll().is_empty());
        clock.set(50_000);
        let got = b.poll();
        assert_eq!(got.len(), 2);
        assert_eq!(got[0], Incoming::Datagram(vec![1, 2, 3]));
        assert_eq!(b.stats().events_in, 1);
        assert_eq!(a.stats().datagrams_out, 1);
        assert_eq!(a.stats().rtt_ms, 100.0);
    }
}
