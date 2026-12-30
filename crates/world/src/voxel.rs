//! The voxel data layer (FATE-26, spec 06b §5): chunk coordinates, the
//! quantised SDF chunk and the material ids.
//!
//! A chunk is a cube of [`CHUNK`]³ cells. At LOD 0 a cell is [`VOXEL`] = 0.5 m,
//! so a chunk is 16 m, the same 16 m the floating origin shifts by. Each LOD
//! doubles the cell size, so an LOD `k` chunk is `16·2ᵏ` m and covers `2ᵏ` LOD 0
//! chunks per axis.
//!
//! A chunk stores the [`SAMPLES`]³ = 33³ cell corners, so the corners on a
//! shared face are stored in both chunks (the apron). Distances are signed,
//! negative inside solid ground, and quantised to `i8`: one step is 1/63.5 of
//! a cell, so the stored band is ±2 cells (±1 m at LOD 0).

use fate_core::{CHUNK_SIZE, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

pub use fate_core::math::I64Vec3;

/// Cell edge length at LOD 0, in metres.
pub const VOXEL: f32 = 0.5;
/// Cells along a chunk edge.
pub const CHUNK: usize = 32;
/// Samples along a chunk edge: the cells plus the shared apron.
pub const SAMPLES: usize = CHUNK + 1;
/// Samples in one chunk.
pub const SAMPLE_COUNT: usize = SAMPLES * SAMPLES * SAMPLES;
/// Quantisation steps per cell: `127 / 2`, so ±2 cells fill the `i8` range.
pub const Q_PER_CELL: f32 = 127.0 / 2.0;
/// The coarsest LOD the residency manager can ask for: LOD 2 in 06b §5
/// (rings at 256, 512 and 1,024 m), and LOD 3 (4 m cells) in the far ring
/// since FATE-128 (`lod3_from_m` in `data/residency.ron`).
pub const MAX_LOD: u8 = 3;

/// The coarsest LOD the simulation loads and reads (FATE-128): LOD 3 chunks
/// are extras for drawing only (`Residency::drawn`).
pub const SIM_MAX_LOD: u8 = 2;

const _: () = assert!(CHUNK as f32 * VOXEL == CHUNK_SIZE);

/// A chunk's address: integer chunk coordinates at its LOD, plus the LOD.
///
/// Coordinates are `i64`, the same as [`WorldPos::chunk`], so any point of a
/// planet-sized world has an exact address. An LOD `k` chunk `(x, y, z)` covers
/// LOD 0 chunks `x·2ᵏ .. (x+1)·2ᵏ` on each axis.
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub struct ChunkCoord {
    /// Chunk x, in chunks of this LOD.
    pub x: i64,
    /// Chunk y.
    pub y: i64,
    /// Chunk z.
    pub z: i64,
    /// Level of detail: 0 is full resolution.
    pub lod: u8,
}

impl ChunkCoord {
    /// An LOD 0 chunk.
    pub const fn new(x: i64, y: i64, z: i64) -> Self {
        Self { x, y, z, lod: 0 }
    }

    /// A chunk at `lod`.
    pub const fn at_lod(x: i64, y: i64, z: i64, lod: u8) -> Self {
        Self { x, y, z, lod }
    }

    /// The coordinate as a vector.
    pub fn xyz(self) -> I64Vec3 {
        I64Vec3::new(self.x, self.y, self.z)
    }

    /// Cell edge in metres at this LOD.
    pub fn voxel(self) -> f32 {
        VOXEL * (1u32 << self.lod) as f32
    }

    /// Chunk edge in metres at this LOD.
    pub fn size(self) -> f32 {
        CHUNK_SIZE * (1u32 << self.lod) as f32
    }

    /// The LOD 0 chunk holding this chunk's minimum corner.
    pub fn min_lod0(self) -> I64Vec3 {
        self.xyz() << self.lod as i64
    }

    /// The chunk's minimum corner as an absolute position.
    pub fn origin(self) -> WorldPos {
        WorldPos::new(self.min_lod0(), Vec3::ZERO)
    }

    /// The position of `p` relative to this chunk's minimum corner, in metres.
    /// Exact to f32 precision for points within a few kilometres.
    pub fn local(self, p: WorldPos) -> Vec3 {
        (p.chunk - self.min_lod0()).as_vec3() * CHUNK_SIZE + p.local
    }

    /// The LOD `lod` chunk that contains LOD 0 chunk `c`.
    pub fn containing(c: I64Vec3, lod: u8) -> Self {
        let v = c >> lod as i64; // arithmetic shift floors negatives
        Self::at_lod(v.x, v.y, v.z, lod)
    }

    /// The 26 neighbours at the same LOD, in a stable order.
    pub fn neighbours(self) -> impl Iterator<Item = ChunkCoord> {
        (-1..=1).flat_map(move |dz| {
            (-1..=1).flat_map(move |dy| {
                (-1..=1)
                    .filter(move |&dx| dx != 0 || dy != 0 || dz != 0)
                    .map(move |dx| {
                        ChunkCoord::at_lod(self.x + dx, self.y + dy, self.z + dz, self.lod)
                    })
            })
        })
    }
}

/// What a voxel is made of. The numeric value is stored in [`Chunk::mat`] and
/// in saves, so never renumber; append new materials at the end.
#[repr(u8)]
#[derive(
    Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
pub enum Material {
    /// Empty space.
    #[default]
    Air = 0,
    /// Soil.
    Dirt,
    /// Bedrock and boulders.
    Rock,
    /// Loose sand.
    Sand,
    /// Road surface.
    Asphalt,
    /// Slabs, foundations.
    Concrete,
    /// Topsoil with grass.
    Grass,
    /// Wet dirt.
    Mud,
    /// Iron ore vein.
    OreIron,
    /// Copper ore vein.
    OreCopper,
    /// Aluminium ore vein.
    OreBauxite,
    /// Glass-grade sand.
    SilicaSand,
    /// Lithium brine pocket.
    LithiumBrine,
    /// Rare-earth vein.
    RareEarth,
}

impl Material {
    /// Every material, in id order.
    pub const ALL: [Material; 14] = [
        Material::Air,
        Material::Dirt,
        Material::Rock,
        Material::Sand,
        Material::Asphalt,
        Material::Concrete,
        Material::Grass,
        Material::Mud,
        Material::OreIron,
        Material::OreCopper,
        Material::OreBauxite,
        Material::SilicaSand,
        Material::LithiumBrine,
        Material::RareEarth,
    ];

    /// The material with id `id`, or [`Material::Air`] for an unknown id.
    pub fn from_id(id: u8) -> Material {
        Material::ALL
            .get(id as usize)
            .copied()
            .unwrap_or(Material::Air)
    }

    /// The stored id.
    pub fn id(self) -> u8 {
        self as u8
    }
}

/// Quantises a signed distance in cells to the stored `i8`.
#[inline]
pub fn quantise(cells: f32) -> i8 {
    (cells * Q_PER_CELL).round().clamp(-127.0, 127.0) as i8
}

/// The distance in cells that a stored `i8` stands for.
#[inline]
pub fn dequantise(q: i8) -> f32 {
    q as f32 / Q_PER_CELL
}

/// Index of sample `(x, y, z)`: x fastest, then y, then z.
#[inline]
pub const fn index(x: usize, y: usize, z: usize) -> usize {
    x + SAMPLES * (y + SAMPLES * z)
}

/// One chunk of terrain: 33³ quantised distances and material ids.
///
/// 72 KB in memory (two 35,937-byte arrays). Distances are in cells of the
/// chunk's own LOD, negative inside solid; see [`quantise`].
#[derive(Clone, PartialEq, Eq)]
pub struct Chunk {
    /// Quantised signed distances, indexed by [`index`].
    pub sdf: Box<[i8; SAMPLE_COUNT]>,
    /// Material ids ([`Material`] as `u8`), indexed by [`index`].
    pub mat: Box<[u8; SAMPLE_COUNT]>,
    /// Bumped on every change, so meshes and colliders know they are stale.
    pub version: u32,
    /// The water of this chunk's column, if this is the layer that keeps it
    /// (FATE-137, [`crate::water`]). Render only; edits leave it.
    pub water: Option<Box<crate::water::WaterGrid>>,
}

impl std::fmt::Debug for Chunk {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Chunk")
            .field("version", &self.version)
            .field("solid", &self.solid_samples())
            .finish()
    }
}

