//! Particles (FATE-30): bursts of camera-facing billboards for dust, sparks
//! and glow, in fixed-size ring pools, one per blend mode.
//!
//! Two ways to feed the GPU, chosen by backend:
//!
//! - **GPU** (WebGPU, Metal, Vulkan, DX12): a particle is written once, when
//!   it is emitted, with its start position, velocity and birth time. The
//!   vertex shader evaluates its motion in closed form every frame, so the
//!   CPU never touches a live particle.
//! - **CPU** (WebGL2): the CPU evaluates the same motion every frame,
//!   compacts the live particles and uploads their current positions.
//!
//! Motion has gravity `g` (downwards) and linear drag `k`:
//!
//! ```text
//! v(t) = G/k + (v₀ − G/k)·e^(−k t)
//! p(t) = p₀ + G·t/k + (v₀ − G/k)·(1 − e^(−k t))/k
//! ```
//!
//! with `G = (0, −g, 0)`, and `k` clamped to at least [`MIN_DRAG`].

use fate_core::Vec3;

/// The drag the motion formula uses when a burst asks for less, 1/s. It
/// keeps `G/k` small enough for f32.
pub const MIN_DRAG: f32 = 0.01;

/// How a particle combines with the scene.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, Default)]
pub enum Blend {
    /// Adds light: sparks, glow, energy.
    #[default]
    Additive,
    /// Covers what is behind: dust, smoke.
    Alpha,
}

/// A particle's sprite.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum ParticleShape {
    /// A soft round blob.
    #[default]
    Soft,
    /// A streak stretched along the velocity.
    Spark,
    /// A thin line along the velocity (FATE-160: rain, blown grit): `size`
    /// wide, and as long as 0.06 s of its motion plus its width.
    Streak,
}

/// Which way particles reach the GPU.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum FeedMode {
    /// Written once at emission, moved by the vertex shader.
    Gpu,
    /// Moved on the CPU and uploaded every frame (WebGL2).
    Cpu,
}

/// A burst of particles, for [`crate::Renderer::emit_particles`].
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ParticleBurst {
    /// Centre of the emitter, world space.
    pub origin: Vec3,
    /// Half extents of the box particles start in.
    pub spread: Vec3,
    /// How many particles.
    pub count: u32,
    /// Mean start velocity, m/s.
    pub velocity: Vec3,
    /// Random velocity added inside a ball of this radius, m/s.
    pub velocity_jitter: f32,
    /// Lifetime range, seconds.
    pub lifetime: (f32, f32),
    /// Size at birth and at death, metres.
    pub size: (f32, f32),
    /// Linear RGBA at birth. RGB may exceed 1 for glow.
    pub color_start: [f32; 4],
    /// Linear RGBA at death.
    pub color_end: [f32; 4],
    /// Gravity, m/s² downwards (negative floats up, like hot smoke).
    pub gravity: f32,
    /// Linear drag, 1/s.
    pub drag: f32,
    /// Blend mode.
    pub blend: Blend,
    /// Sprite.
    pub shape: ParticleShape,
    /// Spin, radians per second (random sign).
    pub spin: f32,
    /// Random seed; the same burst with the same seed is the same.
    pub seed: u32,
}

impl Default for ParticleBurst {
    fn default() -> Self {
        Self {
            origin: Vec3::ZERO,
            spread: Vec3::splat(0.1),
            count: 16,
            velocity: Vec3::Y,
            velocity_jitter: 1.0,
            lifetime: (0.6, 1.2),
            size: (0.2, 0.5),
            color_start: [1.0; 4],
            color_end: [1.0, 1.0, 1.0, 0.0],
            gravity: 0.0,
            drag: 1.0,
            blend: Blend::Alpha,
            shape: ParticleShape::Soft,
            spin: 0.0,
            seed: 1,
        }
    }
}

/// One particle as the shader reads it (6 × vec4).
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct ParticleRaw {
    /// xyz: start position (GPU) or current position (CPU); w: birth time.
    pub pos_t0: [f32; 4],
    /// xyz: start velocity (GPU) or current velocity (CPU); w: lifetime.
    pub vel_life: [f32; 4],
    pub color0: [f32; 4],
    pub color1: [f32; 4],
    /// size at birth, size at death, gravity, drag.
    pub size_phys: [f32; 4],
    /// shape (0 soft, 1 spark, 2 streak), start rotation, spin, 1 when CPU-fed.
    pub misc: [f32; 4],
}

/// Position and velocity at age `t` (the shader has the same function).
pub fn motion(p0: Vec3, v0: Vec3, gravity: f32, drag: f32, t: f32) -> (Vec3, Vec3) {
    let k = drag.max(MIN_DRAG);
    let g = Vec3::new(0.0, -gravity, 0.0);
    let term = g / k;
    let e = (-k * t).exp();
    let v = term + (v0 - term) * e;
    let p = p0 + term * t + (v0 - term) * (1.0 - e) / k;
    (p, v)
}

