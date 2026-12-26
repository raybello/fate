//! Terrain sources for tests and the FATE-26 renders, until the procedural
//! generator (FATE-28) implements [`ChunkSource`].
//!
//! Both sources compute every sample from its absolute integer sample index,
//! so shared apron samples are bit-identical in neighbouring chunks.

use fate_core::Vec3;

use crate::sdf::value_noise;
use crate::voxel::{Chunk, ChunkCoord, Material, SAMPLES, index, quantise};
use crate::world_data::{ChunkSource, sample_index};

/// Flat ground of one material at a fixed height.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FlatSource {
    /// Ground height, metres.
    pub height: f32,
    /// The ground's material.
    pub material: Material,
}

impl ChunkSource for FlatSource {
    fn chunk(&self, c: ChunkCoord) -> Chunk {
        fill(c, |p| (p.y - self.height, self.material))
    }

    fn surface_layers(&self, _x: i64, _z: i64, lod: u8) -> (i64, i64) {
        let c = ChunkCoord::at_lod(0, 0, 0, lod);
        // The layers within the quantisation band (two cells) of the ground.
        let band = 2.0 * c.voxel();
        (
            ((self.height - band) / c.size()).floor() as i64,
            ((self.height + band) / c.size()).floor() as i64,
        )
    }
}

/// Flat ground with a top layer: `top` for the first `top_depth` metres,
/// `below` under it. Digs expose the lower material.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LayeredFlatSource {
    /// Ground height, metres.
    pub height: f32,
    /// Surface material.
    pub top: Material,
    /// Thickness of the surface layer, metres.
    pub top_depth: f32,
    /// Material under the surface layer.
    pub below: Material,
}

impl ChunkSource for LayeredFlatSource {
    fn chunk(&self, c: ChunkCoord) -> Chunk {
        fill(c, |p| {
            let d = p.y - self.height;
            (
                d,
                if -d < self.top_depth {
                    self.top
                } else {
                    self.below
                },
            )
        })
    }

    fn surface_layers(&self, x: i64, z: i64, lod: u8) -> (i64, i64) {
        FlatSource {
            height: self.height,
            material: self.top,
        }
        .surface_layers(x, z, lod)
    }
}

/// Fills chunk `c` from `f(world position) -> (distance m, material)`.
/// Positions come from absolute sample indices.
pub fn fill(c: ChunkCoord, f: impl Fn(Vec3) -> (f32, Material)) -> Chunk {
    let mut chunk = Chunk::air();
    let h = c.voxel();
    for z in 0..SAMPLES {
        for y in 0..SAMPLES {
            for x in 0..SAMPLES {
                let g = sample_index(c, x, y, z);
                let p = Vec3::new(g.x as f32, g.y as f32, g.z as f32) * h;
                let (d, m) = f(p);
                let i = index(x, y, z);
                chunk.sdf[i] = quantise(d / h);
                chunk.mat[i] = if chunk.sdf[i] < 0 {
                    m as u8
                } else {
                    Material::Air as u8
                };
            }
        }
    }
    chunk
}

/// Rolling hills with grass over dirt over rock, ore pockets, sandy hollows,
/// an asphalt road and a concrete pad: every Phase 1 surface in one place,
/// for tests and the FATE-26 renders. Uses only `+ − × ÷` and `floor`, so it
/// is bit-identical on every platform.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TestTerrain {
    /// Noise seed.
    pub seed: u32,
    /// Hill amplitude, metres.
    pub amplitude: f32,
}

impl TestTerrain {
    /// The default hills for `seed`.
    pub fn new(seed: u64) -> Self {
        Self {
            seed: (seed ^ (seed >> 32)) as u32,
            amplitude: 9.0,
        }
    }

    /// The road runs along x at this z, 12 m wide (06b §7).
    const ROAD_Z: f32 = 40.0;
    const ROAD_HALF: f32 = 6.0;

    fn hills(&self, x: f32, z: f32) -> f32 {
        let mut sum = 0.0;
        let (mut freq, mut amp) = (1.0 / 90.0, self.amplitude);
        for o in 0..5 {
            sum += amp
                * value_noise(
                    Vec3::new(x * freq, 0.0, z * freq),
                    self.seed.wrapping_add(o),
                );
            freq *= 2.03;
            amp *= 0.45;
        }
        sum
    }

