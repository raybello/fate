//! The open world's look (FATE-128): a colour grade, sky, fog and haze per
//! time of day and per biome (`data/world_look.ron`), over the shared
//! lighting cycle (`CONFIG` in `render/src/day_night.rs`, `data/lighting.ron`). Only open
//! worlds take it, so mission scenes keep their look.
//!
//! The client blends it each frame: the time weights come from the sun's
//! direction ([`time_weights`]), the biome weights from the ground around
//! the camera ([`biome_weights`]), and [`blend`] turns both into
//! multipliers on the sampled lighting. Like the ambient life it is the
//! client's alone and never reaches the simulation; this crate only holds
//! its data (parsed natively, generated as code on wasm32) and the pure
//! blend, so it can be tested without a GPU.

use std::sync::OnceLock;

use fate_core::Vec3;
use serde::Deserialize;

use crate::worldgen::{Biome, Generator};

/// One time of day in `times` of `data/world_look.ron`: multipliers on the
/// lighting cycle at that time.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeLook {
    /// Colour grade, linear RGB multiplier before tone mapping.
    pub grade: Vec<f32>,
    /// Sky straight up.
    pub zenith: Vec<f32>,
    /// Sky at the horizon, which is also the fog's colour.
    pub horizon: Vec<f32>,
    /// Sun (and moon) colour.
    pub sun: Vec<f32>,
    /// Distance fog (haze) density.
    pub fog: f32,
    /// Height fog density.
    pub height_fog: f32,
    /// Exposure.
    pub exposure: f32,
}

/// `times` in `data/world_look.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TimeLooks {
    /// Sun low in the east.
    pub dawn: TimeLook,
    /// Sun high.
    pub noon: TimeLook,
    /// Sun low in the west.
    pub dusk: TimeLook,
    /// Sun below the horizon.
    pub night: TimeLook,
}

/// One biome in `biomes` of `data/world_look.ron`: multipliers over the
/// time of day while the camera is over it.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiomeLook {
    /// Colour grade, linear RGB multiplier.
    pub grade: Vec<f32>,
    /// Tint of the horizon and fog.
    pub fog_tint: Vec<f32>,
    /// Distance fog (haze) density.
    pub fog: f32,
    /// Height fog density.
    pub height_fog: f32,
    /// Dust in the air: the ambient dust rate.
    pub dust: f32,
}

/// `biomes` in `data/world_look.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiomeLooks {
    /// Green plains.
    pub plains: BiomeLook,
    /// Rocky hills.
    pub hills: BiomeLook,
    /// Mesas, the dry wasteland.
    pub mesa: BiomeLook,
}

/// `data/world_look.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LookParams {
    /// Format version (1).
    pub version: u32,
    /// The biome is sampled at the camera and this far around it, m.
    pub blend_radius_m: f32,
    /// How fast the biome blend follows the camera, per second.
    pub blend_per_s: f32,
    /// How much of the biome look stays at night (0 to 1): by moonlight
    /// every biome looks much the same.
    pub night_keep: f32,
    /// By time of day.
    pub times: TimeLooks,
    /// By biome.
    pub biomes: BiomeLooks,
}

impl LookParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: LookParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        let t = &p.times;
        for (name, l) in [
            ("dawn", &t.dawn),
            ("noon", &t.noon),
            ("dusk", &t.dusk),
            ("night", &t.night),
        ] {
            for c in [&l.grade, &l.zenith, &l.horizon, &l.sun] {
                if c.len() != 3 {
                    return Err(format!("times.{name}: colours take 3 values"));
                }
            }
        }
        let b = &p.biomes;
        for (name, l) in [
            ("plains", &b.plains),
            ("hills", &b.hills),
            ("mesa", &b.mesa),
        ] {
            if l.grade.len() != 3 || l.fog_tint.len() != 3 {
                return Err(format!("biomes.{name}: colours take 3 values"));
            }
        }
        if !(0.0..=1.0).contains(&p.night_keep) || p.blend_per_s <= 0.0 {
            return Err("night_keep is 0 to 1 and blend_per_s positive".into());
        }
        Ok(p)
    }

    /// The compiled-in file: parsed natively, and on wasm32 built by code
    /// `build.rs` generates from it.
    pub fn builtin() -> &'static LookParams {
        static P: OnceLock<LookParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                LookParams::parse(include_str!("../../../data/world_look.ron"))
                    .expect("data/world_look.ron is valid")
            }
        })
    }

    fn biome(&self, b: Biome) -> &BiomeLook {
        match b {
            Biome::Plains => &self.biomes.plains,
            Biome::RockyHills => &self.biomes.hills,
            Biome::Mesa => &self.biomes.mesa,
        }
    }
}

/// `data/world_look.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated() -> LookParams {
    include!(concat!(env!("OUT_DIR"), "/world_look_data.rs"))
}

/// The blended look this frame: multipliers on the sampled lighting.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    /// Colour grade.
    pub grade: Vec3,
    /// Sky straight up.
    pub zenith: Vec3,
    /// Horizon and fog colour.
    pub horizon: Vec3,
    /// Sun and moon colour.
    pub sun: Vec3,
    /// Distance fog density.
    pub fog: f32,
    /// Height fog density.
    pub height_fog: f32,
    /// Exposure.
    pub exposure: f32,
    /// Ambient dust rate.
    pub dust: f32,
}

impl Look {
    /// No change.
    pub const NONE: Look = Look {
        grade: Vec3::ONE,
        zenith: Vec3::ONE,
        horizon: Vec3::ONE,
        sun: Vec3::ONE,
        fog: 1.0,
        height_fog: 1.0,
        exposure: 1.0,
        dust: 1.0,
    };
}

