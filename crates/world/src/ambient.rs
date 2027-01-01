//! Ambient life of the open world (FATE-128): the parameters of the client's
//! dust, leaves, birds and night glow (`data/ambient.ron`), and where the
//! birds circle. The effects themselves are the client's alone and never
//! reach the simulation; this crate only holds their data (parsed natively,
//! generated as code on wasm32 like the foliage) and the one query on the
//! world they need, [`high_ground`].

use std::sync::OnceLock;

use fate_core::Vec2;
use serde::Deserialize;

use crate::worldgen::Generator;

/// `dust` in `data/ambient.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DustParams {
    /// Motes per second at full density.
    pub rate_per_s: f32,
    /// Around the camera, m.
    pub radius_m: f32,
    /// Up to this above the ground, m.
    pub height_m: f32,
    /// Wind speed, m/s.
    pub wind_mps: f32,
    /// Size range, m.
    pub size_min_m: f32,
    /// See `size_min_m`.
    pub size_max_m: f32,
    /// Lifetime range, s.
    pub life_min_s: f32,
    /// See `life_min_s`.
    pub life_max_s: f32,
    /// Linear RGBA over the plains.
    pub plains: Vec<f32>,
    /// Over rocky hills.
    pub rocky: Vec<f32>,
    /// Over mesas.
    pub mesa: Vec<f32>,
}

/// `leaves` in `data/ambient.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LeafParams {
    /// Leaves per second at full density.
    pub rate_per_s: f32,
    /// Around the camera, m.
    pub radius_m: f32,
    /// Up to this above the ground, m.
    pub height_m: f32,
    /// How fast they fall, m/s.
    pub fall_mps: f32,
    /// Size range, m.
    pub size_min_m: f32,
    /// See `size_min_m`.
    pub size_max_m: f32,
    /// Lifetime range, s.
    pub life_min_s: f32,
    /// See `life_min_s`.
    pub life_max_s: f32,
    /// Linear RGBA, one of two.
    pub color_a: Vec<f32>,
    /// See `color_a`.
    pub color_b: Vec<f32>,
}

/// `birds` in `data/ambient.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BirdParams {
    /// Flocks at full density.
    pub flocks: u32,
    /// Birds per flock.
    pub per_flock_min: u32,
    /// See `per_flock_min`.
    pub per_flock_max: u32,
    /// How far from the camera high ground is looked for, m.
    pub search_m: f32,
    /// How much higher than the mean ground around it must be, m.
    pub min_rise_m: f32,
    /// Height over it, m.
    pub height_min_m: f32,
    /// See `height_min_m`.
    pub height_max_m: f32,
    /// Circle radius, m.
    pub radius_min_m: f32,
    /// See `radius_min_m`.
    pub radius_max_m: f32,
    /// Flight speed, m/s.
    pub speed_mps: f32,
    /// Wing beats per second.
    pub flap_hz: f32,
    /// Wingspan, m.
    pub wingspan_m: f32,
}

/// `glow` in `data/ambient.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GlowParams {
    /// Lights per second at full density and full night.
    pub rate_per_s: f32,
    /// Around the camera, m.
    pub radius_m: f32,
    /// Up to this above the ground, m.
    pub height_m: f32,
    /// Lifetime range, s.
    pub life_min_s: f32,
    /// See `life_min_s`.
    pub life_max_s: f32,
    /// Size, m.
    pub size_m: f32,
    /// Fireflies (plains), HDR linear RGB.
    pub fireflies: Vec<f32>,
    /// Spores (rocky hills, mesas), HDR linear RGB.
    pub spores: Vec<f32>,
    /// Night starts as the sun's direction falls below this y...
    pub from_sun: f32,
    /// ...and is full below this.
    pub full_sun: f32,
}

/// `moments` in `data/ambient.ron`: the landmarks' lighting moments
/// ([`crate::landmarks::LandmarkMoment`]).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MomentParams {
    /// Moments play within this of the camera, m.
    pub range_m: f32,
    /// Smoke wisps per second at full density.
    pub smoke_rate_per_s: f32,
    /// How fast smoke rises, m/s.
    pub smoke_rise_mps: f32,
    /// Smoke size, m (start, end).
    pub smoke_size_m: Vec<f32>,
    /// Smoke lifetime range, s.
    pub smoke_life_s: Vec<f32>,
    /// Smoke colour, linear RGBA.
    pub smoke: Vec<f32>,
    /// A broken light's stutter steps per second.
    pub flicker_hz: f32,
    /// The share of steps it is lit.
    pub flicker_on: f32,
    /// Its glow, HDR linear RGB.
    pub flicker: Vec<f32>,
    /// Its glow's size, m.
    pub flicker_size_m: f32,
    /// Grit motes per second at full density.
    pub dust_rate_per_s: f32,
    /// Grit colour, linear RGBA.
    pub dust: Vec<f32>,
}

