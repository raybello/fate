//! The mixer (FATE-39): a fixed pool of voices with priorities, 3D panning
//! and distance attenuation, and four volume buses.
//!
//! The game thread calls [`Mixer::update`] (continuous sounds) and
//! [`Mixer::handle`] (events) once a frame; the audio callback calls
//! [`Mixer::render`]. Nothing allocates after construction.

use fate_core::Vec3;
use fate_core::audio::{AudioEvent, AudioEventKind};

use crate::config::AudioConfig;
use crate::synth::{Ground, OneShotKind, Sound, tier};

/// Volume buses. The master gain multiplies them all.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Bus {
    /// Engines, tyres, impacts, wind.
    Sfx,
    /// Stingers (and the score, later).
    Music,
    /// Menu and HUD clicks.
    Ui,
}

/// Where the ears are.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Listener {
    /// Position, local metres.
    pub pos: Vec3,
    /// Unit forward.
    pub forward: Vec3,
    /// Unit up.
    pub up: Vec3,
}

impl Default for Listener {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            forward: Vec3::NEG_Z,
            up: Vec3::Y,
        }
    }
}

/// A vehicle's continuous sound state for one frame.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct VehicleSound {
    /// Stable id (the vehicle entity's bits).
    pub key: u64,
    /// Position.
    pub pos: Vec3,
    /// Engine speed, rpm (0 for none).
    pub rpm: f32,
    /// Engine load, 0 to 1.
    pub load: f32,
    /// Largest tyre slip magnitude.
    pub slip: f32,
    /// Surface under most of the tyres.
    pub ground: Ground,
    /// Speed, m/s.
    pub speed: f32,
}

/// Everything continuous for one frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Scene {
    /// The ears.
    pub listener: Listener,
    /// Vehicles in earshot.
    pub vehicles: Vec<VehicleSound>,
    /// Speed of the listener's vehicle, m/s (wind).
    pub wind_speed: f32,
}

#[derive(Clone, Debug)]
struct Voice {
    sound: Sound,
    pos: Option<Vec3>,
    bus: Bus,
    priority: u8,
    gain: f32,
    key: Option<u64>,
    seen: bool,
}

/// Counters for tests and the docs.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct MixerStats {
    /// Voices started.
    pub started: u32,
    /// Voices stolen for a higher priority.
    pub stolen: u32,
    /// Sounds dropped because every voice had a higher priority.
    pub dropped: u32,
}

/// The mixer.
pub struct Mixer {
    sr: f32,
    voices: Vec<Option<Voice>>,
    listener: Listener,
    /// Master, sfx, music and ui gains.
    pub volumes: [f32; 4],
    seed: u32,
    /// Counters.
    pub stats: MixerStats,
    scratch: Vec<(f32, f32)>,
}

const KEY_WIND: u64 = u64::MAX;
const KEY_SCAVENGE: u64 = u64::MAX - 1;

impl Mixer {
    /// A mixer at sample rate `sr` with `max_voices` from the config.
    pub fn new(sr: f32) -> Self {
        let n = AudioConfig::builtin().max_voices;
        Self {
            sr,
            voices: vec![None; n],
            listener: Listener::default(),
            volumes: [1.0, 1.0, 1.0, 1.0],
            seed: 0x9e37_79b9,
            stats: MixerStats::default(),
            scratch: vec![(0.0, 0.0); n],
        }
    }

    /// Sample rate.
    pub fn sample_rate(&self) -> f32 {
        self.sr
    }

    /// Voices playing.
    pub fn active(&self) -> usize {
        self.voices.iter().filter(|v| v.is_some()).count()
    }

    /// Sets master, sfx, music and ui volumes, 0 to 1.
    pub fn set_volumes(&mut self, master: f32, sfx: f32, music: f32, ui: f32) {
        self.volumes = [master, sfx, music, ui].map(|v| v.clamp(0.0, 1.0));
    }

    fn next_seed(&mut self) -> u32 {
        self.seed = self
            .seed
            .wrapping_mul(1_664_525)
            .wrapping_add(1_013_904_223);
        self.seed
    }

