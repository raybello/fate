//! Wheel trails (FATE-128 motion), the client's alone: dust plumes behind
//! vehicles on dry ground, sized by speed and coloured by the surface under
//! each tyre, and mud sprayed up and back on wet ground. Bursts into the
//! renderer's particle pools, tuned in `data/motion.ron`'s `trails` and
//! scaled by the preset's VFX density. None of it reaches the simulation,
//! so no replay or golden changes; draws come from a counter, not the clock.

use std::collections::HashMap;

use bevy_ecs::entity::Entity;
use fate_core::{Transform, Vec3};
use fate_render::particles::{Blend, ParticleBurst, ParticleShape};
use fate_render::press::MotionParams;
use fate_render::trails::rate;
use fate_render::{GraphicsTable, Renderer};
use fate_sim::vehicle::Surface;

/// The wheel trails and their state.
#[derive(Default)]
pub struct TrailView {
    /// Each wheel's last position (local), for its ground speed.
    last: HashMap<Entity, Vec3>,
    since_burst: f32,
    seed: u32,
    /// Particles emitted last frame (for the stats).
    pub emitted: u32,
    /// How wet the ground is, 0..1 (the weather state's soak, once it lands):
    /// above a half, soft ground throws mud instead of dust.
    pub wet: f32,
    /// Emit nothing (captures and frame-time comparisons).
    pub hidden: bool,
}

/// One wheel's share of a burst.
struct Shed {
    at: Vec3,
    vel: Vec3,
    speed: f32,
    dust: f32,
    mud: f32,
    tint: [f32; 4],
}

impl TrailView {
    /// Emits this frame's dust and mud for every vehicle's wheels near
    /// `eye` (local), `dt` seconds after the last frame.
    pub fn frame(&mut self, r: &mut Renderer, app: &fate_core::App, eye: Vec3, dt: f32) {
        self.emitted = 0;
        if self.hidden {
            return;
        }
        let Some(vs) = app.world.get_resource::<fate_game::vehicle::Vehicles>() else {
            return;
        };
        let p = &MotionParams::builtin().trails;
        let density = GraphicsTable::builtin().preset(r.preset()).vfx_density;
        let dt = dt.max(1e-4);
        let mut shed = Vec::new();
        let mut seen = Vec::new();
        for v in &vs.0 {
            for (k, w) in v.assembly.wheels.iter().enumerate() {
                let Some(&e) = v.parts.get(w.part) else {
                    continue;
                };
                let Some(t) = app.world.get::<Transform>(e) else {
                    continue;
                };
                seen.push(e);
                let last = self.last.insert(e, t.pos).unwrap_or(t.pos);
                let vel = (t.pos - last) / dt;
                // A teleport or an origin shift is not speed.
                let vel = if vel.length() > 80.0 { Vec3::ZERO } else { vel };
                let Some(tel) = v.tires.get(k).map(|t| &t.telemetry) else {
                    continue;
                };
                if !tel.contact || (t.pos - eye).length() > p.reach_m {
                    continue;
                }
                let flat = Vec3::new(vel.x, 0.0, vel.z);
                let speed = flat.length();
                let slip = tel.kappa.abs() + tel.tan_alpha.abs();
                let soft = matches!(tel.surface, Some(Surface::Dirt | Surface::Sand));
                let muddy = tel.surface == Some(Surface::Mud) || (soft && self.wet > 0.5);
                let (d, m) = (&p.dust, &p.mud);
                let tint = match tel.surface {
                    Some(Surface::Sand) => d.sand,
                    Some(Surface::Rock) => d.rock,
                    _ => d.dirt,
                };
                let dusty = !muddy
                    && matches!(
                        tel.surface,
                        Some(Surface::Dirt | Surface::Sand | Surface::Rock)
                    );
                shed.push(Shed {
                    at: t.pos - Vec3::Y * w.radius,
                    vel: flat,
                    speed,
                    dust: if dusty {
                        rate(speed, slip, d.min_speed_mps, d.per_mps, d.slip_boost)
                    } else {
                        0.0
                    },
                    mud: if muddy {
                        rate(speed, slip, m.min_speed_mps, m.per_mps, m.slip_boost)
                    } else {
                        0.0
                    },
                    tint,
                });
            }
        }
        self.last.retain(|e, _| seen.contains(e));
        self.since_burst += dt;
        if self.since_burst < p.burst_s {
            return;
        }
        let span = self.since_burst;
        self.since_burst = 0.0;
        // Under the cap, every wheel sheds its share; over it, all thin out
        // together.
        let total: f32 = shed.iter().map(|s| s.dust + s.mud).sum();
        let cap = p.max_per_s * density;
        let thin = if total > cap { cap / total } else { density };
        let wind = r.wind();
        let wind_v = {
            let d = wind.dir();
            Vec3::new(d.x, 0.0, d.y) * wind.speed_mps
        };
        for s in &shed {
            let n_dust = self.count(s.dust * thin * span);
            if n_dust > 0 {
                let d = &p.dust;
                let grow = (s.speed / p.full_speed_mps).clamp(0.0, 1.0) * 2.0 / 3.0 + 1.0 / 3.0;
                r.emit_particles(&ParticleBurst {
                    origin: s.at + Vec3::Y * 0.2,
                    spread: Vec3::new(0.3, 0.1, 0.3),
                    count: n_dust,
                    velocity: -s.vel * d.behind + Vec3::Y * d.lift_mps + wind_v * d.wind,
                    velocity_jitter: 0.6,
                    lifetime: d.life_s,
                    size: (d.size_m.0 * grow, d.size_m.1 * grow),
                    color_start: s.tint,
                    color_end: [s.tint[0], s.tint[1], s.tint[2], 0.0],
                    gravity: d.rise,
                    drag: d.drag,
                    blend: Blend::Alpha,
                    shape: ParticleShape::Soft,
                    spin: 0.4,
                    seed: self.seed,
                });
                self.emitted += n_dust;
            }
            let n_mud = self.count(s.mud * thin * span);
            if n_mud > 0 {
                let m = &p.mud;
                let back = s.vel.normalize_or_zero();
                r.emit_particles(&ParticleBurst {
                    origin: s.at + Vec3::Y * 0.15 - back * 0.3,
                    spread: Vec3::new(0.2, 0.05, 0.2),
                    count: n_mud,
                    velocity: -s.vel * m.behind + Vec3::Y * m.lift_mps,
                    velocity_jitter: 1.2,
                    lifetime: m.life_s,
                    size: m.size_m,
                    color_start: m.color,
                    color_end: m.color,
                    gravity: 9.81,
                    drag: 0.3,
                    blend: Blend::Alpha,
                    shape: ParticleShape::Soft,
                    spin: 6.0,
                    seed: self.seed,
                });
                self.emitted += n_mud;
            }
        }
    }

    /// Whole particles from an expected count; the remainder by a draw from
    /// a counter, so runs repeat.
    fn count(&mut self, want: f32) -> u32 {
        self.seed = self.seed.wrapping_add(1);
        let h = self.seed.wrapping_mul(0x9e37_79b9) ^ 0x85eb_ca6b;
        let u = (h >> 8) as f32 / (1u32 << 24) as f32;
        want.floor() as u32 + u32::from(u < want.fract())
    }
}
