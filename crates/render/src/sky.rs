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

/// Cells on a side of the cloud-shadow grid the CPU fills each frame.
pub const GRID: usize = 24;
/// The grid's cell, m: it covers 6 km around the camera.
pub const CELL_M: f32 = 250.0;

fn fract(x: f32) -> f32 {
    x - x.floor()
}

/// `hash21` in `common.wgsl`, bit for bit in the same order.
fn hash21(p: Vec2) -> f32 {
    let q = Vec2::new(fract(p.x * 123.34), fract(p.y * 456.21));
    let d = q.dot(q + Vec2::splat(45.32));
    let r = q + Vec2::splat(d);
    fract(r.x * r.y)
}

/// `noise2` in `common.wgsl`.
fn noise2(p: Vec2) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec2::splat(3.0) - 2.0 * f);
    let a = hash21(i);
    let b = hash21(i + Vec2::X);
    let c = hash21(i + Vec2::Y);
    let d = hash21(i + Vec2::ONE);
    let ab = a + (b - a) * u.x;
    let cd = c + (d - c) * u.x;
    ab + (cd - ab) * u.y
}

fn smoothstep(e0: f32, e1: f32, x: f32) -> f32 {
    let t = ((x - e0) / (e1 - e0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// `cloud_density` in `common.wgsl`: the cloud at layer point `p` (x, z)
/// with the pattern drifted by `drift`, `inv_scale` 1 / scale m.
pub fn cloud_density(p: Vec2, octaves: i32, drift: Vec2, inv_scale: f32, cover: f32) -> f32 {
    if cover < 0.001 {
        return 0.0;
    }
    let q = (p + drift) * inv_scale;
    let (mut n, mut amp, mut f, mut norm) = (0.0, 0.5, 1.0, 0.0);
    for i in 0..octaves {
        n += amp * noise2(q * f + Vec2::new(i as f32 * 17.3, i as f32 * 7.1));
        norm += amp;
        amp *= 0.5;
        f *= 2.03;
    }
    let n = n / norm;
    let cut = 1.0 - cover;
    smoothstep(cut - 0.08, cut + 0.22, n)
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
    /// No clouds until the game sets a cover: the open world does
    /// (`data/sky.ron`, then the weather); missions keep their clear sky.
    fn default() -> Self {
        Self {
            cover: 0.0,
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

impl SkyState {
    /// The cloud-shadow grid around `eye` (local) for sunlight along `sun`
    /// (unit, towards the sun): [`GRID`]² values of the sunlight left past
    /// the clouds, packed four to a `vec4`, and (origin x, origin z,
    /// 1 / cell, cells on a side). The origin snaps to whole cells so the
    /// grid does not swim as the camera moves.
    pub fn shadow_grid(&self, eye: glam::Vec3, sun: glam::Vec3) -> ShadowGrid {
        let p = SkyParams::builtin();
        let mut cells = [[1.0f32; 4]; GRID * GRID / 4];
        let half = GRID as f32 * CELL_M * 0.5;
        let origin = Vec2::new(
            ((eye.x - half) / CELL_M).floor() * CELL_M,
            ((eye.z - half) / CELL_M).floor() * CELL_M,
        );
        if self.cover >= 0.001 && sun.y >= 0.02 {
            // Where the ray from the ground to the sun meets the layer.
            let lean = Vec2::new(sun.x, sun.z) * (p.base_m / sun.y);
            for j in 0..GRID {
                for i in 0..GRID {
                    let c = origin + (Vec2::new(i as f32, j as f32) + 0.5) * CELL_M;
                    let d = cloud_density(c + lean, 2, self.drift, 1.0 / p.scale_m, self.cover);
                    let k = j * GRID + i;
                    cells[k / 4][k % 4] = 1.0 - p.shadow * d;
                }
            }
        }
        ShadowGrid {
            cells,
            at: [origin.x, origin.y, 1.0 / CELL_M, GRID as f32],
        }
    }
}

/// [`SkyState::shadow_grid`]'s result.
pub(crate) struct ShadowGrid {
    pub cells: [[f32; 4]; GRID * GRID / 4],
    pub at: [f32; 4],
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
        let mut s = SkyState {
            cover: p.cover,
            drift: Vec2::ZERO,
        };
        s.advance(Vec2::X, 4.0, 10.0);
        let r = s.raw(0.0);
        assert!((r[1][0] - 40.0 * p.drift).abs() < 1e-3);
        assert!(r[1][1].abs() < 1e-6);
        assert_eq!(r[0][1], p.base_m);
    }

    #[test]
    fn the_shadow_grid_is_clear_at_night_and_shades_by_day() {
        let s = SkyState {
            cover: 0.6,
            drift: Vec2::ZERO,
        };
        let night = s.shadow_grid(glam::Vec3::ZERO, glam::Vec3::new(0.0, -0.3, 0.95));
        assert!(night.cells.iter().flatten().all(|v| *v == 1.0));
        let day = s.shadow_grid(glam::Vec3::ZERO, glam::Vec3::Y);
        let p = SkyParams::builtin();
        assert!(day.cells.iter().flatten().any(|v| *v < 1.0));
        assert!(
            day.cells
                .iter()
                .flatten()
                .all(|v| *v >= 1.0 - p.shadow - 1e-5)
        );
        assert_eq!(day.at[3], GRID as f32);
    }

    #[test]
    fn noise_matches_the_shader_formula() {
        // Corners of the lattice give their hashes exactly.
        let p = Vec2::new(3.0, 5.0);
        assert!((noise2(p) - hash21(p)).abs() < 1e-6);
        assert!((0.0..1.0).contains(&hash21(Vec2::new(12.5, -7.25))));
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