    /// Starts `sound`; steals the lowest-priority voice (then the quietest)
    /// when all are busy and it is not more important than the new sound.
    /// Returns the voice index, or `None` if it was dropped.
    pub fn play(
        &mut self,
        sound: Sound,
        pos: Option<Vec3>,
        bus: Bus,
        priority: u8,
        gain: f32,
    ) -> Option<usize> {
        self.start(Voice {
            sound,
            pos,
            bus,
            priority,
            gain,
            key: None,
            seen: true,
        })
    }

    fn start(&mut self, v: Voice) -> Option<usize> {
        let slot = match self.voices.iter().position(Option::is_none) {
            Some(i) => i,
            None => {
                let listener = self.listener;
                let c = AudioConfig::builtin();
                let loudness = |x: &Voice| {
                    x.gain
                        * x.pos
                            .map_or(1.0, |p| attenuation((p - listener.pos).length(), c))
                };
                let (i, victim) = self
                    .voices
                    .iter()
                    .enumerate()
                    .filter_map(|(i, x)| x.as_ref().map(|x| (i, x)))
                    .min_by(|a, b| {
                        a.1.priority
                            .cmp(&b.1.priority)
                            .then(loudness(a.1).total_cmp(&loudness(b.1)))
                    })?;
                if victim.priority > v.priority {
                    self.stats.dropped += 1;
                    return None;
                }
                self.stats.stolen += 1;
                i
            }
        };
        self.voices[slot] = Some(v);
        self.stats.started += 1;
        Some(slot)
    }

    fn keyed(
        &mut self,
        key: u64,
        make: impl FnOnce(u32) -> Sound,
        bus: Bus,
        priority: u8,
    ) -> Option<usize> {
        if let Some(i) = self
            .voices
            .iter()
            .position(|v| v.as_ref().is_some_and(|v| v.key == Some(key)))
        {
            return Some(i);
        }
        let seed = self.next_seed();
        self.start(Voice {
            sound: make(seed),
            pos: None,
            bus,
            priority,
            gain: 1.0,
            key: Some(key),
            seen: true,
        })
    }

    /// Updates the continuous sounds: one engine, squeal and roll voice per
    /// vehicle (keyed by its id), and the wind. Vehicles missing from `scene`
    /// lose their voices.
    pub fn update(&mut self, scene: &Scene) {
        let c = AudioConfig::builtin();
        let p = c.priorities;
        self.listener = scene.listener;
        for v in self.voices.iter_mut().flatten() {
            if v.key.is_some_and(|k| k != KEY_SCAVENGE) {
                v.seen = false;
            }
        }
        for vs in &scene.vehicles {
            let near = (vs.pos - scene.listener.pos).length() <= c.max_m;
            if !near {
                continue;
            }
            let slots = [
                (
                    vs.key.wrapping_mul(4),
                    Sound::engine as fn(u32) -> Sound,
                    p.engine,
                ),
                (vs.key.wrapping_mul(4) + 1, Sound::squeal, p.squeal),
                (vs.key.wrapping_mul(4) + 2, Sound::roll, p.roll),
            ];
            for (k, make, prio) in slots {
                if let Some(i) = self.keyed(k, make, Bus::Sfx, prio)
                    && let Some(v) = self.voices[i].as_mut()
                {
                    v.seen = true;
                    v.pos = Some(vs.pos);
                    match &mut v.sound {
                        Sound::Engine { rpm, load, .. } => {
                            *rpm = vs.rpm;
                            *load = vs.load;
                        }
                        Sound::Squeal { slip, .. } => *slip = vs.slip,
                        Sound::Roll { speed, ground, .. } => {
                            *speed = vs.speed;
                            *ground = vs.ground;
                        }
                        _ => {}
                    }
                }
            }
        }
        if let Some(i) = self.keyed(KEY_WIND, Sound::wind, Bus::Sfx, p.wind)
            && let Some(v) = self.voices[i].as_mut()
        {
            v.seen = true;
            if let Sound::Wind { gain, .. } = &mut v.sound {
                *gain = c.wind_gain.0 + c.wind_gain.1 * scene.wind_speed;
            }
        }
        for v in &mut self.voices {
            if v.as_ref().is_some_and(|x| !x.seen) {
                *v = None;
            }
        }
    }

