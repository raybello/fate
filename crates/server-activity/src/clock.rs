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

/// What one tick cost.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TickCost {
    /// Time from start to end.
    pub wall: Duration,
    /// CPU time of the simulation thread, without the time other processes
    /// took the core for. The same as `wall` where the system cannot say.
    pub cpu: Duration,
    /// Vehicles running extra solver iterations after a hard contact.
    pub boosted: u32,
}

impl From<Duration> for TickCost {
    /// A tick that had the core to itself.
    fn from(d: Duration) -> Self {
        Self {
            wall: d,
            cpu: d,
            boosted: 0,
        }
    }
}

/// Times a tick on the calling thread.
pub struct TickTimer {
    wall: Instant,
    cpu: Option<Duration>,
}

impl TickTimer {
    /// Starts now.
    pub fn start() -> Self {
        Self {
            wall: Instant::now(),
            cpu: thread_cpu(),
        }
    }

    /// The cost so far.
    pub fn stop(self) -> TickCost {
        let wall = self.wall.elapsed();
        let cpu = thread_cpu()
            .zip(self.cpu)
            .map_or(wall, |(now, then)| now.saturating_sub(then));
        TickCost {
            wall,
            cpu,
            boosted: 0,
        }
    }
}

/// CPU time the calling thread has used.
fn thread_cpu() -> Option<Duration> {
    #[cfg(unix)]
    {
        let t = rustix::time::clock_gettime(rustix::time::ClockId::ThreadCPUTime);
        Duration::try_from(t).ok()
    }
    #[cfg(not(unix))]
    None
}

/// How long ticks took: a histogram of 0.1 ms buckets, so a long match needs
/// no more memory than a short one.
#[derive(Clone, Debug)]
pub struct TickTimes {
    buckets: Vec<u32>,
    count: u64,
    total: Duration,
    max: Duration,
    over: u64,
    cpu: Duration,
    /// Every tick in order, when asked for.
    log: Option<Vec<TickCost>>,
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
            cpu: Duration::ZERO,
            log: None,
        }
    }
}

impl TickTimes {
    /// Adds one tick.
    pub fn record(&mut self, cost: TickCost) {
        let d = cost.wall;
        let i = usize::try_from(d.as_micros() / BUCKET_US).unwrap_or(usize::MAX);
        self.buckets[i.min(BUCKETS - 1)] += 1;
        self.count += 1;
        if let Some(log) = &mut self.log {
            log.push(cost);
        }
        self.cpu += cost.cpu;
        self.total += d;
        self.max = self.max.max(d);
        if d > TICK {
            self.over += 1;
        }
    }

    /// Adds another run's ticks, as if they had been recorded here (a soak's
    /// matches, one after another). The other's log is not kept.
    pub fn merge(&mut self, other: &TickTimes) {
        for (a, b) in self.buckets.iter_mut().zip(&other.buckets) {
            *a += b;
        }
        self.count += other.count;
        self.total += other.total;
        self.max = self.max.max(other.max);
        self.over += other.over;
        self.cpu += other.cpu;
    }

    /// Keeps every tick's cost from here on, for [`Self::log`].
    pub fn keep_log(&mut self) {
        self.log = Some(Vec::new());
    }

    /// The kept costs, in tick order.
    pub fn log(&self) -> &[TickCost] {
        self.log.as_deref().unwrap_or_default()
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
        100.0 * self.cpu.as_secs_f64() / (self.count as f64 * TICK.as_secs_f64())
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
        server.poll_tick(link);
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
            t.record(Duration::from_micros(4_050).into());
        }
        t.record(Duration::from_millis(20).into());
        assert_eq!(t.count(), 100);
        assert_eq!(t.over_budget(), 1);
        assert!((t.percentile_ms(50.0) - 4.1).abs() < 1e-9);
        assert!((t.percentile_ms(99.0) - 4.1).abs() < 1e-9);
        assert!((t.percentile_ms(100.0) - 20.0).abs() < 1e-9);
        // 420.95 ms of work in 1666.67 ms.
        assert!((t.core_pct() - 25.257).abs() < 0.01, "{}", t.core_pct());
    }

    #[test]
    fn merged_runs_count_as_one() {
        let mut runs = [TickTimes::default(), TickTimes::default()];
        let mut both = TickTimes::default();
        for i in 0..50u64 {
            let d = Duration::from_micros(1_000 + 400 * i);
            runs[(i % 2) as usize].record(d.into());
            both.record(d.into());
        }
        let [mut a, mut b] = runs;
        b.record(Duration::from_millis(30).into());
        both.record(Duration::from_millis(30).into());
        a.merge(&b);
        assert_eq!(a.count(), both.count());
        assert_eq!(a.over_budget(), both.over_budget());
        assert_eq!(a.max_ms(), both.max_ms());
        assert_eq!(a.percentile_ms(99.0), both.percentile_ms(99.0));
        assert!((a.core_pct() - both.core_pct()).abs() < 1e-9);
    }

    #[test]
    fn a_very_slow_tick_lands_in_the_last_bucket() {
        let mut t = TickTimes::default();
        t.record(Duration::from_secs(2).into());
        assert!((t.percentile_ms(99.0) - 100.1).abs() < 1e-6);
        assert!((t.max_ms() - 2000.0).abs() < 1e-6);
    }
}