    /// How much of the road is at `z`: 1 on it, 0 away from it, smooth in
    /// between.
    fn road_weight(z: f32) -> f32 {
        let t = ((z - Self::ROAD_Z).abs() - Self::ROAD_HALF) / 6.0;
        let t = t.clamp(0.0, 1.0);
        1.0 - t * t * (3.0 - 2.0 * t)
    }

    /// Ground height at `(x, z)`.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        let h = self.hills(x, z);
        let w = Self::road_weight(z);
        // The road follows a smoothed profile of the hills along x.
        let road = self.hills(x, Self::ROAD_Z) * 0.6 + 0.3;
        h + (road - h) * w
    }

    /// `(ground height, hill height, on the pad)` at `(x, z)`. The pad is a
    /// level concrete slab at least 0.4 m above the hills.
    fn ground(&self, x: f32, z: f32) -> (f32, f32, bool) {
        let hills = self.height(x, z);
        let pad = (x - 24.0).abs() < 10.0 && (z - 62.0).abs() < 8.0;
        (if pad { hills.max(1.0) + 0.4 } else { hills }, hills, pad)
    }

    /// Distance and material at `p`. `layer_scale` divides the depth used to
    /// pick the material, so coarse LODs, whose cells are thicker than the
    /// topsoil, still show the surface layer (1 at LOD 0, 2ᵏ at LOD k).
    fn sample(&self, p: Vec3, layer_scale: f32) -> (f32, Material) {
        let (ground, hills, pad) = self.ground(p.x, p.z);
        let d = p.y - ground;
        let depth = -d / layer_scale;
        let on_road = (p.z - Self::ROAD_Z).abs() < Self::ROAD_HALF;
        let m = if depth < 0.6 && on_road {
            Material::Asphalt
        } else if pad && depth < ground - hills + 0.5 {
            Material::Concrete
        } else if depth < 0.7 {
            if ground < -5.0 {
                Material::Sand
            } else if ground < -3.5 {
                Material::Mud
            } else {
                Material::Grass
            }
        } else if depth < 3.0 {
            if ground < -5.0 {
                Material::Sand
            } else {
                Material::Dirt
            }
        } else {
            let n = value_noise(p * (1.0 / 6.0), self.seed ^ 0x0ae5);
            if n > 0.55 {
                Material::OreIron
            } else if n < -0.6 {
                Material::OreCopper
            } else {
                Material::Rock
            }
        };
        (d, m)
    }
}

impl ChunkSource for TestTerrain {
    fn chunk(&self, c: ChunkCoord) -> Chunk {
        let scale = (1u32 << c.lod) as f32;
        fill(c, |p| self.sample(p, scale))
    }

    fn surface_layers(&self, x: i64, z: i64, lod: u8) -> (i64, i64) {
        let c = ChunkCoord::at_lod(x, 0, z, lod);
        let size = c.size();
        let (x0, z0) = (x as f32 * size, z as f32 * size);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let n = 8;
        for j in 0..=n {
            for i in 0..=n {
                let s = size / n as f32;
                let h = self.ground(x0 + i as f32 * s, z0 + j as f32 * s).0;
                lo = lo.min(h);
                hi = hi.max(h);
            }
        }
        // A margin for the quantisation band (two cells) and for peaks
        // between the probes.
        let margin = 2.0 * c.voxel() + 0.5;
        (
            ((lo - margin) / size).floor() as i64,
            ((hi + margin) / size).floor() as i64,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_layers_bracket_the_ground() {
        let t = TestTerrain::new(5);
        for (x, z) in [(0, 0), (3, -2), (-7, 11)] {
            let (lo, hi) = t.surface_layers(x, z, 0);
            for k in 0..16 {
                let h = t.height(x as f32 * 16.0 + k as f32, z as f32 * 16.0 + 7.0);
                let layer = (h / 16.0).floor() as i64;
                assert!(lo <= layer && layer <= hi, "{h} outside {lo}..{hi}");
            }
        }
    }

    #[test]
    fn every_surface_material_appears() {
        let t = TestTerrain::new(1);
        let mut seen = std::collections::BTreeSet::new();
        for z in (-200..200).step_by(2) {
            for x in (-200..200).step_by(2) {
                let (x, z) = (x as f32, z as f32);
                let h = t.height(x, z);
                seen.insert(t.sample(Vec3::new(x, h - 0.3, z), 1.0).1);
            }
        }
        for m in [Material::Grass, Material::Asphalt, Material::Concrete] {
            assert!(seen.contains(&m), "{m:?} missing from {seen:?}");
        }
    }
}
