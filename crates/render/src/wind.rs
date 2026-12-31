//! The wind (FATE-128 motion): one global field the vertex shaders read for
//! tree sway, branch and leaf flutter and grass waving (`wind.wgsl`). The
//! game sets a [`Wind`] (from the weather state, or `data/wind.ron`'s
//! default); the renderer moves the gust pattern downwind with it each
//! [`crate::Renderer::update`]. Cosmetic only: nothing here reaches the
//! simulation.

use glam::Vec2;
use serde::Deserialize;

/// The wind at one moment.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Wind {
    /// Bearing the wind blows towards, degrees: 0 towards −Z, 90 towards +X.
    pub dir_deg: f32,
    /// Mean speed, m/s.
    pub speed_mps: f32,
    /// Gust strength: 0 none, 1 doubling the speed at a gust's peak.
    pub gust: f32,
}

impl Wind {
    /// A wind blowing along `dir` (x, z on the ground plane; need not be
    /// unit) at `speed_mps`, as the weather state gives it.
    pub fn along(dir: Vec2, speed_mps: f32, gust: f32) -> Self {
        let d = dir.normalize_or(Vec2::X);
        Self {
            dir_deg: d.x.atan2(-d.y).to_degrees(),
            speed_mps,
            gust,
        }
    }

    /// The unit direction it blows towards, (x, z).
    pub fn dir(&self) -> Vec2 {
        let a = self.dir_deg.to_radians();
        Vec2::new(a.sin(), -a.cos())
    }
}

/// The whole of `data/wind.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WindParams {
    /// File format version.
    pub version: u32,
    /// The wind when no weather state sets one.
    pub default: Wind,
    /// The speed at which a plant bends by its species' `sway_m`, m/s.
    pub ref_speed_mps: f32,
    /// The share of that bend kept swaying with no wind.
    pub idle: f32,
    /// How much of the bend is a steady lean downwind (0..1).
    pub lean: f32,
    /// Gust patch size, m.
    pub gust_scale_m: f32,
    /// Gusts travel downwind at the wind speed times this.
    pub gust_speed_scale: f32,
    /// Branch and leaf flutter 1 m from the trunk at the top of a 10 m tree
    /// in the reference wind, m.
    pub flutter_m: f32,
    /// Flutter frequency, Hz.
    pub flutter_hz: f32,
    /// Speeds are clamped to this, m/s.
    pub max_speed_mps: f32,
}

/// `data/wind.ron`, compiled in.
pub const WIND_RON: &str = include_str!("../../../data/wind.ron");

/// The most a plant's bend grows over its reference bend: the square of
/// the speed over the reference speed is clamped to this, so a gale bends a
/// tree hard without folding it flat.
pub const MAX_FORCE: f32 = 6.0;

/// The gust pattern's offset wraps at this many metres (f32 precision).
const TRAVEL_WRAP_M: f32 = 100_000.0;

impl WindParams {
    /// Parses and validates a wind file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: WindParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        if p.ref_speed_mps <= 0.0 || p.gust_scale_m <= 0.0 || p.max_speed_mps <= 0.0 {
            return Err("ref_speed_mps, gust_scale_m and max_speed_mps must be positive".into());
        }
        if !(0.0..=1.0).contains(&p.idle) || !(0.0..=1.0).contains(&p.lean) {
            return Err("idle and lean must be in 0..=1".into());
        }
        if p.flutter_m < 0.0 || p.flutter_hz < 0.0 || p.gust_speed_scale < 0.0 {
            return Err("flutter and gust speed must not be negative".into());
        }
        if p.default.speed_mps < 0.0 || !(0.0..=1.0).contains(&p.default.gust) {
            return Err("default: speed must not be negative, gust in 0..=1".into());
        }
        Ok(p)
    }

    /// The compiled-in table.
    pub fn builtin() -> &'static WindParams {
        static T: std::sync::OnceLock<WindParams> = std::sync::OnceLock::new();
        T.get_or_init(|| WindParams::parse(WIND_RON).expect("data/wind.ron is valid"))
    }
}

/// The renderer's wind: the current [`Wind`] and how far its gusts have
/// travelled.
#[derive(Clone, Debug)]
pub(crate) struct WindState {
    pub wind: Wind,
    /// The gust pattern's offset downwind, m (x, z).
    travel: Vec2,
}

