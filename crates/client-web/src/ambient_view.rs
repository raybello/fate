//! Ambient life in the open world (FATE-128), the client's alone: dust the
//! wind blows past the camera, coloured by the biome under it; leaves in the
//! plains; birds circling over the high ground nearby by day; fireflies over
//! the plains and glowing spores over rocky ground and mesas by night.
//!
//! None of it reaches the simulation, so no replay or golden changes. The
//! dust, leaves and glow are bursts into the renderer's particle pools
//! (instanced billboards, moved by the vertex shader where the backend
//! allows); the birds are one small procedural mesh in three wing poses,
//! instanced. Everything is scaled by the preset's `ambient_density`
//! (`data/graphics.ron`) and tuned in `data/ambient.ron`. Draws come from a
//! counter, not the clock, so captures are the same every run.

use fate_core::{Mat4, Quat, Vec2, Vec3, WorldOrigin, WorldPos};
use fate_game::foliage::Foliage;
use fate_render::particles::{Blend, ParticleBurst, ParticleShape};
use fate_render::{Frame, GraphicsTable, MaterialDesc, MaterialId, MeshData, MeshId, Renderer};
use fate_world::ambient::{AmbientParams, high_ground};
use fate_world::voxel::I64Vec3;
use fate_world::worldgen::Biome;

/// Wing poses of the bird mesh.
const POSES: usize = 3;
/// Seconds between bursts of each effect.
const BURST_S: f64 = 0.1;
/// How often the high ground is looked for again, s, and how far the camera
/// may move before it is.
const SEARCH_S: f64 = 3.0;
const SEARCH_MOVE_M: f32 = 60.0;

/// One bird of a flock.
#[derive(Clone, Copy, Debug)]
struct Bird {
    radius: f32,
    height: f32,
    phase: f32,
    /// +1 anticlockwise, −1 clockwise.
    way: f32,
    flap: f32,
}

/// A flock over one hilltop.
#[derive(Clone, Debug)]
struct Flock {
    centre: Vec2,
    ground: f32,
    birds: Vec<Bird>,
}

/// The ambient effects and their state.
#[derive(Default)]
pub struct AmbientView {
    art: Option<([MeshId; POSES], MaterialId)>,
    t: f64,
    since_burst: f64,
    seed: u32,
    flocks: Vec<Flock>,
    searched: Option<(Vec2, f64)>,
    /// This frame's birds, by wing pose.
    birds: [Vec<Mat4>; POSES],
    /// Night, 0 to 1, last frame (for the stats and captures).
    pub night: f32,
    /// Particles emitted last frame.
    pub emitted: u32,
    /// Birds drawn last frame.
    pub bird_count: usize,
    /// Turned off (captures' before frames).
    pub hidden: bool,
    /// The dust rate's multiplier from the open world's look (biome dust);
    /// 0 is read as 1 (no look).
    pub dust_scale: f32,
}

/// A small hash to a 0..1 value.
fn hash01(a: u32, b: u32) -> f32 {
    let mut h = a.wrapping_mul(0x9e37_79b9) ^ b.wrapping_mul(0x85eb_ca6b);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    (h >> 8) as f32 / (1u32 << 24) as f32
}

/// The bird mesh with its wings at `lift` (tip height over span), double
/// sided: a narrow body and two swept wings, 1 m across, facing +X.
fn bird_mesh(lift: f32) -> MeshData {
    let positions = vec![
        // Body: nose, tail, and the wing roots.
        [0.22, 0.0, 0.0],
        [-0.25, 0.0, 0.0],
        [0.02, 0.0, 0.05],
        [0.02, 0.0, -0.05],
        // Wing tips, swept back.
        [-0.12, lift, 0.5],
        [-0.12, lift, -0.5],
    ];
    let indices = vec![0, 2, 1, 0, 1, 3, 2, 4, 1, 3, 1, 5];
    MeshData {
        normals: vec![[0.0, 1.0, 0.0]; positions.len()],
        uvs: vec![[0.5, 0.5]; positions.len()],
        positions,
        indices,
        ..Default::default()
    }
}

fn rgba(v: &[f32], a: f32) -> [f32; 4] {
    [v[0], v[1], v[2], v.get(3).copied().unwrap_or(1.0) * a]
}

