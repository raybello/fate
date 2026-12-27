//! `data/audio.ron`: the mixer limits and the synthesis parameters.

use std::sync::OnceLock;

use serde::Deserialize;

/// `data/audio.ron`, compiled in.
pub const AUDIO: (&str, &str) = ("data/audio.ron", include_str!("../../../data/audio.ron"));

/// Voice priorities: a new sound may steal a voice of lower priority.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Priorities {
    /// Engine.
    pub engine: u8,
    /// Tyre squeal.
    pub squeal: u8,
    /// Surface roll.
    pub roll: u8,
    /// Light impact.
    pub impact_light: u8,
    /// Medium impact.
    pub impact_medium: u8,
    /// Heavy impact.
    pub impact_heavy: u8,
    /// Part break.
    pub part_break: u8,
    /// Scavenge loop.
    pub scavenge: u8,
    /// Pickup chime.
    pub pickup: u8,
    /// Possession whoosh.
    pub possess: u8,
    /// UI clicks.
    pub ui: u8,
    /// Ambient wind.
    pub wind: u8,
    /// Cutscene stinger.
    pub stinger: u8,
}

/// The whole of `data/audio.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AudioConfig {
    /// Format version (1).
    pub version: u32,
    /// Most voices at once.
    pub max_voices: usize,
    /// Full volume inside this distance, m.
    pub ref_m: f32,
    /// Distance roll-off factor.
    pub rolloff: f32,
    /// Silent past this distance, m.
    pub max_m: f32,
    /// Engine loop centres, rpm: idle, low, mid, high.
    pub engine_layers_rpm: (f32, f32, f32, f32),
    /// Cylinders (firing frequency = rpm / 60 × cylinders / 2).
    pub engine_cylinders: u32,
    /// Engine gain.
    pub engine_gain: f32,
    /// Engine gain at no load and full load.
    pub engine_load_gain: (f32, f32),
    /// Engine low-pass at no load and full load, Hz.
    pub engine_lowpass_hz: (f32, f32),
    /// Slip where squeal starts and where it is full.
    pub squeal_slip: (f32, f32),
    /// Squeal gain.
    pub squeal_gain: f32,
    /// Speed of full surface roll, m/s.
    pub roll_full_mps: f32,
    /// Roll gain.
    pub roll_gain: f32,
    /// Impact tier thresholds, N·s: light, medium, heavy.
    pub impact_tiers_ns: (f32, f32, f32),
    /// Impact gain.
    pub impact_gain: f32,
    /// Wind: base gain and gain per m/s.
    pub wind_gain: (f32, f32),
    /// Voice priorities.
    pub priorities: Priorities,
}

impl AudioConfig {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let c: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if c.version != 1 {
            return Err(format!("unsupported version {}", c.version));
        }
        let (a, b, m, h) = c.engine_layers_rpm;
        if !(a < b && b < m && m < h) {
            return Err("engine layers must rise".into());
        }
        let (l, md, hv) = c.impact_tiers_ns;
        if !(l < md && md < hv) {
            return Err("impact tiers must rise".into());
        }
        if c.max_voices == 0 || c.max_voices > 64 || c.ref_m <= 0.0 || c.max_m <= c.ref_m {
            return Err("voices 1..=64 and ref_m < max_m".into());
        }
        Ok(c)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static C: OnceLock<AudioConfig> = OnceLock::new();
        C.get_or_init(|| Self::parse(AUDIO.1).expect("data/audio.ron"))
    }
}