impl Default for Chunk {
    fn default() -> Self {
        Self::air()
    }
}

fn boxed<T: Copy>(v: T) -> Box<[T; SAMPLE_COUNT]> {
    vec![v; SAMPLE_COUNT]
        .into_boxed_slice()
        .try_into()
        .unwrap_or_else(|_| unreachable!("length is SAMPLE_COUNT"))
}

impl Chunk {
    /// A chunk of empty air.
    pub fn air() -> Self {
        Self {
            sdf: boxed(i8::MAX),
            mat: boxed(Material::Air as u8),
            version: 0,
            water: None,
        }
    }

    /// Fills a chunk from `f(local) -> (distance m, material)`, where `local`
    /// is the sample's offset from the chunk's minimum corner in metres.
    pub fn from_fn(coord: ChunkCoord, mut f: impl FnMut(Vec3) -> (f32, Material)) -> Self {
        let mut c = Self::air();
        let h = coord.voxel();
        for z in 0..SAMPLES {
            for y in 0..SAMPLES {
                for x in 0..SAMPLES {
                    let (d, m) = f(Vec3::new(x as f32, y as f32, z as f32) * h);
                    let i = index(x, y, z);
                    c.sdf[i] = quantise(d / h);
                    c.mat[i] = if d < 0.0 {
                        m as u8
                    } else {
                        Material::Air as u8
                    };
                }
            }
        }
        c
    }