    /// Plays the sound for a game event.
    pub fn handle(&mut self, e: &AudioEvent) {
        let c = AudioConfig::builtin();
        let p = c.priorities;
        let seed = self.next_seed();
        let pos = Some(e.pos);
        match e.kind {
            AudioEventKind::Impact => {
                if let Some(t) = tier(e.intensity, c) {
                    let prio = match t {
                        crate::synth::Tier::Light => p.impact_light,
                        crate::synth::Tier::Medium => p.impact_medium,
                        crate::synth::Tier::Heavy => p.impact_heavy,
                    };
                    self.play(
                        Sound::one_shot(OneShotKind::Impact(t), seed),
                        pos,
                        Bus::Sfx,
                        prio,
                        1.0,
                    );
                }
            }
            // A gun (FATE-49): the light impact one-shot until the weapon
            // sounds are made (audio worker).
            AudioEventKind::Gunshot => {
                self.play(
                    Sound::one_shot(OneShotKind::Impact(crate::synth::Tier::Light), seed),
                    pos,
                    Bus::Sfx,
                    p.impact_light,
                    0.5 + 0.5 * e.intensity.clamp(0.0, 1.0),
                );
            }
            AudioEventKind::PartBreak => {
                self.play(
                    Sound::one_shot(OneShotKind::PartBreak, seed),
                    pos,
                    Bus::Sfx,
                    p.part_break,
                    1.0,
                );
            }
            AudioEventKind::ScavengeStart => {
                if let Some(i) = self.keyed(KEY_SCAVENGE, Sound::scavenge, Bus::Sfx, p.scavenge)
                    && let Some(v) = self.voices[i].as_mut()
                {
                    v.pos = pos;
                    if let Sound::Scavenge { active, .. } = &mut v.sound {
                        *active = true;
                    }
                }
            }
            AudioEventKind::ScavengeStop => {
                for v in self.voices.iter_mut().flatten() {
                    if v.key == Some(KEY_SCAVENGE)
                        && let Sound::Scavenge { active, .. } = &mut v.sound
                    {
                        *active = false;
                    }
                }
            }
            AudioEventKind::Pickup => {
                self.play(
                    Sound::one_shot(OneShotKind::Pickup, seed),
                    pos,
                    Bus::Sfx,
                    p.pickup,
                    1.0,
                );
            }
            AudioEventKind::PossessWhoosh => {
                self.play(
                    Sound::one_shot(OneShotKind::Possess, seed),
                    pos,
                    Bus::Sfx,
                    p.possess,
                    1.0,
                );
            }
            AudioEventKind::UiClick => {
                self.play(
                    Sound::one_shot(OneShotKind::UiClick, seed),
                    None,
                    Bus::Ui,
                    p.ui,
                    1.0,
                );
            }
            AudioEventKind::Stinger => {
                self.play(
                    Sound::one_shot(OneShotKind::Stinger, seed),
                    None,
                    Bus::Music,
                    p.stinger,
                    1.0,
                );
            }
            _ => {}
        }
    }

