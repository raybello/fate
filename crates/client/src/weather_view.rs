//! Weather in the open world (FATE-160), the client's alone: dust storms
//! over the rocky hills and mesas, light rain over the plains, and clear
//! spells between, on a schedule drawn from the world seed
//! (`fate_world::weather`, tuned in `data/weather.ron`).
//!
//! Each frame the view reads the schedule over the biome under the camera,
//! eases towards it, and hands the renderer a [`WeatherLook`]: thicker fog
//! in the storm's colour, a dimmer sun, the grade's tint, and how wet the
//! ground is (the lit and terrain shaders darken it, make it glossy and
//! pool puddles). Storm puffs, grit streaks and rain drops are bursts into
//! the renderer's particle pools around the camera, scaled by the preset's
//! `ambient_density` and capped to a share of the pool.
//!
//! Online, the schedule runs on the server's clock, so every player in a
//! match sees the same weather; offline on the scene's own. Nothing reaches
//! the simulation, so no replay or golden moves. Draws come from a counter,
//! not the clock, so captures are the same every run.

use fate_core::{Vec3, WorldOrigin, WorldPos};
use fate_game::foliage::Foliage;
use fate_render::particles::{Blend, ParticleBurst, ParticleShape};
use fate_render::{GraphicsTable, Renderer, WeatherLook};
use fate_world::voxel::I64Vec3;
use fate_world::weather::{Sky, WeatherKind, WeatherParams, sky_at, soak};

/// Seconds between bursts.
const BURST_S: f64 = 0.1;

/// The weather and its state.
#[derive(Default)]
pub struct WeatherView {
    /// Seconds on the scene's own clock (offline).
    t: f64,
    since_burst: f64,
    seed: u32,
    /// The eased weather.
    sky: Option<Sky>,
    /// How wet the ground is, 0 to 1.
    pub wet: f32,
    /// Weather held instead of the schedule (`--weather`, `?weather=`), at
    /// full strength.
    pub forced: Option<WeatherKind>,
    /// Turned off (captures' before frames, `weather=off`).
    pub hidden: bool,
    /// Particles emitted last frame.
    pub emitted: u32,
    /// Last frame's dust and rain strength (stats and captures).
    pub dust: f32,
    /// See `dust`.
    pub rain: f32,
}

fn rgba(v: &[f32], a: f32) -> [f32; 4] {
    [v[0], v[1], v[2], v[3] * a]
}

fn vec3(v: &[f32]) -> Vec3 {
    Vec3::new(v[0], v[1], v[2])
}

