//! The synthesised sounds (FATE-39). Every sound is made in code from
//! oscillators and filtered noise, so the game ships no audio files.
//!
//! A [`Sound`] produces mono samples; the mixer pans and attenuates them.
//! Continuous sounds (engine, squeal, roll, wind, the scavenge loop) take
//! new parameters every frame; one-shots end by themselves.

use crate::config::AudioConfig;
use crate::dsp::{Noise, OnePole, Phase, Svf, fast_exp, sine, smoothstep};

/// Road surfaces the roll sound knows.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum Ground {
    /// Asphalt and concrete: a low hum.
    #[default]
    Asphalt,
    /// Dirt and grass: a soft rumble.
    Dirt,
    /// Gravel and rock: crunchy.
    Gravel,
    /// Sand: a hiss.
    Sand,
    /// Mud: a wet, low rumble.
    Mud,
}

/// Impact tiers.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Tier {
    /// A knock.
    Light,
    /// A thump.
    Medium,
    /// A crash with metal.
    Heavy,
}

/// The tier of an impulse, or `None` below the light threshold.
pub fn tier(impulse_ns: f32, c: &AudioConfig) -> Option<Tier> {
    let (l, m, h) = c.impact_tiers_ns;
    if impulse_ns >= h {
        Some(Tier::Heavy)
    } else if impulse_ns >= m {
        Some(Tier::Medium)
    } else if impulse_ns >= l {
        Some(Tier::Light)
    } else {
        None
    }
}

/// Engine loop gains by rpm: each layer peaks at its centre and fades out
/// at its neighbours' (equal-power crossfade).
pub fn engine_layer_gains(rpm: f32, layers: (f32, f32, f32, f32)) -> [f32; 4] {
    let c = [layers.0, layers.1, layers.2, layers.3];
    let mut g = [0.0f32; 4];
    if rpm <= c[0] {
        g[0] = 1.0;
        return g;
    }
    if rpm >= c[3] {
        g[3] = 1.0;
        return g;
    }
    for i in 0..3 {
        if rpm >= c[i] && rpm <= c[i + 1] {
            let t = (rpm - c[i]) / (c[i + 1] - c[i]);
            let a = t * core::f32::consts::FRAC_PI_2;
            g[i] = sine(a / core::f32::consts::TAU + 0.25);
            g[i + 1] = sine(a / core::f32::consts::TAU);
        }
    }
    g
}

/// One sound's state.
#[derive(Clone, Debug)]
pub enum Sound {
    /// Four rpm loops.
    Engine {
        /// Engine speed, rpm.
        rpm: f32,
        /// Load, 0 to 1.
        load: f32,
        /// One phase per layer and harmonic.
        phases: [[Phase; 4]; 4],
        /// Load low-pass.
        lp: OnePole,
        /// Combustion roughness.
        noise: Noise,
        /// Smoothed rpm and load (no zipper noise).
        smooth: (f32, f32),
    },
    /// Tyre squeal.
    Squeal {
        /// Slip magnitude.
        slip: f32,
        /// Tone and vibrato phases.
        phase: (Phase, Phase),
        /// Band-pass on the noise.
        bp: Svf,
        /// Source.
        noise: Noise,
        /// Smoothed gain.
        g: f32,
    },
    /// Surface roll.
    Roll {
        /// Speed, m/s.
        speed: f32,
        /// Surface.
        ground: Ground,
        /// Filters.
        lp: OnePole,
        /// Crunch band-pass.
        bp: Svf,
        /// Source.
        noise: Noise,
        /// Smoothed gain.
        g: f32,
    },
    /// Ambient wind.
    Wind {
        /// Target gain.
        gain: f32,
        /// Gust oscillator.
        lfo: Phase,
        /// Filter.
        bp: Svf,
        /// Source.
        noise: Noise,
        /// Smoothed gain.
        g: f32,
    },
    /// Ratchet clicks while scavenging; fades out when `active` is cleared.
    Scavenge {
        /// Still scavenging.
        active: bool,
        /// Click clock.
        clock: Phase,
        /// Click envelope.
        env: f32,
        /// Source.
        noise: Noise,
        /// Fade gain.
        g: f32,
        /// Body resonance.
        bp: Svf,
    },
    /// A one-shot with an age, in samples.
    OneShot {
        /// Which.
        kind: OneShotKind,
        /// Samples played.
        age: u32,
        /// Phases.
        phase: [Phase; 4],
        /// Filters.
        bp: Svf,
        /// Low-pass.
        lp: OnePole,
        /// Source.
        noise: Noise,
    },
}