fn smooth(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn v3(c: &[f32]) -> Vec3 {
    Vec3::new(c[0], c[1], c[2])
}

/// The weights of dawn, noon, dusk and night (summing to 1) for the sun in
/// direction `sun_dir` (towards the sun; +X is east, so a morning sun has
/// x > 0).
pub fn time_weights(sun_dir: Vec3) -> [f32; 4] {
    let d = sun_dir.normalize_or(Vec3::Y);
    let night = smooth(0.02, -0.2, d.y);
    let noon = smooth(0.22, 0.6, d.y) * (1.0 - night);
    let low = (1.0 - night - noon).max(0.0);
    let morning = smooth(-0.15, 0.15, d.x);
    [low * morning, noon, low * (1.0 - morning), night]
}

/// The biome weights (plains, rocky hills, mesa; summing to 1) of the
/// ground at `(x, z)` and four points `radius_m` around it.
pub fn biome_weights(g: &Generator, x: f32, z: f32, radius_m: f32) -> [f32; 3] {
    let mut w = [0.0f32; 3];
    for (dx, dz, k) in [
        (0.0, 0.0, 2.0),
        (radius_m, 0.0, 1.0),
        (-radius_m, 0.0, 1.0),
        (0.0, radius_m, 1.0),
        (0.0, -radius_m, 1.0),
    ] {
        let i = match g.column(x + dx, z + dz).biome {
            Biome::Plains => 0,
            Biome::RockyHills => 1,
            Biome::Mesa => 2,
        };
        w[i] += k / 6.0;
    }
    w
}

/// The look for time weights `tw` ([`time_weights`]) and biome weights `bw`
/// ([`biome_weights`]).
pub fn blend(p: &LookParams, tw: [f32; 4], bw: [f32; 3]) -> Look {
    let t = &p.times;
    let mut out = Look {
        grade: Vec3::ZERO,
        zenith: Vec3::ZERO,
        horizon: Vec3::ZERO,
        sun: Vec3::ZERO,
        fog: 0.0,
        height_fog: 0.0,
        exposure: 0.0,
        dust: 1.0,
    };
    for (l, w) in [&t.dawn, &t.noon, &t.dusk, &t.night].into_iter().zip(tw) {
        out.grade += v3(&l.grade) * w;
        out.zenith += v3(&l.zenith) * w;
        out.horizon += v3(&l.horizon) * w;
        out.sun += v3(&l.sun) * w;
        out.fog += l.fog * w;
        out.height_fog += l.height_fog * w;
        out.exposure += l.exposure * w;
    }
    // The biome on top, weaker by night.
    let keep = 1.0 - tw[3] * (1.0 - p.night_keep);
    let mut grade = Vec3::ZERO;
    let mut tint = Vec3::ZERO;
    let (mut fog, mut hfog, mut dust) = (0.0, 0.0, 0.0);
    for (b, w) in [Biome::Plains, Biome::RockyHills, Biome::Mesa]
        .into_iter()
        .zip(bw)
    {
        let l = p.biome(b);
        grade += v3(&l.grade) * w;
        tint += v3(&l.fog_tint) * w;
        fog += l.fog * w;
        hfog += l.height_fog * w;
        dust += l.dust * w;
    }
    let mix3 = |v: Vec3| Vec3::ONE + (v - Vec3::ONE) * keep;
    let mix = |v: f32| 1.0 + (v - 1.0) * keep;
    out.grade *= mix3(grade);
    out.horizon *= mix3(tint);
    out.fog *= mix(fog);
    out.height_fog *= mix(hfog);
    out.dust = dust;
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_data_matches_the_file() {
        assert_eq!(&generated(), LookParams::builtin());
    }

    #[test]
    fn time_weights_follow_the_sun() {
        let sum = |w: [f32; 4]| w.iter().sum::<f32>();
        let noon = time_weights(Vec3::new(0.2, 0.9, -0.3));
        assert!(noon[1] > 0.99 && (sum(noon) - 1.0).abs() < 1e-5);
        let dawn = time_weights(Vec3::new(0.95, 0.1, -0.2));
        assert!(dawn[0] > 0.9, "{dawn:?}");
        let dusk = time_weights(Vec3::new(-0.95, 0.1, -0.2));
        assert!(dusk[2] > 0.9, "{dusk:?}");
        let night = time_weights(Vec3::new(0.0, -0.6, -0.8));
        assert!(night[3] > 0.99);
        for y in -10..=10 {
            for x in [-1.0, 0.0, 1.0] {
                let w = time_weights(Vec3::new(x, y as f32 * 0.1, 0.3));
                assert!((sum(w) - 1.0).abs() < 1e-4 && w.iter().all(|v| *v >= 0.0));
            }
        }
    }

    #[test]
    fn a_biome_look_shows_by_day_and_fades_by_night() {
        let p = LookParams::builtin();
        let mesa = [0.0, 0.0, 1.0];
        let day = blend(p, [0.0, 1.0, 0.0, 0.0], mesa);
        assert_eq!(day.dust, p.biomes.mesa.dust);
        let noon = &p.times.noon;
        assert!((day.fog - noon.fog * p.biomes.mesa.fog).abs() < 1e-5);
        let night = blend(p, [0.0, 0.0, 0.0, 1.0], mesa);
        let n = &p.times.night;
        let want = n.fog * (1.0 + (p.biomes.mesa.fog - 1.0) * p.night_keep);
        assert!((night.fog - want).abs() < 1e-5);
    }

    #[test]
    fn biome_weights_sum_to_one() {
        let g = Generator::open_world(26);
        let w = biome_weights(&g, 300.0, -200.0, 90.0);
        assert!((w.iter().sum::<f32>() - 1.0).abs() < 1e-5);
    }
}
