//! A simulated network link (spec 07b §2): latency, jitter, loss and the
//! reordering jitter causes, seeded so a test run is the same every time.
//! Used by tests and the headless runner; CI's standard link is
//! [`LinkConfig::CI`], 100 ms ± 20 ms with 2 % loss.

use std::collections::BinaryHeap;

use fate_core::rng::{self, Rng};
use rand_pcg::Pcg64Mcg;

/// One direction's conditions.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LinkConfig {
    /// One-way latency, µs.
    pub latency_us: u64,
    /// Uniform jitter, ± µs.
    pub jitter_us: u64,
    /// Share of datagrams lost, 0 to 1.
    pub loss: f64,
    /// Share of datagrams delivered twice, 0 to 1.
    pub duplicate: f64,
}

impl LinkConfig {
    /// A perfect link.
    pub const IDEAL: Self = Self {
        latency_us: 0,
        jitter_us: 0,
        loss: 0.0,
        duplicate: 0.0,
    };
    /// The CI link of spec 07b §2: 100 ms ± 20 ms, 2 % loss.
    pub const CI: Self = Self {
        latency_us: 100_000,
        jitter_us: 20_000,
        loss: 0.02,
        duplicate: 0.0,
    };
}

#[derive(PartialEq, Eq)]
struct InFlight {
    at_us: u64,
    order: u64,
    bytes: Vec<u8>,
}

impl Ord for InFlight {
    fn cmp(&self, o: &Self) -> std::cmp::Ordering {
        // Min-heap on (time, send order).
        (o.at_us, o.order).cmp(&(self.at_us, self.order))
    }
}

impl PartialOrd for InFlight {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(o))
    }
}

/// One direction of a simulated link.
pub struct SimLink {
    cfg: LinkConfig,
    rng: Pcg64Mcg,
    queue: BinaryHeap<InFlight>,
    order: u64,
    /// Datagrams sent, lost and delivered so far.
    pub sent: u64,
    /// See [`SimLink::sent`].
    pub lost: u64,
    /// See [`SimLink::sent`].
    pub delivered: u64,
}

impl SimLink {
    /// A link with `cfg`, seeded.
    pub fn new(cfg: LinkConfig, seed: u64) -> Self {
        Self {
            cfg,
            rng: rng::stream(seed, 0x004e_4554),
            queue: BinaryHeap::new(),
            order: 0,
            sent: 0,
            lost: 0,
            delivered: 0,
        }
    }

    fn unit(&mut self) -> f64 {
        (self.rng.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }

    /// Sends a datagram at `now_us`.
    pub fn send(&mut self, now_us: u64, bytes: &[u8]) {
        self.sent += 1;
        if self.unit() < self.cfg.loss {
            self.lost += 1;
            return;
        }
        let copies = if self.unit() < self.cfg.duplicate {
            2
        } else {
            1
        };
        for _ in 0..copies {
            let j = self.cfg.jitter_us as f64 * (2.0 * self.unit() - 1.0);
            let at = (now_us + self.cfg.latency_us).saturating_add_signed(j as i64);
            self.order += 1;
            self.queue.push(InFlight {
                at_us: at,
                order: self.order,
                bytes: bytes.to_vec(),
            });
        }
    }

    /// The next datagram due by `now_us`, if any.
    pub fn poll(&mut self, now_us: u64) -> Option<Vec<u8>> {
        if self.queue.peek().is_some_and(|f| f.at_us <= now_us) {
            self.delivered += 1;
            self.queue.pop().map(|f| f.bytes)
        } else {
            None
        }
    }

    /// Datagrams in flight.
    pub fn in_flight(&self) -> usize {
        self.queue.len()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ci_link_loses_about_two_percent_and_reorders() {
        let mut l = SimLink::new(LinkConfig::CI, 7);
        let mut got = Vec::new();
        for i in 0..10_000u32 {
            let now = u64::from(i) * 16_667;
            l.send(now, &i.to_le_bytes());
            while let Some(b) = l.poll(now) {
                got.push(u32::from_le_bytes(b.try_into().unwrap()));
            }
        }
        let loss = l.lost as f64 / l.sent as f64;
        assert!((0.012..0.028).contains(&loss), "loss {loss}");
        assert!(got.windows(2).any(|w| w[1] < w[0]), "some reordering");
        // The same seed gives the same run.
        let mut again = SimLink::new(LinkConfig::CI, 7);
        for i in 0..10_000u32 {
            again.send(u64::from(i) * 16_667, &i.to_le_bytes());
        }
        assert_eq!(again.lost, l.lost);
    }
}