impl AmbientView {
    /// Advances the effects by `dt` around `eye` (local) and emits this
    /// frame's particles.
    pub fn frame(&mut self, r: &mut Renderer, app: &fate_core::App, eye: Vec3, dt: f64) {
        self.emitted = 0;
        self.bird_count = 0;
        for b in &mut self.birds {
            b.clear();
        }
        let density = GraphicsTable::builtin().preset(r.preset()).ambient_density;
        let Some(foliage) = app.world.get_resource::<Foliage>() else {
            return;
        };
        if self.hidden || density <= 0.0 {
            return;
        }
        if self.art.is_none() {
            let poses = [0.18, 0.0, -0.16].map(|l| r.upload_mesh_double_sided(&bird_mesh(l)));
            let mat = r.upload_material(&MaterialDesc {
                roughness: 0.9,
                ..MaterialDesc::solid([0.025, 0.024, 0.026])
            });
            self.art = Some((poses, mat));
        }
        let p = AmbientParams::builtin();
        let g = &foliage.generator;
        let origin = *app.world.resource::<WorldOrigin>();
        self.t += dt;
        self.since_burst += dt;
        let at = origin.to_world(eye);
        let at = at.chunk.as_vec3() * fate_core::CHUNK_SIZE + at.local;
        let col = g.column(at.x, at.z);
        let ground = origin
            .to_local(WorldPos::new(
                I64Vec3::ZERO,
                Vec3::new(at.x, col.height, at.z),
            ))
            .y;
        let local = |x: f32, y: f32, z: f32| {
            origin.to_local(WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z)))
        };
        // Night from the sun's height.
        let sun_y = r.lighting.sun_dir.normalize_or_zero().y;
        let night =
            ((p.glow.from_sun - sun_y) / (p.glow.from_sun - p.glow.full_sun)).clamp(0.0, 1.0);
        self.night = night;
        // The wind turns slowly.
        let a = 0.6 + 0.35 * (self.t * 0.05).sin() as f32;
        let wind = Vec3::new(a.cos(), 0.0, a.sin());
        let centre = Vec3::new(eye.x, ground, eye.z);
        if self.since_burst >= BURST_S {
            let span = self.since_burst as f32;
            self.since_burst = 0.0;
            let emit = |r: &mut Renderer, rate: f32, b: ParticleBurst, seed: &mut u32| {
                // Whole particles from the rate; the remainder by a draw.
                let want = rate * density * span;
                *seed = seed.wrapping_add(1);
                let n = want.floor() as u32 + u32::from(hash01(*seed, 7) < want.fract());
                if n > 0 {
                    r.emit_particles(&ParticleBurst {
                        count: n,
                        seed: *seed,
                        ..b
                    });
                }
                n
            };
            let mut seed = self.seed;
            // Dust, coloured by the biome, as thick as the look says.
            let dust_scale = if self.dust_scale > 0.0 {
                self.dust_scale
            } else {
                1.0
            };
            let d = &p.dust;
            let c = match col.biome {
                Biome::Plains => &d.plains,
                Biome::RockyHills => &d.rocky,
                Biome::Mesa => &d.mesa,
            };
            self.emitted += emit(
                r,
                d.rate_per_s * (1.0 - 0.6 * night) * dust_scale,
                ParticleBurst {
                    origin: centre - wind * (d.radius_m * 0.4) + Vec3::Y * (d.height_m * 0.5),
                    spread: Vec3::new(d.radius_m, d.height_m * 0.5, d.radius_m),
                    velocity: wind * d.wind_mps + Vec3::Y * 0.1,
                    velocity_jitter: 0.5,
                    lifetime: (d.life_min_s, d.life_max_s),
                    size: (d.size_min_m, d.size_max_m),
                    color_start: rgba(c, 1.0),
                    color_end: rgba(c, 0.0),
                    gravity: 0.02,
                    drag: 0.4,
                    blend: Blend::Alpha,
                    shape: ParticleShape::Soft,
                    spin: 0.0,
                    ..Default::default()
                },
                &mut seed,
            );
            // Leaves in the plains, two colours.
            if col.biome == Biome::Plains {
                let l = &p.leaves;
                for (k, c) in [&l.color_a, &l.color_b].into_iter().enumerate() {
                    self.emitted += emit(
                        r,
                        l.rate_per_s * 0.5,
                        ParticleBurst {
                            origin: centre - wind * (l.radius_m * 0.4)
                                + Vec3::Y * (l.height_m * 0.6),
                            spread: Vec3::new(l.radius_m, l.height_m * 0.4, l.radius_m),
                            velocity: wind * (1.6 + k as f32 * 0.4) - Vec3::Y * l.fall_mps,
                            velocity_jitter: 0.8,
                            lifetime: (l.life_min_s, l.life_max_s),
                            size: (l.size_min_m, l.size_max_m),
                            color_start: rgba(c, 1.0),
                            color_end: rgba(c, 0.0),
                            gravity: 0.15,
                            drag: 0.9,
                            blend: Blend::Alpha,
                            shape: ParticleShape::Spark,
                            spin: 3.0,
                            ..Default::default()
                        },
                        &mut seed,
                    );
                }
            }
            // Night glow: fireflies over the plains, spores elsewhere.
            if night > 0.0 {
                let gl = &p.glow;
                let (c, rise) = if col.biome == Biome::Plains {
                    (&gl.fireflies, -0.03)
                } else {
                    (&gl.spores, -0.12)
                };
                let c = [c[0] * night, c[1] * night, c[2] * night];
                self.emitted += emit(
                    r,
                    gl.rate_per_s * night,
                    ParticleBurst {
                        origin: centre + Vec3::Y * (gl.height_m * 0.5 + 0.3),
                        spread: Vec3::new(gl.radius_m, gl.height_m * 0.5, gl.radius_m),
                        velocity: Vec3::ZERO,
                        velocity_jitter: 0.35,
                        lifetime: (gl.life_min_s, gl.life_max_s),
                        size: (gl.size_m, gl.size_m * 0.6),
                        color_start: [c[0], c[1], c[2], 1.0],
                        color_end: [c[0], c[1], c[2], 0.0],
                        gravity: rise,
                        drag: 1.2,
                        blend: Blend::Additive,
                        shape: ParticleShape::Soft,
                        spin: 0.0,
                        ..Default::default()
                    },
                    &mut seed,
                );
            }
            self.seed = seed;
        }
        // Birds over the high ground, by day.
        let day = 1.0 - night;
        let b = &p.birds;
        let flat = Vec2::new(at.x, at.z);
        let due = self
            .searched
            .is_none_or(|(pos, t)| self.t - t > SEARCH_S || (pos - flat).length() > SEARCH_MOVE_M);
        if due {
            let n = (b.flocks as f32 * density).round() as usize;
            let hills = high_ground(g, flat, b.search_m, b.min_rise_m, n);
            self.flocks = hills
                .into_iter()
                .map(|(c, h)| {
                    let key = (c.x as i32 as u32).wrapping_mul(31) ^ (c.y as i32 as u32);
                    let count = b.per_flock_min
                        + (hash01(key, 1) * (b.per_flock_max - b.per_flock_min + 1) as f32) as u32;
                    let birds = (0..count)
                        .map(|k| Bird {
                            radius: b.radius_min_m
                                + hash01(key, 10 + k) * (b.radius_max_m - b.radius_min_m),
                            height: b.height_min_m
                                + hash01(key, 40 + k) * (b.height_max_m - b.height_min_m),
                            phase: hash01(key, 70 + k) * core::f32::consts::TAU,
                            way: if hash01(key, 2) < 0.5 { 1.0 } else { -1.0 },
                            flap: hash01(key, 100 + k),
                        })
                        .collect();
                    Flock {
                        centre: c,
                        ground: h,
                        birds,
                    }
                })
                .collect();
            self.searched = Some((flat, self.t));
        }
        if day > 0.3 {
            let t = self.t as f32;
            for f in &self.flocks {
                for bird in &f.birds {
                    let w = b.speed_mps / bird.radius * bird.way;
                    let ang = bird.phase + w * t;
                    let (s, c) = ang.sin_cos();
                    let x = f.centre.x + c * bird.radius;
                    let z = f.centre.y + s * bird.radius;
                    let y = f.ground + bird.height + 1.5 * (t * 0.7 + bird.phase).sin();
                    // Along the circle: the derivative of the position.
                    let dir = Vec2::new(-s, c) * bird.way;
                    let yaw = (-dir.y).atan2(dir.x);
                    // Banked into the turn.
                    let rot = Quat::from_rotation_y(yaw) * Quat::from_rotation_x(-0.35 * bird.way);
                    let beat = (t * b.flap_hz + bird.flap).fract();
                    // Down-up-down: glide poses in between.
                    let pose = if beat < 0.33 {
                        0
                    } else if beat < 0.66 {
                        1
                    } else {
                        2
                    };
                    self.birds[pose].push(Mat4::from_scale_rotation_translation(
                        Vec3::splat(b.wingspan_m),
                        rot,
                        local(x, y, z),
                    ));
                    self.bird_count += 1;
                }
            }
        }
    }

    /// Draws this frame's birds (the particles are already in the pools).
    pub fn draw(&self, f: &mut Frame) {
        let Some((poses, mat)) = &self.art else {
            return;
        };
        for (mesh, inst) in poses.iter().zip(&self.birds) {
            if !inst.is_empty() {
                f.draw_instanced(*mesh, *mat, inst);
            }
        }
    }
}
