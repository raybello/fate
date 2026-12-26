//! Signed distance fields sampled per chunk, and a synthetic terrain used as
//! the FATE-18 meshing benchmark until the real generator lands (FATE-26).
//!
//! A chunk is 16 m on a side and has 32³ cells, so a voxel is 0.5 m. Sampling
//! stores the 33³ cell corners. Negative values are inside solid ground.
//! This code is outside the deterministic sim, but it is still
//! seed-deterministic on one platform: the same seed gives the same field.

use fate_core::{IVec3, Vec3};

/// Cells along each chunk edge.
pub const CHUNK_CELLS: usize = 32;
/// Samples along each chunk edge (cells + 1).
pub const CHUNK_SAMPLES: usize = CHUNK_CELLS + 1;
/// Chunk edge length in metres.
pub const CHUNK_SIZE: f32 = 16.0;
/// Voxel edge length in metres.
pub const VOXEL: f32 = CHUNK_SIZE / CHUNK_CELLS as f32;

/// A chunk's integer coordinate; its minimum corner is `coord * CHUNK_SIZE`.
pub type ChunkCoord = IVec3;

/// The 33³ corner samples of one chunk, x fastest, then y, then z.
#[derive(Clone, Debug, PartialEq)]
pub struct ChunkSamples {
    /// The chunk.
    pub coord: ChunkCoord,
    /// Signed distances in metres (approximately), negative inside.
    pub values: Vec<f32>,
}

impl ChunkSamples {
    /// Index of sample `(x, y, z)`.
    #[inline]
    pub fn index(x: usize, y: usize, z: usize) -> usize {
        x + CHUNK_SAMPLES * (y + CHUNK_SAMPLES * z)
    }

    /// The chunk's minimum corner in world metres.
    pub fn origin(&self) -> Vec3 {
        self.coord.as_vec3() * CHUNK_SIZE
    }

    /// Samples `field` at every corner of chunk `coord`.
    pub fn sample(coord: ChunkCoord, field: &impl Fn(Vec3) -> f32) -> Self {
        let origin = coord.as_vec3() * CHUNK_SIZE;
        let mut values = Vec::with_capacity(CHUNK_SAMPLES.pow(3));
        for z in 0..CHUNK_SAMPLES {
            for y in 0..CHUNK_SAMPLES {
                for x in 0..CHUNK_SAMPLES {
                    let p = origin + Vec3::new(x as f32, y as f32, z as f32) * VOXEL;
                    values.push(field(p));
                }
            }
        }
        Self { coord, values }
    }
}

/// Rolling hills with overhang-free noise, carved by a few spherical caves:
/// enough detail that meshing does real work in every chunk the surface
/// crosses.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct SyntheticTerrain {
    /// Noise seed.
    pub seed: u32,
    /// Hill amplitude in metres.
    pub amplitude: f32,
}

impl Default for SyntheticTerrain {
    fn default() -> Self {
        Self {
            seed: 1,
            amplitude: 10.0,
        }
    }
}

fn hash3(x: i32, y: i32, z: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ (z as u32).wrapping_mul(0xcb1a_b31f)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 0x0080_0000 as f32 - 1.0
}

/// Smooth value noise in [-1, 1].
pub(crate) fn value_noise(p: Vec3, seed: u32) -> f32 {
    let i = p.floor();
    let f = p - i;
    let u = f * f * (Vec3::splat(3.0) - 2.0 * f);
    let (x, y, z) = (i.x as i32, i.y as i32, i.z as i32);
    let c = |dx, dy, dz| hash3(x + dx, y + dy, z + dz, seed);
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let x00 = lerp(c(0, 0, 0), c(1, 0, 0), u.x);
    let x10 = lerp(c(0, 1, 0), c(1, 1, 0), u.x);
    let x01 = lerp(c(0, 0, 1), c(1, 0, 1), u.x);
    let x11 = lerp(c(0, 1, 1), c(1, 1, 1), u.x);
    lerp(lerp(x00, x10, u.y), lerp(x01, x11, u.y), u.z)
}

impl SyntheticTerrain {
    /// Ground height at `(x, z)`: four octaves of value noise.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let mut sum = 0.0;
        let (mut freq, mut amp) = (1.0 / 24.0, self.amplitude);
        for o in 0..4 {
            sum += amp * value_noise(Vec3::new(x * freq, 0.0, z * freq), self.seed + o);
            freq *= 2.0;
            amp *= 0.5;
        }
        sum
    }

    /// Signed distance (approximate) at `p`: height field minus 3D-noise caves.
    pub fn distance(&self, p: Vec3) -> f32 {
        let ground = p.y - self.height(p.x, p.z);
        let cave = value_noise(p * (1.0 / 9.0), self.seed ^ 0x5eed) * 6.0 + 2.5;
        ground.max(-cave)
    }
}

/// The 64 chunks of the FATE-18 benchmark: 8 × 2 × 4 chunks (128 m × 32 m ×
/// 64 m) straddling the ground surface.
pub fn benchmark_chunks() -> Vec<ChunkCoord> {
    let mut out = Vec::with_capacity(64);
    for z in 0..4 {
        for y in -1..1 {
            for x in 0..8 {
                out.push(IVec3::new(x, y, z));
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_bounded_and_deterministic() {
        for i in 0..500 {
            let p = Vec3::new(i as f32 * 0.37, i as f32 * -0.11, i as f32 * 0.73);
            let n = value_noise(p, 3);
            assert!((-1.0..=1.0).contains(&n));
            assert_eq!(n, value_noise(p, 3));
        }
    }

    #[test]
    fn sampling_covers_the_chunk_corners() {
        let s = ChunkSamples::sample(IVec3::new(1, 0, 0), &|p: Vec3| p.x);
        assert_eq!(s.values.len(), 33 * 33 * 33);
        assert_eq!(s.values[ChunkSamples::index(0, 0, 0)], 16.0);
        assert_eq!(s.values[ChunkSamples::index(32, 5, 7)], 32.0);
    }

    #[test]
    fn benchmark_has_64_chunks_around_the_surface() {
        let c = benchmark_chunks();
        assert_eq!(c.len(), 64);
        let t = SyntheticTerrain::default();
        assert!(
            t.distance(Vec3::new(5.0, 40.0, 5.0)) > 0.0,
            "sky is outside"
        );
    }
}