/// A small hash to a 0..1 value.
fn hash01(a: u32, b: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

impl WeatherView {
    /// Parses a `weather` option: `clear`, `dust`, `rain`, `off`, or
    /// anything else for the schedule.
    pub fn set_option(&mut self, v: &str) {
        self.hidden = v == "off";
        self.forced = WeatherKind::parse(v);
        self.sky = None;
    }

    /// The look for `sky` and `wet`.
    pub fn look(p: &WeatherParams, sky: &Sky, wet: f32) -> WeatherLook {
        let (d, r) = (&p.dust, &p.rain);
        let puddle = ((wet - r.puddle_from) / (1.0 - r.puddle_from)).clamp(0.0, 1.0);
        let grade =
            Vec3::ONE.lerp(vec3(&d.grade), sky.dust) * Vec3::ONE.lerp(vec3(&r.grade), sky.rain);
        WeatherLook {
            dust: sky.dust,
            dust_fog_per_m: d.fog_per_m,
            dust_color: vec3(&d.color),
            dust_sun_dim: d.sun_dim,
            overcast: sky.rain * r.overcast,
            cloud_color: vec3(&r.cloud),
            cloud_sun_dim: r.sun_dim / r.overcast.max(1e-3),
            cloud_fog_per_m: r.fog_per_m / r.overcast.max(1e-3),
            wet,
            puddles: r.puddles * puddle * puddle * (3.0 - 2.0 * puddle),
            rain: sky.rain,
            grade,
        }
    }

    /// Advances the weather by `dt` around `eye` (local), sets the
    /// renderer's look and emits this frame's particles. `clock_s` is the
    /// match's clock online; offline the scene's own runs.
    pub fn frame(
        &mut self,
        r: &mut Renderer,
        app: &fate_core::App,
        eye: Vec3,
        dt: f64,
        clock_s: Option<f64>,
    ) {
        self.emitted = 0;
        let Some(foliage) = app.world.get_resource::<Foliage>() else {
            r.weather = WeatherLook::default();
            return;
        };
        if self.hidden {
            r.weather = WeatherLook::default();
            self.dust = 0.0;
            self.rain = 0.0;
            return;
        }
        let p = WeatherParams::builtin();
        let g = &foliage.generator;
        self.t += dt;
        let t = clock_s.unwrap_or(self.t);
        let origin = *app.world.resource::<WorldOrigin>();
        let at = origin.to_world(eye);
        let at = at.chunk.as_vec3() * fate_core::CHUNK_SIZE + at.local;
        let col = g.column(at.x, at.z);
        let want = match self.forced {
            None => sky_at(p, g.seed, t, col.biome),
            Some(k) => Sky {
                dust: f32::from(k == WeatherKind::Dust),
                rain: f32::from(k == WeatherKind::Rain),
                wind: sky_at(p, g.seed, t, col.biome).wind,
            },
        };
        let dt32 = dt as f32;
        let sky = match self.sky {
            // The first frame starts in the weather, soaked if it rains.
            None => {
                self.wet = want.rain;
                want
            }
            Some(s) => {
                let k = 1.0 - (-dt32 / p.follow_s).exp();
                let wind = s.wind.lerp(want.wind, k).normalize_or(want.wind);
                Sky {
                    dust: s.dust + (want.dust - s.dust) * k,
                    rain: s.rain + (want.rain - s.rain) * k,
                    wind,
                }
            }
        };
        self.sky = Some(sky);
        if self.forced == Some(WeatherKind::Rain) {
            self.wet = 1.0;
        } else {
            self.wet = soak(&p.rain, self.wet, sky.rain, dt32);
        }
        self.dust = sky.dust;
        self.rain = sky.rain;
        r.weather = Self::look(p, &sky, self.wet);

        self.since_burst += dt;
        if self.since_burst < BURST_S {
            return;
        }
        let span = self.since_burst as f32;
        self.since_burst = 0.0;
        let density = GraphicsTable::builtin().preset(r.preset()).ambient_density;
        if density <= 0.0 || (sky.dust < 0.02 && sky.rain < 0.02) {
            return;
        }
        let ground = origin
            .to_local(WorldPos::new(
                I64Vec3::ZERO,
                Vec3::new(at.x, col.height, at.z),
            ))
            .y;
        // The camera may fly high in the orbit view: weather stays near
        // the ground under it, or around the eye when that is lower.
        let base = Vec3::new(eye.x, ground.max(eye.y - 30.0), eye.z);
        let wind = Vec3::new(sky.wind.x, 0.0, sky.wind.y);
        let (d, rp) = (&p.dust, &p.rain);
        // Live particles are about rate × mean life; keep the weather's
        // under its share of the pool.
        let mean = |v: &[f32]| 0.5 * (v[0] + v[1]);
        let live = sky.dust
            * (d.puffs_per_s * mean(&d.puff_life_s) + d.streaks_per_s * mean(&d.streak_life_s))
            + sky.rain * rp.drops_per_s * mean(&rp.drop_life_s);
        let cap = p.max_pool_share * r.particle_pool_size() as f32;
        let scale = density * (cap / (live * density).max(1.0)).min(1.0);
        let mut seed = self.seed;
        let mut emit = |r: &mut Renderer, rate: f32, b: ParticleBurst| {
            let want = rate * scale * span;
            seed = seed.wrapping_add(1);
            let n = want.floor() as u32 + u32::from(hash01(seed, 11) < want.fract());
            if n > 0 {
                r.emit_particles(&ParticleBurst {
                    count: n,
                    seed,
                    ..b
                });
            }
            n
        };
        if sky.dust >= 0.02 {
            let s = sky.dust;
            // Upwind of the camera, so the puffs blow through the view.
            let up = base - wind * (d.radius_m * 0.6);
            self.emitted += emit(
                r,
                d.puffs_per_s * s,
                ParticleBurst {
                    origin: up + Vec3::Y * (d.height_m * 0.45),
                    spread: Vec3::new(d.radius_m, d.height_m * 0.45, d.radius_m),
                    velocity: wind * d.wind_mps + Vec3::Y * 0.3,
                    velocity_jitter: d.wind_mps * 0.2,
                    lifetime: (d.puff_life_s[0], d.puff_life_s[1]),
                    size: (d.puff_size_m[0], d.puff_size_m[1]),
                    color_start: rgba(&d.puff_color, s),
                    color_end: rgba(&d.puff_color, 0.0),
                    gravity: 0.0,
                    drag: 0.05,
                    blend: Blend::Alpha,
                    shape: ParticleShape::Soft,
                    spin: 0.4,
                    ..Default::default()
                },
            );
            self.emitted += emit(
                r,
                d.streaks_per_s * s,
                ParticleBurst {
                    origin: up + Vec3::Y * (d.height_m * 0.35),
                    spread: Vec3::new(d.radius_m * 0.8, d.height_m * 0.35, d.radius_m * 0.8),
                    velocity: wind * (d.wind_mps * 1.4) + Vec3::Y * 0.5,
                    velocity_jitter: d.wind_mps * 0.15,
                    lifetime: (d.streak_life_s[0], d.streak_life_s[1]),
                    size: (d.streak_size_m[0], d.streak_size_m[1]),
                    color_start: rgba(&d.streak_color, s),
                    color_end: rgba(&d.streak_color, 0.0),
                    gravity: 0.3,
                    drag: 0.02,
                    blend: Blend::Alpha,
                    shape: ParticleShape::Streak,
                    spin: 0.0,
                    ..Default::default()
                },
            );
        }
        if sky.rain >= 0.02 {
            let s = sky.rain;
            // Drops start above the camera, a little upwind, and reach the
            // ground about when they die.
            let fall = rp.fall_mps;
            let drift = wind * 1.5;
            self.emitted += emit(
                r,
                rp.drops_per_s * s,
                ParticleBurst {
                    origin: base - drift * 0.6 + Vec3::Y * (rp.height_m * 0.6),
                    spread: Vec3::new(rp.radius_m, rp.height_m * 0.4, rp.radius_m),
                    velocity: drift - Vec3::Y * fall,
                    velocity_jitter: 0.3,
                    lifetime: (rp.drop_life_s[0], rp.drop_life_s[1]),
                    size: (rp.drop_size_m[0], rp.drop_size_m[1]),
                    color_start: rgba(&rp.drop_color, 1.0),
                    color_end: rgba(&rp.drop_color, 0.6),
                    gravity: 0.0,
                    drag: 0.0,
                    blend: Blend::Alpha,
                    shape: ParticleShape::Streak,
                    spin: 0.0,
                    ..Default::default()
                },
            );
        }
        self.seed = seed;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clear_sky_and_dry_ground_look_like_no_weather() {
        let p = WeatherParams::builtin();
        let l = WeatherView::look(p, &Sky::CLEAR, 0.0);
        assert!(l.is_clear());
    }

    #[test]
    fn puddles_only_on_soaked_ground() {
        let p = WeatherParams::builtin();
        let rain = Sky {
            rain: 1.0,
            ..Sky::CLEAR
        };
        assert_eq!(
            WeatherView::look(p, &rain, p.rain.puddle_from * 0.9).puddles,
            0.0
        );
        let full = WeatherView::look(p, &rain, 1.0);
        assert!((full.puddles - p.rain.puddles).abs() < 1e-6);
        assert!((full.overcast - p.rain.overcast).abs() < 1e-6);
    }
}