/// One-shot sounds.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OneShotKind {
    /// An impact.
    Impact(Tier),
    /// A part breaking off.
    PartBreak,
    /// A pickup chime.
    Pickup,
    /// The possession whoosh.
    Possess,
    /// A UI click.
    UiClick,
    /// A cutscene stinger.
    Stinger,
}

impl OneShotKind {
    /// Length, s.
    pub fn length_s(self) -> f32 {
        match self {
            Self::Impact(Tier::Light) => 0.12,
            Self::Impact(Tier::Medium) => 0.35,
            Self::Impact(Tier::Heavy) => 0.9,
            Self::PartBreak => 1.0,
            Self::Pickup => 0.35,
            Self::Possess => 0.9,
            Self::UiClick => 0.03,
            Self::Stinger => 3.0,
        }
    }
}

impl Sound {
    /// A fresh engine.
    pub fn engine(seed: u32) -> Self {
        Self::Engine {
            rpm: 800.0,
            load: 0.0,
            phases: [[Phase::default(); 4]; 4],
            lp: OnePole::default(),
            noise: Noise::new(seed),
            smooth: (800.0, 0.0),
        }
    }

    /// Fresh tyre squeal.
    pub fn squeal(seed: u32) -> Self {
        Self::Squeal {
            slip: 0.0,
            phase: (Phase::default(), Phase::default()),
            bp: Svf::default(),
            noise: Noise::new(seed),
            g: 0.0,
        }
    }

    /// Fresh surface roll.
    pub fn roll(seed: u32) -> Self {
        Self::Roll {
            speed: 0.0,
            ground: Ground::Asphalt,
            lp: OnePole::default(),
            bp: Svf::default(),
            noise: Noise::new(seed),
            g: 0.0,
        }
    }

    /// Fresh wind.
    pub fn wind(seed: u32) -> Self {
        Self::Wind {
            gain: 0.0,
            lfo: Phase::default(),
            bp: Svf::default(),
            noise: Noise::new(seed),
            g: 0.0,
        }
    }

    /// A scavenge loop.
    pub fn scavenge(seed: u32) -> Self {
        Self::Scavenge {
            active: true,
            clock: Phase::default(),
            env: 0.0,
            noise: Noise::new(seed),
            g: 0.0,
            bp: Svf::default(),
        }
    }

    /// A one-shot.
    pub fn one_shot(kind: OneShotKind, seed: u32) -> Self {
        Self::OneShot {
            kind,
            age: 0,
            phase: [Phase::default(); 4],
            bp: Svf::default(),
            lp: OnePole::default(),
            noise: Noise::new(seed),
        }
    }

    /// Whether the sound has ended and its voice can be freed.
    pub fn done(&self, sr: f32) -> bool {
        match self {
            Self::OneShot { kind, age, .. } => *age as f32 >= kind.length_s() * sr,
            Self::Scavenge { active, g, .. } => !*active && *g < 1e-4,
            _ => false,
        }
    }