    /// Fills `out` (interleaved stereo) and frees finished voices.
    pub fn render(&mut self, out: &mut [f32]) {
        out.fill(0.0);
        let c = AudioConfig::builtin();
        let l = self.listener;
        let right = l.forward.cross(l.up).normalize_or_zero();
        let master = self.volumes[0];
        // Per-voice gains for this buffer.
        for (i, v) in self.voices.iter().enumerate() {
            self.scratch[i] = match v {
                None => (0.0, 0.0),
                Some(v) => {
                    let bus = match v.bus {
                        Bus::Sfx => self.volumes[1],
                        Bus::Music => self.volumes[2],
                        Bus::Ui => self.volumes[3],
                    };
                    let g = master * bus * v.gain;
                    match v.pos {
                        None => (
                            g * core::f32::consts::FRAC_1_SQRT_2,
                            g * core::f32::consts::FRAC_1_SQRT_2,
                        ),
                        Some(p) => {
                            let to = p - l.pos;
                            let d = to.length();
                            let pan = if d > 1e-3 {
                                (to / d).dot(right).clamp(-1.0, 1.0)
                            } else {
                                0.0
                            };
                            let (gl, gr) = pan_gains(pan);
                            let a = g * attenuation(d, c);
                            (a * gl, a * gr)
                        }
                    }
                }
            };
        }
        let sr = self.sr;
        for (i, slot) in self.voices.iter_mut().enumerate() {
            let Some(v) = slot else { continue };
            let (gl, gr) = self.scratch[i];
            for frame in out.as_chunks_mut::<2>().0 {
                let s = v.sound.next(sr, c);
                frame[0] += gl * s;
                frame[1] += gr * s;
            }
            if v.sound.done(sr) {
                *slot = None;
            }
        }
        for x in out.iter_mut() {
            // Soft clip.
            *x = x.clamp(-1.5, 1.5);
            *x = *x - *x * *x * *x / 6.75;
        }
    }
}

/// Equal-power pan: `pan` from −1 (left) to 1 (right).
pub fn pan_gains(pan: f32) -> (f32, f32) {
    let a = (pan + 1.0) * core::f32::consts::FRAC_PI_4;
    (libm::cosf(a), libm::sinf(a))
}

