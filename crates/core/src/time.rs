//! Fixed-rate simulation time: [`Tick`], the step constants and the
//! [`FixedStep`] accumulator.

use bevy_ecs::resource::Resource;
use serde::{Deserialize, Serialize};

/// Simulation rate in ticks per second.
pub const TICK_HZ: u32 = 60;
/// Length of one tick in seconds, as used by gameplay and physics code.
pub const DT: f32 = 1.0 / 60.0;
/// Length of one tick in seconds, in f64. The accumulator uses this so that
/// whole multiples of a tick (for example a 1/30 s frame) are counted exactly.
pub const DT_F64: f64 = 1.0 / 60.0;
/// Default cap on ticks run per frame (tunable). Time beyond the cap is
/// dropped so a slow frame cannot snowball ("spiral of death").
pub const MAX_STEPS_PER_FRAME: u32 = 5;

/// Slack when comparing accumulated time with [`DT_F64`], so float rounding
/// in sums of frame times never loses a tick.
const EPS: f64 = 1e-9;

/// A simulation tick counter. At 60 Hz a `u32` wraps after about 2.2 years,
/// which is acceptable; [`Tick::next`] wraps instead of panicking.
#[derive(
    Copy,
    Clone,
    Eq,
    PartialEq,
    Ord,
    PartialOrd,
    Hash,
    Debug,
    Default,
    Serialize,
    Deserialize,
    Resource,
)]
pub struct Tick(pub u32);

impl Tick {
    /// The following tick, wrapping at `u32::MAX`.
    #[must_use]
    pub fn next(self) -> Tick {
        Tick(self.0.wrapping_add(1))
    }

    /// Simulated time at the start of this tick, in seconds.
    pub fn seconds(self) -> f64 {
        f64::from(self.0) / f64::from(TICK_HZ)
    }
}

/// Fixed-step accumulator: turns variable frame times into a whole number of
/// fixed ticks plus an interpolation fraction.
#[derive(Clone, Debug)]
pub struct FixedStep {
    acc: f64,
    max_steps_per_frame: u32,
    tick: Tick,
}

impl Default for FixedStep {
    fn default() -> Self {
        Self::new()
    }
}

impl FixedStep {
    /// A new accumulator at tick 0 with [`MAX_STEPS_PER_FRAME`].
    pub fn new() -> Self {
        Self::with_max_steps(MAX_STEPS_PER_FRAME)
    }

    /// A new accumulator with a custom per-frame cap (at least 1).
    pub fn with_max_steps(max_steps_per_frame: u32) -> Self {
        Self {
            acc: 0.0,
            max_steps_per_frame: max_steps_per_frame.max(1),
            tick: Tick(0),
        }
    }

    /// Feeds real frame time (seconds) and returns how many sim ticks to run
    /// now. The count is clamped to the per-frame cap; excess whole ticks are
    /// dropped, keeping only the fractional remainder for interpolation.
    /// Negative, NaN or infinite frame times count as zero.
    pub fn advance(&mut self, frame_dt: f64) -> u32 {
        let frame_dt = if frame_dt.is_finite() && frame_dt > 0.0 {
            frame_dt
        } else {
            0.0
        };
        self.acc += frame_dt;
        let whole = ((self.acc + EPS) / DT_F64).floor();
        let steps = if whole >= f64::from(self.max_steps_per_frame) {
            // Drop the excess, keep the fraction so alpha stays meaningful.
            self.acc = (self.acc + EPS).rem_euclid(DT_F64);
            self.max_steps_per_frame
        } else {
            // `whole` is a small non-negative integer here.
            let n = whole as u32;
            self.acc -= f64::from(n) * DT_F64;
            n
        };
        self.acc = self.acc.max(0.0);
        for _ in 0..steps {
            self.tick = self.tick.next();
        }
        steps
    }

    /// Interpolation fraction between the previous and current sim state:
    /// `acc / DT`, always in `[0, 1)`.
    pub fn alpha(&self) -> f32 {
        const BELOW_ONE: f32 = 1.0 - f32::EPSILON / 2.0;
        ((self.acc / DT_F64) as f32).clamp(0.0, BELOW_ONE)
    }

    /// Ticks issued by [`FixedStep::advance`] so far.
    pub fn tick(&self) -> Tick {
        self.tick
    }

    /// The per-frame tick cap.
    pub fn max_steps_per_frame(&self) -> u32 {
        self.max_steps_per_frame
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn advance_a_thirtieth_returns_two() {
        let mut s = FixedStep::new();
        assert_eq!(s.advance(1.0 / 30.0), 2);
        assert_eq!(s.tick(), Tick(2));
    }

    #[test]
    fn advance_one_second_is_clamped_to_five() {
        let mut s = FixedStep::new();
        assert_eq!(s.advance(1.0), MAX_STEPS_PER_FRAME);
        assert_eq!(MAX_STEPS_PER_FRAME, 5);
        // The excess was dropped, not carried into the next frame.
        assert_eq!(s.advance(0.0), 0);
    }

    #[test]
    fn small_frames_accumulate_into_ticks() {
        let mut s = FixedStep::new();
        let total: u32 = (0..240).map(|_| s.advance(1.0 / 240.0)).sum();
        assert_eq!(total, 60, "240 frames at 240 Hz are one second");
    }

    #[test]
    fn variable_frames_conserve_time() {
        let mut s = FixedStep::with_max_steps(u32::MAX);
        let frames = [0.007, 0.021, 0.0165, 0.033, 0.0001, 0.05, 0.0124];
        let ticks: u32 = frames.iter().map(|&f| s.advance(f)).sum();
        let elapsed: f64 = frames.iter().sum();
        let simulated = f64::from(ticks) * DT_F64 + f64::from(s.alpha()) * DT_F64;
        assert!(
            (simulated - elapsed).abs() < 1e-6,
            "{simulated} vs {elapsed}"
        );
    }

    #[test]
    fn alpha_stays_in_unit_interval() {
        let mut s = FixedStep::new();
        let mut x = 0.0011_f64;
        for _ in 0..10_000 {
            s.advance(x);
            let a = s.alpha();
            assert!((0.0..1.0).contains(&a), "alpha {a} out of range");
            x = (x * 1.618).rem_euclid(0.05);
        }
    }

    #[test]
    fn bad_frame_times_are_ignored() {
        let mut s = FixedStep::new();
        for dt in [-1.0, f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            assert_eq!(s.advance(dt), 0);
        }
        assert_eq!(s.alpha(), 0.0);
    }

    #[test]
    fn tick_wraps_and_converts_to_seconds() {
        assert_eq!(Tick(u32::MAX).next(), Tick(0));
        assert_eq!(Tick(90).seconds(), 1.5);
    }
}
