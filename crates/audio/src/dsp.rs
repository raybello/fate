//! Small DSP pieces: a deterministic noise source, one-pole filters, a
//! state-variable band-pass and a phase oscillator. Everything is `f32`
//! and allocation-free, so it can run in an audio callback.

use core::f32::consts::TAU;

/// White noise in [−1, 1] from a xorshift32 generator.
#[derive(Copy, Clone, Debug)]
pub struct Noise(u32);

impl Noise {
    /// A generator with a non-zero seed.
    pub fn new(seed: u32) -> Self {
        Self(seed.max(1))
    }

    /// The next sample.
    #[inline]
    pub fn sample(&mut self) -> f32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        // The top 24 bits as [0, 1), scaled to [−1, 1).
        (x >> 8) as f32 * (2.0 / 16_777_216.0) - 1.0
    }
}

/// A one-pole low-pass filter.
#[derive(Copy, Clone, Debug, Default)]
pub struct OnePole {
    y: f32,
}

impl OnePole {
    /// Filters `x` with cutoff `hz` at sample rate `sr`.
    #[inline]
    pub fn lowpass(&mut self, x: f32, hz: f32, sr: f32) -> f32 {
        // 1 − e^(−w) ≈ w / (1 + w): close enough for a one-pole, and cheap
        // enough to run per sample in the callback.
        let w = TAU * hz.max(1.0) / sr;
        let a = w / (1.0 + w);
        self.y += a * (x - self.y);
        self.y
    }

    /// The matching high-pass: `x` minus its low-pass.
    #[inline]
    pub fn highpass(&mut self, x: f32, hz: f32, sr: f32) -> f32 {
        x - self.lowpass(x, hz, sr)
    }
}

/// A Chamberlin state-variable filter, used as a band-pass.
#[derive(Copy, Clone, Debug, Default)]
pub struct Svf {
    low: f32,
    band: f32,
}

impl Svf {
    /// Band-pass `x` around `hz` with quality `q` (higher is narrower).
    #[inline]
    pub fn bandpass(&mut self, x: f32, hz: f32, q: f32, sr: f32) -> f32 {
        let w = core::f32::consts::PI * (hz / sr).min(0.24);
        let f = (2.0 * (w - w * w * w / 6.0)).min(1.2);
        let damp = 1.0 / q.max(0.5);
        let high = x - self.low - damp * self.band;
        self.band += f * high;
        self.low += f * self.band;
        self.band
    }
}

/// A phase accumulator in [0, 1).
#[derive(Copy, Clone, Debug, Default)]
pub struct Phase(pub f32);

impl Phase {
    /// Advances by `hz` at sample rate `sr` and returns the new phase.
    #[inline]
    pub fn step(&mut self, hz: f32, sr: f32) -> f32 {
        self.0 += hz / sr;
        self.0 -= self.0.floor();
        self.0
    }
}

/// `sin(2π p)` for a phase `p` in [0, 1), from a polynomial (error under
/// 0.001), much cheaper than `sinf` per sample.
#[inline]
pub fn sine(p: f32) -> f32 {
    // Fold to [−0.5, 0.5), then a parabola with one refinement step.
    let x = p - (p + 0.5).floor();
    let y = 8.0 * x - 16.0 * x * x.abs();
    0.225 * (y * y.abs() - y) + y
}

/// `e^x` for x ≤ 0, as (1 + x/1024)^1024: within 1.5 % down to x = −5,
/// and it only ever decays, which is all envelopes need.
#[inline]
pub fn fast_exp(x: f32) -> f32 {
    let mut y = (1.0 + x.max(-40.0) / 1024.0).max(0.0);
    for _ in 0..10 {
        y *= y;
    }
    y
}

/// Hermite smoothstep of `x` between `a` and `b`.
#[inline]
pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_bounded_and_centred() {
        let mut n = Noise::new(7);
        let mut sum = 0.0f64;
        for _ in 0..100_000 {
            let x = n.sample();
            assert!((-1.0..=1.0).contains(&x));
            sum += f64::from(x);
        }
        assert!((sum / 100_000.0).abs() < 0.02);
    }

    #[test]
    fn fast_sine_and_exp_are_close() {
        for i in 0..1000 {
            let p = i as f32 / 1000.0;
            assert!((sine(p) - libm::sinf(TAU * p)).abs() < 2e-3, "{p}");
        }
        for i in 0..100 {
            let x = -(i as f32) / 20.0;
            let e = libm::expf(x);
            assert!((fast_exp(x) - e).abs() < 0.015 * e + 1e-3, "{x}");
        }
    }

    #[test]
    fn lowpass_passes_dc_and_cuts_highs() {
        let mut f = OnePole::default();
        let mut y = 0.0;
        for _ in 0..48_000 {
            y = f.lowpass(1.0, 100.0, 48_000.0);
        }
        assert!((y - 1.0).abs() < 1e-3);
        // A 10 kHz sine through a 200 Hz low-pass comes out much quieter.
        let (mut f, mut p, mut peak) = (OnePole::default(), Phase::default(), 0.0f32);
        for i in 0..48_000 {
            let y = f.lowpass(sine(p.step(10_000.0, 48_000.0)), 200.0, 48_000.0);
            if i > 1000 {
                peak = peak.max(y.abs());
            }
        }
        assert!(peak < 0.05, "{peak}");
    }
}