/// Distance gain: 1 inside `ref_m`, `ref / (ref + rolloff (d − ref))`
/// beyond, 0 past `max_m`.
pub fn attenuation(d: f32, c: &AudioConfig) -> f32 {
    if d <= c.ref_m {
        1.0
    } else if d >= c.max_m {
        0.0
    } else {
        c.ref_m / (c.ref_m + c.rolloff * (d - c.ref_m))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::synth::Tier;

    fn ev(kind: AudioEventKind, pos: Vec3, intensity: f32) -> AudioEvent {
        AudioEvent {
            kind,
            pos,
            intensity,
            tick: 0,
        }
    }

    #[test]
    fn panning_and_distance() {
        let (l, r) = pan_gains(0.0);
        assert!((l - r).abs() < 1e-6 && (l * l + r * r - 1.0).abs() < 1e-6);
        assert!(pan_gains(1.0).0 < 1e-6);
        let c = AudioConfig::builtin();
        assert_eq!(attenuation(2.0, c), 1.0);
        assert!((attenuation(8.0, c) - 0.5).abs() < 1e-6);
        assert_eq!(attenuation(500.0, c), 0.0);
        // A sound to the right is louder in the right channel.
        let mut m = Mixer::new(48_000.0);
        m.handle(&ev(
            AudioEventKind::PartBreak,
            Vec3::new(3.0, 0.0, 0.0),
            1.0,
        ));
        let mut buf = vec![0.0; 2 * 4800];
        m.render(&mut buf);
        let (le, re) = buf
            .as_chunks::<2>()
            .0
            .iter()
            .fold((0.0, 0.0), |(a, b), f| (a + f[0] * f[0], b + f[1] * f[1]));
        assert!(re > 4.0 * le, "{le} {re}");
    }

    #[test]
    fn the_voice_limit_steals_by_priority() {
        let mut m = Mixer::new(48_000.0);
        let n = AudioConfig::builtin().max_voices;
        for i in 0..n {
            assert!(
                m.play(
                    Sound::one_shot(OneShotKind::Stinger, i as u32),
                    None,
                    Bus::Sfx,
                    2,
                    1.0
                )
                .is_some()
            );
        }
        assert_eq!(m.active(), n);
        // A lower priority is dropped; a higher one steals.
        assert!(
            m.play(
                Sound::one_shot(OneShotKind::UiClick, 1),
                None,
                Bus::Ui,
                1,
                1.0
            )
            .is_none()
        );
        assert!(
            m.play(
                Sound::one_shot(OneShotKind::Impact(Tier::Heavy), 1),
                None,
                Bus::Sfx,
                9,
                1.0
            )
            .is_some()
        );
        assert_eq!(m.active(), n);
        assert_eq!((m.stats.dropped, m.stats.stolen), (1, 1));
    }

    #[test]
    fn continuous_voices_follow_the_scene() {
        let mut m = Mixer::new(48_000.0);
        let car = VehicleSound {
            key: 7,
            pos: Vec3::new(0.0, 0.0, -3.0),
            rpm: 3000.0,
            load: 0.8,
            slip: 0.5,
            ground: Ground::Gravel,
            speed: 20.0,
        };
        let mut scene = Scene {
            vehicles: vec![car],
            wind_speed: 20.0,
            ..Default::default()
        };
        m.update(&scene);
        assert_eq!(m.active(), 4, "engine, squeal, roll and wind");
        m.update(&scene);
        assert_eq!(m.active(), 4, "no duplicates");
        let mut buf = vec![0.0; 2 * 2400];
        m.render(&mut buf);
        assert!(buf.iter().any(|x| x.abs() > 0.01));
        scene.vehicles.clear();
        m.update(&scene);
        assert_eq!(m.active(), 1, "only the wind is left");
    }

    #[test]
    fn scavenge_loops_until_stopped() {
        let mut m = Mixer::new(48_000.0);
        m.handle(&ev(AudioEventKind::ScavengeStart, Vec3::ZERO, 1.0));
        let mut buf = vec![0.0; 2 * 48_000];
        m.render(&mut buf);
        assert_eq!(m.active(), 1);
        m.handle(&ev(AudioEventKind::ScavengeStop, Vec3::ZERO, 1.0));
        m.render(&mut buf);
        assert_eq!(m.active(), 0);
    }

    #[test]
    fn buses_scale_the_output() {
        let render = |vol: [f32; 4]| {
            let mut m = Mixer::new(48_000.0);
            m.set_volumes(vol[0], vol[1], vol[2], vol[3]);
            m.handle(&ev(AudioEventKind::UiClick, Vec3::ZERO, 1.0));
            let mut buf = vec![0.0; 2 * 1440];
            m.render(&mut buf);
            buf.iter().map(|x| x.abs()).fold(0.0, f32::max)
        };
        let full = render([1.0; 4]);
        assert!(full > 0.05);
        assert_eq!(render([1.0, 1.0, 1.0, 0.0]), 0.0, "ui bus muted");
        assert_eq!(render([0.0, 1.0, 1.0, 1.0]), 0.0, "master muted");
    }

    #[test]
    fn a_full_callback_fits_in_a_millisecond() {
        // 32 busy voices, a 1024-frame buffer (21 ms at 48 kHz).
        let mut m = Mixer::new(48_000.0);
        let scene = Scene {
            vehicles: (0..8)
                .map(|k| VehicleSound {
                    key: k,
                    pos: Vec3::new(k as f32, 0.0, -5.0),
                    rpm: 2500.0 + 300.0 * k as f32,
                    load: 0.7,
                    slip: 0.3,
                    ground: Ground::Dirt,
                    speed: 15.0,
                })
                .collect(),
            wind_speed: 15.0,
            ..Default::default()
        };
        m.update(&scene);
        while m.active() < AudioConfig::builtin().max_voices {
            m.play(
                Sound::one_shot(OneShotKind::Stinger, 3),
                None,
                Bus::Music,
                10,
                0.2,
            );
        }
        let mut buf = vec![0.0; 2 * 1024];
        m.render(&mut buf);
        let n = 50;
        let t0 = std::time::Instant::now();
        for _ in 0..n {
            m.render(&mut buf);
        }
        let ms = t0.elapsed().as_secs_f64() * 1e3 / f64::from(n);
        eprintln!("render 1024 frames x 32 voices: {ms:.3} ms");
        if !cfg!(debug_assertions) {
            assert!(ms <= 1.0, "{ms} ms");
        }
    }
}