/// SplitMix32-style hash, for deterministic jitter.
fn hash(mut x: u32) -> u32 {
    x = x.wrapping_add(0x9e37_79b9);
    x = (x ^ (x >> 16)).wrapping_mul(0x85eb_ca6b);
    x = (x ^ (x >> 13)).wrapping_mul(0xc2b2_ae35);
    x ^ (x >> 16)
}

struct Rng(u32);

impl Rng {
    fn next(&mut self) -> f32 {
        self.0 = hash(self.0);
        (self.0 >> 8) as f32 / (1u32 << 24) as f32
    }
    fn signed(&mut self) -> f32 {
        self.next() * 2.0 - 1.0
    }
    fn ball(&mut self) -> Vec3 {
        loop {
            let v = Vec3::new(self.signed(), self.signed(), self.signed());
            if v.length_squared() <= 1.0 {
                return v;
            }
        }
    }
}

/// Builds the particles of `b`, born at `now`.
pub(crate) fn spawn(b: &ParticleBurst, now: f32) -> impl Iterator<Item = ParticleRaw> + '_ {
    let mut rng = Rng(hash(b.seed));
    (0..b.count).map(move |_| {
        let p = b.origin + b.spread * Vec3::new(rng.signed(), rng.signed(), rng.signed());
        let v = b.velocity + rng.ball() * b.velocity_jitter;
        let life = b.lifetime.0 + (b.lifetime.1 - b.lifetime.0) * rng.next();
        let spin = b.spin * if rng.next() < 0.5 { -1.0 } else { 1.0 };
        ParticleRaw {
            pos_t0: [p.x, p.y, p.z, now],
            vel_life: [v.x, v.y, v.z, life.max(1e-3)],
            color0: b.color_start,
            color1: b.color_end,
            size_phys: [b.size.0, b.size.1, b.gravity, b.drag],
            misc: [
                match b.shape {
                    ParticleShape::Soft => 0.0,
                    ParticleShape::Spark => 1.0,
                    ParticleShape::Streak => 2.0,
                },
                rng.next() * std::f32::consts::TAU,
                spin,
                0.0,
            ],
        }
    })
}

/// A fixed-size ring of particles for one blend mode. When it is full, new
/// particles replace the oldest.
pub struct ParticlePool {
    cap: usize,
    /// Every slot, as emitted (start state).
    slots: Vec<ParticleRaw>,
    next: usize,
    /// Slots written since the last upload (GPU mode): a range, possibly
    /// wrapping, as (start, len).
    dirty: Option<(usize, usize)>,
    /// Slots in use: the highest slot ever written, plus one.
    high_water: usize,
}

impl ParticlePool {
    /// An empty pool of `cap` particles.
    pub fn new(cap: usize) -> Self {
        Self {
            cap: cap.max(1),
            slots: Vec::new(),
            next: 0,
            dirty: None,
            high_water: 0,
        }
    }

    /// Capacity.
    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Adds `b`, born at `now`.
    pub fn emit(&mut self, b: &ParticleBurst, now: f32) {
        let n = (b.count as usize).min(self.cap);
        let start = self.next;
        for p in spawn(b, now).take(n) {
            if self.slots.len() < self.cap {
                self.slots.push(p);
            } else {
                self.slots[self.next] = p;
            }
            self.next = (self.next + 1) % self.cap;
        }
        self.high_water = self.slots.len();
        self.dirty = Some(match self.dirty {
            None => (start, n),
            // Grow the dirty run; if it would lap the ring, mark everything.
            Some((s, len)) if len + n < self.cap => (s, len + n),
            Some(_) => (0, self.cap),
        });
    }

    /// Particles alive at `now`.
    pub fn live(&self, now: f32) -> usize {
        self.slots
            .iter()
            .filter(|p| now - p.pos_t0[3] < p.vel_life[3])
            .count()
    }

    /// GPU mode: the slot runs to upload, as (first slot, particles). Clears
    /// the dirty state.
    pub(crate) fn take_dirty(&mut self) -> Vec<(usize, &[ParticleRaw])> {
        let Some((s, len)) = self.dirty.take() else {
            return Vec::new();
        };
        let len = len.min(self.cap).min(self.slots.len());
        if s + len <= self.slots.len() {
            vec![(s, &self.slots[s..s + len])]
        } else {
            let first = self.slots.len() - s;
            vec![(s, &self.slots[s..]), (0, &self.slots[..len - first])]
        }
    }

    /// Marks every slot for upload (the GPU buffer was reallocated).
    pub(crate) fn mark_all_dirty(&mut self) {
        if !self.slots.is_empty() {
            self.dirty = Some((0, self.slots.len()));
        }
    }

    /// How many instances the GPU-mode draw covers.
    pub fn draw_count(&self) -> usize {
        self.high_water
    }