/// `data/ambient.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AmbientParams {
    /// Format version (1).
    pub version: u32,
    /// Wind-blown dust.
    pub dust: DustParams,
    /// Leaves.
    pub leaves: LeafParams,
    /// Birds over high ground.
    pub birds: BirdParams,
    /// Night glow.
    pub glow: GlowParams,
    /// The landmarks' lighting moments.
    pub moments: MomentParams,
}

impl AmbientParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: AmbientParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        for (name, c, n) in [
            ("dust.plains", &p.dust.plains, 4),
            ("dust.rocky", &p.dust.rocky, 4),
            ("dust.mesa", &p.dust.mesa, 4),
            ("leaves.color_a", &p.leaves.color_a, 4),
            ("leaves.color_b", &p.leaves.color_b, 4),
            ("glow.fireflies", &p.glow.fireflies, 3),
            ("glow.spores", &p.glow.spores, 3),
            ("moments.smoke_size_m", &p.moments.smoke_size_m, 2),
            ("moments.smoke_life_s", &p.moments.smoke_life_s, 2),
            ("moments.smoke", &p.moments.smoke, 4),
            ("moments.flicker", &p.moments.flicker, 3),
            ("moments.dust", &p.moments.dust, 4),
        ] {
            if c.len() != n {
                return Err(format!("{name}: {n} values expected"));
            }
        }
        if p.birds.per_flock_min > p.birds.per_flock_max || p.glow.full_sun >= p.glow.from_sun {
            return Err("bad bird or glow ranges".into());
        }
        Ok(p)
    }

    /// The compiled-in file (generated as code on wasm32).
    pub fn builtin() -> &'static AmbientParams {
        static P: OnceLock<AmbientParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                AmbientParams::parse(include_str!("../../../data/ambient.ron"))
                    .expect("data/ambient.ron is valid")
            }
        })
    }
}

/// `data/ambient.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated() -> AmbientParams {
    include!(concat!(env!("OUT_DIR"), "/ambient_data.rs"))
}

/// Grid step of the high-ground search, m.
const SEARCH_STEP_M: f32 = 40.0;

/// Up to `n` points of high ground within `search_m` of `at`, each at least
/// `min_rise_m` above the mean ground of the search and `2 × SEARCH_STEP_M`
/// from the others, highest first: hilltops for the birds to circle, the
/// same whether the camera is in the valley or on the hill. The search is on
/// a grid snapped to the world, so it does not wander as the camera moves.
/// Empty on flat ground.
pub fn high_ground(
    g: &Generator,
    at: Vec2,
    search_m: f32,
    min_rise_m: f32,
    n: usize,
) -> Vec<(Vec2, f32)> {
    let k = (search_m / SEARCH_STEP_M).ceil() as i32;
    let (gx, gz) = (
        (at.x / SEARCH_STEP_M).round() as i32,
        (at.y / SEARCH_STEP_M).round() as i32,
    );
    let mut all: Vec<(Vec2, f32)> = Vec::new();
    for dz in -k..=k {
        for dx in -k..=k {
            let p = Vec2::new((gx + dx) as f32, (gz + dz) as f32) * SEARCH_STEP_M;
            if (p - at).length() <= search_m {
                all.push((p, g.column(p.x, p.y).height));
            }
        }
    }
    let base = all.iter().map(|c| c.1).sum::<f32>() / all.len().max(1) as f32;
    let mut cand: Vec<(Vec2, f32)> = all
        .into_iter()
        .filter(|c| c.1 - base >= min_rise_m)
        .collect();
    cand.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.x.total_cmp(&b.0.x)));
    let mut out: Vec<(Vec2, f32)> = Vec::new();
    for c in cand {
        if out.len() == n {
            break;
        }
        if out
            .iter()
            .all(|o| (o.0 - c.0).length() >= 2.0 * SEARCH_STEP_M)
        {
            out.push(c);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_data_matches_the_file() {
        assert_eq!(&generated(), AmbientParams::builtin());
    }

    #[test]
    fn high_ground_is_higher_and_apart() {
        let g = Generator::open_world(26);
        let at = Vec2::new(300.0, -600.0);
        let hills = high_ground(&g, at, 400.0, 10.0, 3);
        let lowest = hills.iter().map(|h| h.1).fold(f32::MAX, f32::min);
        assert!(hills.is_empty() || lowest > g.column(at.x, at.y).height - 200.0);
        for (i, (p, h)) in hills.iter().enumerate() {
            assert!(h.is_finite());
            assert!((*p - at).length() <= 400.0);
            for (q, _) in &hills[..i] {
                assert!((*p - *q).length() >= 2.0 * SEARCH_STEP_M);
            }
        }
    }
}