    /// The next mono sample at sample rate `sr`.
    pub fn next(&mut self, sr: f32, c: &AudioConfig) -> f32 {
        match self {
            Self::Engine {
                rpm,
                load,
                phases,
                lp,
                noise,
                smooth,
            } => {
                // ~30 ms smoothing.
                let k = 1.0 - fast_exp(-1.0 / (0.03 * sr));
                smooth.0 += k * (*rpm - smooth.0);
                smooth.1 += k * (*load - smooth.1);
                let (r, l) = *smooth;
                let gains = engine_layer_gains(r, c.engine_layers_rpm);
                // Each "loop" is a harmonic stack standing for a recording
                // made at its centre rpm and played back at rpm / centre: its
                // firing tone tracks rpm, and its timbre is its own.
                let timbres: [[f32; 4]; 4] = [
                    [1.0, 0.5, 0.25, 0.1],
                    [0.8, 0.6, 0.35, 0.2],
                    [0.6, 0.7, 0.5, 0.3],
                    [0.45, 0.6, 0.6, 0.45],
                ];
                let fire = r / 60.0 * c.engine_cylinders as f32 / 2.0;
                let mut s = 0.0;
                for (li, g) in gains.iter().enumerate() {
                    if *g <= 0.01 {
                        continue;
                    }
                    // Played back at rpm / centre, a loop sounds at the
                    // firing frequency whatever its centre.
                    let mut layer = 0.0;
                    for (h, w) in timbres[li].iter().enumerate() {
                        layer += w * sine(phases[li][h].step(fire * (h as f32 + 1.0) * 0.5, sr));
                    }
                    s += g * layer;
                }
                s += 0.15 * noise.sample() * (0.3 + l);
                let (g0, g1) = c.engine_load_gain;
                let (f0, f1) = c.engine_lowpass_hz;
                let y = lp.lowpass(s, f0 + (f1 - f0) * l, sr);
                0.4 * c.engine_gain * (g0 + (g1 - g0) * l) * y
            }
            Self::Squeal {
                slip,
                phase,
                bp,
                noise,
                g,
            } => {
                let (a, b) = c.squeal_slip;
                let target = smoothstep(a, b, *slip);
                *g += (target - *g) * (1.0 - fast_exp(-1.0 / (0.02 * sr)));
                if *g < 1e-4 {
                    return 0.0;
                }
                let vib = sine(phase.1.step(7.0, sr));
                let tone = sine(phase.0.step(1050.0 + 60.0 * vib + 300.0 * *slip, sr));
                let n = bp.bandpass(noise.sample(), 1300.0, 6.0, sr);
                c.squeal_gain * *g * (0.6 * tone + 0.8 * n)
            }
            Self::Roll {
                speed,
                ground,
                lp,
                bp,
                noise,
                g,
            } => {
                let target = (*speed / c.roll_full_mps).clamp(0.0, 1.0);
                *g += (target - *g) * (1.0 - fast_exp(-1.0 / (0.05 * sr)));
                let n = noise.sample();
                let (cut, crunch) = match ground {
                    Ground::Asphalt => (180.0, 0.0),
                    Ground::Dirt => (320.0, 0.15),
                    Ground::Gravel => (500.0, 0.6),
                    Ground::Sand => (1800.0, 0.05),
                    Ground::Mud => (140.0, 0.1),
                };
                let body = lp.lowpass(n, cut + 200.0 * *g, sr);
                // Gravel crunch: sparse loud grains through a band-pass.
                let grain = if noise.sample() > 1.0 - 0.02 * *g {
                    noise.sample() * 4.0
                } else {
                    0.0
                };
                let cr = bp.bandpass(grain, 2500.0, 2.0, sr);
                c.roll_gain * *g * (2.0 * body + crunch * cr)
            }
            Self::Wind {
                gain,
                lfo,
                bp,
                noise,
                g,
            } => {
                *g += (*gain - *g) * (1.0 - fast_exp(-1.0 / (0.5 * sr)));
                let gust = 0.6 + 0.4 * sine(lfo.step(0.13, sr));
                let y = bp.bandpass(noise.sample(), 400.0 + 500.0 * gust, 1.5, sr);
                *g * gust * y
            }
            Self::Scavenge {
                active,
                clock,
                env,
                noise,
                g,
                bp,
            } => {
                let target = if *active { 1.0 } else { 0.0 };
                *g += (target - *g) * (1.0 - fast_exp(-1.0 / (0.05 * sr)));
                let before = clock.0;
                let p = clock.step(9.0, sr);
                if p < before {
                    *env = 1.0;
                }
                *env *= fast_exp(-1.0 / (0.012 * sr));
                0.3 * *g * bp.bandpass(noise.sample() * *env, 1800.0, 3.0, sr)
            }
            Self::OneShot {
                kind,
                age,
                phase,
                bp,
                lp,
                noise,
            } => {
                let t = *age as f32 / sr;
                *age += 1;
                let len = kind.length_s();
                if t >= len {
                    return 0.0;
                }
                let n = noise.sample();
                match kind {
                    OneShotKind::Impact(tier) => {
                        let (decay, thump, metal) = match tier {
                            Tier::Light => (0.03, 0.0, 0.0),
                            Tier::Medium => (0.08, 0.7, 0.0),
                            Tier::Heavy => (0.2, 1.0, 0.6),
                        };
                        let env = fast_exp(-t / decay);
                        let crack = lp.lowpass(n, 2500.0, sr) * env;
                        let boom = thump
                            * sine(phase[0].step(70.0 - 30.0 * t, sr))
                            * fast_exp(-t / (decay * 1.5));
                        let ring = metal
                            * (sine(phase[1].step(420.0, sr))
                                + 0.6 * sine(phase[2].step(1160.0, sr)))
                            * fast_exp(-t / 0.35);
                        c.impact_gain * (crack + boom + 0.4 * ring)
                    }
                    OneShotKind::PartBreak => {
                        let env = fast_exp(-t / 0.3);
                        let ring = sine(phase[0].step(523.0, sr))
                            + 0.7 * sine(phase[1].step(523.0 * 2.76, sr))
                            + 0.4 * sine(phase[2].step(523.0 * 5.4, sr));
                        let crack = bp.bandpass(n, 3000.0, 1.0, sr) * fast_exp(-t / 0.04);
                        0.5 * (0.5 * ring * env + crack)
                    }
                    OneShotKind::Pickup => {
                        let f = if t < 0.12 { 880.0 } else { 1320.0 };
                        let env = fast_exp(-(t % 0.12) / 0.08);
                        0.25 * sine(phase[0].step(f, sr)) * env
                    }
                    OneShotKind::Possess => {
                        let x = t / len;
                        let sweep = 200.0 + 2800.0 * x * x;
                        let env = sine(0.5 * x);
                        let shimmer = sine(phase[0].step(sweep * 0.5, sr)) * 0.2;
                        0.6 * env * (bp.bandpass(n, sweep, 3.0, sr) + shimmer)
                    }
                    OneShotKind::UiClick => {
                        0.3 * sine(phase[0].step(2000.0, sr)) * fast_exp(-t / 0.006)
                    }
                    OneShotKind::Stinger => {
                        let swell = smoothstep(0.0, 0.8, t) * smoothstep(len, len - 1.0, t);
                        let drone = sine(phase[0].step(55.0, sr));
                        let chord = sine(phase[1].step(220.0, sr))
                            + sine(phase[2].step(261.6, sr))
                            + sine(phase[3].step(329.6, sr));
                        0.35 * swell * (drone + 0.25 * chord)
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn render(s: &mut Sound, secs: f32) -> (f32, f32) {
        let c = AudioConfig::builtin();
        let sr = 48_000.0;
        let (mut peak, mut rms) = (0.0f32, 0.0f64);
        let n = (secs * sr) as usize;
        for _ in 0..n {
            let y = s.next(sr, c);
            assert!(y.is_finite());
            peak = peak.max(y.abs());
            rms += f64::from(y * y);
        }
        (peak, (rms / n as f64).sqrt() as f32)
    }

    #[test]
    fn layers_crossfade_with_equal_power() {
        let l = AudioConfig::builtin().engine_layers_rpm;
        assert_eq!(engine_layer_gains(500.0, l), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(engine_layer_gains(9000.0, l), [0.0, 0.0, 0.0, 1.0]);
        let mid = engine_layer_gains(0.5 * (l.1 + l.2), l);
        // Equal power, to the accuracy of the fast sine.
        assert!(
            (mid[1] * mid[1] + mid[2] * mid[2] - 1.0).abs() < 5e-3,
            "{mid:?}"
        );
    }

    #[test]
    fn load_makes_the_engine_louder() {
        let mut idle = Sound::engine(1);
        let mut full = Sound::engine(1);
        if let Sound::Engine { rpm, load, .. } = &mut full {
            *rpm = 800.0;
            *load = 1.0;
        }
        let (_, quiet) = render(&mut idle, 0.5);
        let (_, loud) = render(&mut full, 0.5);
        assert!(loud > quiet * 1.3, "{quiet} vs {loud}");
        assert!(loud < 1.0);
    }

    #[test]
    fn squeal_is_silent_without_slip_and_audible_with_it() {
        let mut s = Sound::squeal(3);
        assert_eq!(render(&mut s, 0.2).0, 0.0);
        if let Sound::Squeal { slip, .. } = &mut s {
            *slip = 0.5;
        }
        assert!(render(&mut s, 0.3).1 > 0.05);
    }

    #[test]
    fn one_shots_end_and_tiers_follow_impulse() {
        let c = AudioConfig::builtin();
        assert_eq!(tier(1000.0, c), None);
        assert_eq!(tier(2000.0, c), Some(Tier::Light));
        assert_eq!(tier(6000.0, c), Some(Tier::Medium));
        assert_eq!(tier(20_000.0, c), Some(Tier::Heavy));
        for kind in [
            OneShotKind::Impact(Tier::Heavy),
            OneShotKind::PartBreak,
            OneShotKind::Pickup,
            OneShotKind::Possess,
            OneShotKind::UiClick,
            OneShotKind::Stinger,
        ] {
            let mut s = Sound::one_shot(kind, 9);
            let (peak, _) = render(&mut s, kind.length_s() + 0.01);
            assert!(peak > 0.01 && peak < 2.0, "{kind:?} peak {peak}");
            assert!(s.done(48_000.0), "{kind:?}");
        }
    }
}