    /// CPU mode: the live particles at `now`, moved to their current state
    /// and flagged CPU-fed.
    pub(crate) fn evaluate(&self, now: f32) -> Vec<ParticleRaw> {
        self.slots
            .iter()
            .filter(|p| now - p.pos_t0[3] < p.vel_life[3])
            .map(|p| {
                let t = now - p.pos_t0[3];
                let (pos, vel) = motion(
                    Vec3::from_slice(&p.pos_t0[..3]),
                    Vec3::from_slice(&p.vel_life[..3]),
                    p.size_phys[2],
                    p.size_phys[3],
                    t,
                );
                let mut q = *p;
                q.pos_t0[..3].copy_from_slice(&pos.to_array());
                q.vel_life[..3].copy_from_slice(&vel.to_array());
                q.misc[3] = 1.0;
                q
            })
            .collect()
    }

    /// Drops every particle.
    pub fn clear(&mut self) {
        self.slots.clear();
        self.next = 0;
        self.dirty = None;
        self.high_water = 0;
    }

    /// Changes capacity (a preset switch); drops every particle.
    pub fn resize(&mut self, cap: usize) {
        self.cap = cap.max(1);
        self.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn motion_without_drag_matches_ballistics() {
        let (p, v) = motion(Vec3::ZERO, Vec3::new(2.0, 5.0, 0.0), 9.81, 0.0, 1.0);
        // With k = 0.01 the result is within a few mm of p = v t − ½ g t².
        assert!((p.x - 2.0).abs() < 0.02, "{p}");
        assert!((p.y - (5.0 - 0.5 * 9.81)).abs() < 0.03, "{p}");
        assert!((v.y - (5.0 - 9.81)).abs() < 0.06, "{v}");
    }

    #[test]
    fn drag_settles_at_terminal_velocity() {
        let (_, v) = motion(Vec3::ZERO, Vec3::new(10.0, 0.0, 0.0), 9.81, 4.0, 10.0);
        assert!(v.x.abs() < 1e-3);
        assert!((v.y + 9.81 / 4.0).abs() < 1e-3);
    }

    #[test]
    fn bursts_are_deterministic_and_inside_their_box() {
        let b = ParticleBurst {
            origin: Vec3::new(1.0, 2.0, 3.0),
            spread: Vec3::new(0.5, 0.0, 0.5),
            count: 50,
            ..Default::default()
        };
        let a: Vec<_> = spawn(&b, 0.0).collect();
        let c: Vec<_> = spawn(&b, 0.0).collect();
        assert_eq!(a, c);
        for p in &a {
            assert!((p.pos_t0[0] - 1.0).abs() <= 0.5 && (p.pos_t0[1] - 2.0).abs() < 1e-6);
            assert!(p.vel_life[3] >= b.lifetime.0 && p.vel_life[3] <= b.lifetime.1);
        }
    }

    #[test]
    fn the_ring_is_bounded_and_replaces_the_oldest() {
        let mut pool = ParticlePool::new(100);
        let b = ParticleBurst {
            count: 60,
            lifetime: (5.0, 5.0),
            ..Default::default()
        };
        pool.emit(&b, 0.0);
        pool.emit(&b, 1.0);
        assert_eq!(pool.draw_count(), 100);
        assert_eq!(pool.live(1.5), 100);
        // Slots 0..20 were overwritten by the second burst.
        assert_eq!(pool.slots[0].pos_t0[3], 1.0);
        assert_eq!(pool.slots[59].pos_t0[3], 0.0);
        let runs = pool.take_dirty();
        let total: usize = runs.iter().map(|r| r.1.len()).sum();
        assert_eq!(total, 100);
        assert!(pool.take_dirty().is_empty());
        assert_eq!(pool.live(7.0), 0);
    }

    #[test]
    fn dirty_runs_wrap_around_the_ring() {
        let mut pool = ParticlePool::new(10);
        let b = ParticleBurst {
            count: 7,
            ..Default::default()
        };
        pool.emit(&b, 0.0);
        let _ = pool.take_dirty();
        pool.emit(&b, 0.0);
        let runs = pool.take_dirty();
        assert_eq!(runs.len(), 2);
        assert_eq!((runs[0].0, runs[0].1.len()), (7, 3));
        assert_eq!((runs[1].0, runs[1].1.len()), (0, 4));
    }

    #[test]
    fn cpu_mode_moves_particles_and_drops_the_dead() {
        let mut pool = ParticlePool::new(10);
        pool.emit(
            &ParticleBurst {
                count: 4,
                velocity: Vec3::X,
                velocity_jitter: 0.0,
                spread: Vec3::ZERO,
                drag: 0.0,
                lifetime: (1.0, 1.0),
                ..Default::default()
            },
            0.0,
        );
        let now = pool.evaluate(0.5);
        assert_eq!(now.len(), 4);
        assert!((now[0].pos_t0[0] - 0.5).abs() < 0.01);
        assert_eq!(now[0].misc[3], 1.0);
        assert!(pool.evaluate(1.5).is_empty());
    }
}
