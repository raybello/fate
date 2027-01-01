//! The sky (FATE-128): a drifting 2.5D cloud layer lit by the sun and the
//! moon (a layer `base_m` above the camera), with drifting cloud shadows on the ground (`cloud_shadow` in
//! `common.wgsl`, which the volumetric pass can read for shafts), stars at
//! night and the moon's phase (`sky.wgsl`). Tuned in `data/sky.ron`; the
//! weather sets the cover ([`crate::Renderer::set_cloud_cover`]). The sky's
//! colours stay the lighting's. Cosmetic only.

use glam::Vec2;
use serde::Deserialize;

/// The whole of `data/sky.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SkyParams {
    /// File format version.
    pub version: u32,
    /// Cloud cover until the weather sets it, 0..1.
    pub cover: f32,
    /// Cloud layer height above the camera's ground, m.
    pub base_m: f32,
    /// Largest cloud feature, m.
    pub scale_m: f32,
    /// Clouds drift along the wind at its speed times this.
    pub drift: f32,
    /// Opacity of the thickest cloud.
    pub opacity: f32,
    /// Sunlight a thick cloud blocks on the ground, 0..1.
    pub shadow: f32,
    /// Star brightness on a clear night.
    pub stars: f32,
    /// Share of sky cells with a star.
    pub density: f32,
}

/// `data/sky.ron`, compiled in.
pub const SKY_RON: &str = include_str!("../../../data/sky.ron");

impl SkyParams {
    /// Parses and validates a sky file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: SkyParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        for (name, v) in [
            ("cover", p.cover),
            ("opacity", p.opacity),
            ("shadow", p.shadow),
            ("density", p.density),
        ] {
            if !(0.0..=1.0).contains(&v) {
                return Err(format!("{name} must be in 0..=1"));
            }
        }
        if p.base_m <= 0.0 || p.scale_m <= 0.0 || p.drift < 0.0 || p.stars < 0.0 {
            return Err("base_m and scale_m must be positive, drift and stars not negative".into());
        }
        Ok(p)
    }

    /// The compiled-in table.
    pub fn builtin() -> &'static SkyParams {
        static T: std::sync::OnceLock<SkyParams> = std::sync::OnceLock::new();
        T.get_or_init(|| SkyParams::parse(SKY_RON).expect("data/sky.ron is valid"))
    }
}

/// The cloud pattern's offset wraps at this many metres (f32 precision).
const DRIFT_WRAP_M: f32 = 1.0e6;

/// The renderer's sky: cloud cover and how far the clouds have drifted.
#[derive(Clone, Debug)]
pub(crate) struct SkyState {
    pub cover: f32,
    drift: Vec2,
}

impl Default for SkyState {
    fn default() -> Self {
        Self {
            cover: SkyParams::builtin().cover,
            drift: Vec2::ZERO,
        }
    }
}

impl SkyState {
    /// Drifts the clouds along `wind_dir` (unit, x z) at `wind_mps` for
    /// `dt` seconds.
    pub fn advance(&mut self, wind_dir: Vec2, wind_mps: f32, dt: f32) {
        let p = SkyParams::builtin();
        self.drift += wind_dir * wind_mps * p.drift * dt.max(0.0);
        if self.drift.abs().max_element() > DRIFT_WRAP_M {
            self.drift = Vec2::ZERO;
        }
    }

    /// The three `vec4`s the shaders read, with the layer `base_m` above
    /// `eye_y` (the camera's local height):
    /// (cover, layer height y, 1 / scale, opacity),
    /// (drift x, drift z, stars, shadow),
    /// (star density, 0, 0, 0).
    pub fn raw(&self, eye_y: f32) -> [[f32; 4]; 3] {
        let p = SkyParams::builtin();
        [
            [
                self.cover.clamp(0.0, 1.0),
                eye_y + p.base_m,
                1.0 / p.scale_m,
                p.opacity,
            ],
            [self.drift.x, self.drift.y, p.stars, p.shadow],
            [p.density, 0.0, 0.0, 0.0],
        ]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_parses() {
        let p = SkyParams::builtin();
        assert!(p.base_m > 0.0);
    }

    #[test]
    fn clouds_drift_downwind_faster_than_the_wind() {
        let p = SkyParams::builtin();
        let mut s = SkyState::default();
        s.advance(Vec2::X, 4.0, 10.0);
        let r = s.raw(0.0);
        assert!((r[1][0] - 40.0 * p.drift).abs() < 1e-3);
        assert!(r[1][1].abs() < 1e-6);
        assert_eq!(r[0][1], p.base_m);
    }

    #[test]
    fn cover_is_clamped() {
        let s = SkyState {
            cover: 3.0,
            drift: Vec2::ZERO,
        };
        assert_eq!(s.raw(0.0)[0][0], 1.0);
    }
}