impl Default for WindState {
    fn default() -> Self {
        Self {
            wind: WindParams::builtin().default,
            travel: Vec2::ZERO,
        }
    }
}

impl WindState {
    /// Moves the gust pattern on by `dt` seconds of wind.
    pub fn advance(&mut self, dt: f32) {
        let p = WindParams::builtin();
        let speed = self.wind.speed_mps.clamp(0.0, p.max_speed_mps);
        self.travel += self.wind.dir() * speed * p.gust_speed_scale * dt.max(0.0);
        if self.travel.abs().max_element() > TRAVEL_WRAP_M {
            self.travel = Vec2::ZERO;
        }
    }

    /// The three `vec4`s `wind.wgsl` reads at renderer time `time`:
    /// (dir x, dir z, speed over the reference, gust),
    /// (idle, lean, 1 / gust size, flutter m),
    /// (gust offset x, z, flutter rad/s, time).
    pub fn raw(&self, time: f32) -> [[f32; 4]; 3] {
        let p = WindParams::builtin();
        let d = self.wind.dir();
        let s = self.wind.speed_mps.clamp(0.0, p.max_speed_mps) / p.ref_speed_mps;
        [
            [d.x, d.y, s, self.wind.gust.clamp(0.0, 1.0)],
            [p.idle, p.lean, 1.0 / p.gust_scale_m, p.flutter_m],
            [
                self.travel.x,
                self.travel.y,
                p.flutter_hz * std::f32::consts::TAU,
                time,
            ],
        ]
    }
}

/// How hard the wind pushes a plant (the bend over its reference bend) at
/// `speed_over_ref` times the reference speed, as `wind.wgsl` computes it:
/// the square of the speed, never under `idle`, at most [`MAX_FORCE`].
pub fn force(speed_over_ref: f32, idle: f32) -> f32 {
    (speed_over_ref * speed_over_ref).clamp(idle, MAX_FORCE)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_parses() {
        let p = WindParams::builtin();
        assert!(p.default.speed_mps > 0.0);
    }

    #[test]
    fn bearing_round_trips() {
        for deg in [0.0f32, 45.0, 90.0, 135.0, -90.0, 170.0] {
            let w = Wind {
                dir_deg: deg,
                speed_mps: 3.0,
                gust: 0.2,
            };
            let back = Wind::along(w.dir(), 3.0, 0.2);
            assert!((back.dir() - w.dir()).length() < 1e-5, "{deg}");
        }
        // 0 blows towards −Z and 90 towards +X, as the sun azimuth.
        let n = Wind::along(Vec2::new(0.0, -1.0), 1.0, 0.0);
        assert!(n.dir_deg.abs() < 1e-4);
        let e = Wind::along(Vec2::X, 1.0, 0.0);
        assert!((e.dir_deg - 90.0).abs() < 1e-4);
    }

    #[test]
    fn force_grows_with_speed_and_is_clamped() {
        let p = WindParams::builtin();
        assert_eq!(force(0.0, p.idle), p.idle);
        assert!((force(1.0, p.idle) - 1.0).abs() < 1e-6);
        assert!(force(2.0, p.idle) > force(1.5, p.idle));
        assert_eq!(force(10.0, p.idle), MAX_FORCE);
    }

    #[test]
    fn gusts_travel_downwind() {
        let mut s = WindState {
            wind: Wind {
                dir_deg: 90.0,
                speed_mps: 5.0,
                gust: 0.5,
            },
            travel: Vec2::ZERO,
        };
        s.advance(2.0);
        let p = WindParams::builtin();
        let raw = s.raw(1.0);
        assert!((raw[2][0] - 10.0 * p.gust_speed_scale).abs() < 1e-3);
        assert!(raw[2][1].abs() < 1e-3);
        assert!((raw[0][2] - 5.0 / p.ref_speed_mps).abs() < 1e-6);
        assert_eq!(raw[2][3], 1.0);
    }

    #[test]
    fn speeds_are_clamped() {
        let p = WindParams::builtin();
        let s = WindState {
            wind: Wind {
                dir_deg: 0.0,
                speed_mps: 500.0,
                gust: 3.0,
            },
            travel: Vec2::ZERO,
        };
        let raw = s.raw(0.0);
        assert!((raw[0][2] - p.max_speed_mps / p.ref_speed_mps).abs() < 1e-5);
        assert_eq!(raw[0][3], 1.0);
    }
}