    /// The signed distance at sample `i`, in metres, for a chunk at `coord`.
    #[inline]
    pub fn distance(&self, i: usize, voxel: f32) -> f32 {
        dequantise(self.sdf[i]) * voxel
    }

    /// Samples inside solid ground.
    pub fn solid_samples(&self) -> usize {
        self.sdf.iter().filter(|&&d| d < 0).count()
    }

    /// True if every sample is on one side of the surface, so the chunk has
    /// no geometry.
    pub fn is_uniform(&self) -> bool {
        let first = self.sdf[0] < 0;
        self.sdf.iter().all(|&d| (d < 0) == first)
    }

    /// Stable hash of the contents (distances, materials), for determinism
    /// tests. The version is not included.
    pub fn hash(&self) -> u64 {
        let mut h = fate_core::hash::StateHasher::new();
        let sdf: Vec<u8> = self.sdf.iter().map(|&v| v as u8).collect();
        h.bytes(&sdf).bytes(&self.mat[..]);
        h.finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_match_the_spec() {
        assert_eq!(SAMPLE_COUNT, 35_937);
        // 06b §5 budget: 72 KB raw.
        assert_eq!(2 * SAMPLE_COUNT, 71_874);
        assert_eq!(ChunkCoord::new(0, 0, 0).size(), 16.0);
        assert_eq!(ChunkCoord::at_lod(0, 0, 0, 2).voxel(), 2.0);
    }

    #[test]
    fn quantisation_round_trips_inside_the_band() {
        for i in -200..=200 {
            let d = i as f32 * 0.01;
            let back = dequantise(quantise(d));
            assert!((back - d).abs() <= 0.5 / Q_PER_CELL + 1e-6, "{d} -> {back}");
        }
        assert_eq!(quantise(50.0), 127);
        assert_eq!(quantise(-50.0), -127);
    }

    #[test]
    fn containing_floors_negative_coordinates() {
        assert_eq!(
            ChunkCoord::containing(I64Vec3::new(-1, 0, 3), 1),
            ChunkCoord::at_lod(-1, 0, 1, 1)
        );
        assert_eq!(
            ChunkCoord::containing(I64Vec3::new(-4, -5, 4), 2),
            ChunkCoord::at_lod(-1, -2, 1, 2)
        );
    }

    #[test]
    fn local_offsets_use_i64_chunks() {
        let c = ChunkCoord::new(1_000_000_000, 0, -3);
        let p = WorldPos::new(I64Vec3::new(1_000_000_001, 0, -3), Vec3::new(1.5, 2.0, 3.0));
        assert_eq!(c.local(p), Vec3::new(17.5, 2.0, 3.0));
    }

    #[test]
    fn materials_round_trip_through_ids() {
        for m in Material::ALL {
            assert_eq!(Material::from_id(m.id()), m);
        }
    }
}
