//! Real-time pacing and tick timing.

use std::time::{Duration, Instant};

use fate_core::TICK_HZ;

use crate::link::Link;
use crate::server::ActivityServer;

/// One tick, 1/60 s.
pub const TICK: Duration = Duration::from_nanos(1_000_000_000 / TICK_HZ as u64);
/// Ticks the server may fall behind before it gives them up. Catching up on
/// more would overload it further.
pub const MAX_BEHIND: u32 = 5;

/// How long ticks took: a histogram of 0.1 ms buckets, so a long match needs
/// no more memory than a short one.
#[derive(Clone, Debug)]
pub struct TickTimes {
    buckets: Vec<u32>,
    count: u64,
    total: Duration,
    max: Duration,
    over: u64,
}

const BUCKET_US: u128 = 100;
/// The last bucket holds everything from 100 ms up.
const BUCKETS: usize = 1001;

impl Default for TickTimes {
    fn default() -> Self {
        Self {
            buckets: vec![0; BUCKETS],
            count: 0,
            total: Duration::ZERO,
            max: Duration::ZERO,
            over: 0,
        }
    }
}

impl TickTimes {
    /// Adds one tick.
    pub fn record(&mut self, d: Duration) {
        let i = usize::try_from(d.as_micros() / BUCKET_US).unwrap_or(usize::MAX);
        self.buckets[i.min(BUCKETS - 1)] += 1;
        self.count += 1;
        self.total += d;
        self.max = self.max.max(d);
        if d > TICK {
            self.over += 1;
        }
    }

    /// Ticks recorded.
    pub fn count(&self) -> u64 {
        self.count
    }

    /// Time spent in ticks, s.
    pub fn total_s(&self) -> f64 {
        self.total.as_secs_f64()
    }

    /// Ticks in the buckets below `ms`.
    pub fn count_within_ms(&self, ms: f64) -> u64 {
        let n = ((ms * 10.0).round() as usize).min(BUCKETS - 1);
        self.buckets[..n].iter().map(|n| u64::from(*n)).sum()
    }

    /// Ticks that took longer than 1/60 s.
    pub fn over_budget(&self) -> u64 {
        self.over
    }

    /// The slowest tick, ms.
    pub fn max_ms(&self) -> f64 {
        self.max.as_secs_f64() * 1e3
    }

    /// The upper edge of the bucket holding percentile `p` (0 to 100), ms,
    /// and never more than the slowest tick.
    pub fn percentile_ms(&self, p: f64) -> f64 {
        let rank = ((p / 100.0) * self.count as f64).ceil().max(1.0) as u64;
        let mut seen = 0;
        for (i, n) in self.buckets.iter().enumerate() {
            seen += u64::from(*n);
            if seen >= rank {
                return ((i + 1) as f64 * 0.1).min(self.max_ms());
            }
        }
        self.max_ms()
    }

    /// Simulation-thread time as a share of one core at 60 Hz, %.
    pub fn core_pct(&self) -> f64 {
        if self.count == 0 {
            return 0.0;
        }
        100.0 * self.total.as_secs_f64() / (self.count as f64 * TICK.as_secs_f64())
    }
}

/// Runs up to `ticks` ticks at 60 Hz on the calling thread, or until the match
/// closes, and returns how many
/// ticks of real time it gave up on because it fell more than [`MAX_BEHIND`]
/// behind.
pub fn run_realtime(server: &mut ActivityServer, link: &mut impl Link, ticks: u32) -> u32 {
    let mut due = Instant::now();
    let mut dropped = 0;
    for _ in 0..ticks {
        if server.closed() {
            break;
        }
        let now = Instant::now();
        if now < due {
            std::thread::sleep(due - now);
        } else if now - due > TICK * MAX_BEHIND {
            let behind = ((now - due).as_nanos() / TICK.as_nanos()) as u32;
            dropped += behind;
            due += TICK * behind;
        }
        server.tick(link);
        due += TICK;
    }
    dropped
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentiles_and_core_share_come_from_the_histogram() {
        let mut t = TickTimes::default();
        for _ in 0..99 {
            t.record(Duration::from_micros(4_050));
        }
        t.record(Duration::from_millis(20));
        assert_eq!(t.count(), 100);
        assert_eq!(t.over_budget(), 1);
        assert!((t.percentile_ms(50.0) - 4.1).abs() < 1e-9);
        assert!((t.percentile_ms(99.0) - 4.1).abs() < 1e-9);
        assert!((t.percentile_ms(100.0) - 20.0).abs() < 1e-9);
        // 420.95 ms of work in 1666.67 ms.
        assert!((t.core_pct() - 25.257).abs() < 0.01, "{}", t.core_pct());
    }

    #[test]
    fn a_very_slow_tick_lands_in_the_last_bucket() {
        let mut t = TickTimes::default();
        t.record(Duration::from_secs(2));
        assert!((t.percentile_ms(99.0) - 100.1).abs() < 1e-6);
        assert!((t.max_ms() - 2000.0).abs() < 1e-6);
    }
}
