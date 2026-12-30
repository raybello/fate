//! The navmesh (FATE-126): Recast's build pipeline in Rust, over the voxel
//! terrain. One [`NavTile`] covers one chunk column (16 m square, every
//! layer), so an edit rebuilds only the tiles it touches.
//!
//! ```text
//! TileInput (SDF columns, 3 × 3 chunks) → Field (floors) → erode by the
//! agent radius → regions → contours → convex polygons → detail mesh
//! ```
//!
//! Structures stand in the tiles as convex hulls ([`Obstacle`]), and their
//! doors are areas that open and shut without a rebuild.
//!
//! [`NavMesh`] links tiles together, and [`NavQuery`], [`straight_path`] and
//! [`raycast`] answer path queries on it, as Detour does. [`NavTiles`] keeps
//! the tiles around the players current as the terrain changes, and [`Crowd`]
//! moves a swarm over them.
//!
//! The concepts and the structure of the contour, triangulation and merge
//! steps follow Recast (recastnavigation, © 2009 Mikko Mononen, zlib
//! licence; the notice is in `docs/architecture/navigation.md`). This is a
//! rewrite for our terrain, not the original software: floors come straight
//! from the SDF samples instead of rasterised triangles.
//!
//! Everything up to the polygons is integer maths, the rest uses only
//! `+ − × ÷`, and nothing iterates a hash map, so a tile is bit-identical
//! on every platform (`tests/cross_platform.rs`).

mod contour;
mod crowd;
pub mod debug;
mod detail;
mod field;
mod mesh;
mod poly;
mod query;
mod regions;
mod solid;
mod stream;

use std::sync::OnceLock;

use fate_core::math::I64Vec3;
use fate_core::{Vec3, WorldPos};
use serde::Deserialize;

pub use crowd::{Agent, AgentParams, Crowd, CrowdConfig, Goal};
pub use field::TileInput;
pub use mesh::{NavMesh, PolyRef, Portal};
pub use query::{NavPoint, NavQuery, Path, RayHit, move_along, raycast, straight_path};
pub use solid::Obstacle;
pub use stream::{NavTiles, StreamConfig};

use crate::voxel::{CHUNK, VOXEL};

/// Height steps per metre.
pub const Y_PER_M: f32 = 16.0;
/// Most vertices of a polygon.
pub const MAX_VERTS: usize = 6;
/// A polygon edge with nothing behind it.
pub const NO_LINK: u16 = u16::MAX;
/// Set on an edge that lies on the tile's side: the low two bits say which
/// (0: −x, 1: +z, 2: +x, 3: −z).
pub const PORTAL: u16 = 0x8000;

/// Build settings, from `data/nav.ron`.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NavConfig {
    /// File format version.
    pub version: u32,
    /// Polygons keep this far from walls and drops, m.
    pub agent_radius_m: f32,
    /// Headroom a floor needs, m.
    pub agent_height_m: f32,
    /// The tallest step between neighbouring cells, m.
    pub max_climb_m: f32,
    /// The least up component of a walkable floor's normal.
    pub min_normal_y: f32,
    /// Closed patches smaller than this are dropped, m².
    pub min_area_m2: f32,
    /// How far a simplified wall may stray, m.
    pub edge_error_m: f32,
    /// Detail sample spacing, m.
    pub detail_step_m: f32,
    /// Largest height error the detail mesh leaves at a sample, m.
    pub detail_error_m: f32,
    /// How tiles stream around the players.
    pub stream: StreamConfig,
    /// How swarms move.
    pub crowd: CrowdConfig,
}

impl NavConfig {
    /// The erosion distance in half cells, rounded up.
    fn erode(&self) -> u16 {
        (2.0 * self.agent_radius_m / VOXEL).ceil() as u16
    }

    /// Cells read around the tile, so that its own cells erode and connect
    /// exactly as their neighbours' copies do.
    pub fn border(&self) -> usize {
        (self.agent_radius_m / VOXEL).ceil() as usize + 3
    }
}

/// The compiled-in `data/nav.ron`.
pub fn config() -> &'static NavConfig {
    static C: OnceLock<NavConfig> = OnceLock::new();
    C.get_or_init(|| {
        ron::from_str(include_str!("../../../../data/nav.ron")).expect("data/nav.ron parses")
    })
}

/// A tile's address: its chunk column.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TileCoord {
    /// Chunk x.
    pub x: i64,
    /// Chunk z.
    pub z: i64,
}

impl TileCoord {
    /// The tile at chunk column `(x, z)`.
    pub const fn new(x: i64, z: i64) -> Self {
        Self { x, z }
    }
}

/// A convex polygon of a tile.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct NavPoly {
    /// Indices into [`NavTile::verts`]; the first `n` are used.
    pub verts: [u16; MAX_VERTS],
    /// What is behind edge `i` (from vertex `i` to `i + 1`): a polygon of
    /// this tile, [`PORTAL`] plus the tile's side, or [`NO_LINK`].
    pub links: [u16; MAX_VERTS],
    /// How many vertices.
    pub n: u8,
    /// The door it lies in: its place in [`NavTile::doors`] plus 1, or 0
    /// for open ground.
    pub area: u8,
}

impl NavPoly {
    /// The used vertex indices.
    pub fn verts(&self) -> &[u16] {
        &self.verts[..self.n as usize]
    }

    /// The used edge links.
    pub fn links(&self) -> &[u16] {
        &self.links[..self.n as usize]
    }
}

/// A polygon's part of the detail mesh.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct DetailRange {
    /// First vertex in [`NavTile::detail_verts`]; the polygon's own
    /// vertices come first, in order.
    pub vert: u32,
    /// First triangle in [`NavTile::detail_tris`].
    pub tri: u32,
    /// Triangles.
    pub tris: u32,
}

/// One chunk column's navmesh.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavTile {
    /// Which tile.
    pub coord: TileCoord,
    /// The chunk layer that heights count from.
    pub base: i64,
    /// Polygon vertices: x and z in cells from the tile's corner (0 to 32),
    /// y in 1/16 m from layer `base`.
    pub verts: Vec<[u16; 3]>,
    /// The polygons.
    pub polys: Vec<NavPoly>,
    /// Each polygon's detail mesh.
    pub detail: Vec<DetailRange>,
    /// Detail vertices, m from [`NavTile::origin`].
    pub detail_verts: Vec<[f32; 3]>,
    /// Detail triangles, counting from the range's first vertex.
    pub detail_tris: Vec<[u16; 3]>,
    /// The doors that polygons lie in.
    pub doors: Vec<u64>,
}

impl NavTile {
    /// The point that the tile's positions are relative to.
    pub fn origin(&self) -> WorldPos {
        WorldPos::new(
            I64Vec3::new(self.coord.x, self.base, self.coord.z),
            Vec3::ZERO,
        )
    }

    /// Vertex `i`, m from [`NavTile::origin`].
    pub fn vert(&self, i: u16) -> Vec3 {
        let v = self.verts[i as usize];
        Vec3::new(
            v[0] as f32 * VOXEL,
            v[1] as f32 / Y_PER_M,
            v[2] as f32 * VOXEL,
        )
    }

    /// The walkable area seen from above, m².
    pub fn area_m2(&self) -> f32 {
        let mut a = 0.0;
        for p in &self.polys {
            let v = p.verts();
            for k in 1..v.len() - 1 {
                let (o, b, c) = (self.vert(v[0]), self.vert(v[k]), self.vert(v[k + 1]));
                a += ((b.x - o.x) * (c.z - o.z) - (c.x - o.x) * (b.z - o.z)).abs() * 0.5;
            }
        }
        a
    }

    /// Stable hash of the whole tile, for determinism tests.
    pub fn hash(&self) -> u64 {
        let mut h = fate_core::hash::StateHasher::new();
        for v in [self.coord.x, self.base, self.coord.z] {
            h.bytes(&v.to_le_bytes());
        }
        for v in self.verts.iter().flatten() {
            h.bytes(&v.to_le_bytes());
        }
        for p in &self.polys {
            for v in p.verts().iter().chain(p.links()) {
                h.bytes(&v.to_le_bytes());
            }
        }
        for v in self.detail_verts.iter().flatten() {
            h.bytes(&v.to_bits().to_le_bytes());
        }
        for v in self.detail_tris.iter().flatten() {
            h.bytes(&v.to_le_bytes());
        }
        // Nothing for a tile without doors, whose hashes are pinned in tests.
        for d in &self.doors {
            h.bytes(&d.to_le_bytes());
        }
        for p in self.polys.iter().filter(|p| p.area != 0) {
            h.bytes(&[p.area]);
        }
        h.finish()
    }
}

/// Builds a tile. Pure: the same input gives the same tile anywhere, so it
/// can run on a worker.
pub fn build_tile(input: &TileInput, cfg: &NavConfig) -> NavTile {
    let mut f = field::Field::new(input, cfg);
    f.erode(cfg.erode());
    regions::build(&mut f, (cfg.min_area_m2 / (VOXEL * VOXEL)) as u32);
    let contours = contour::build(&f, cfg.edge_error_m / VOXEL);
    let mut tile = NavTile {
        coord: input.coord,
        base: input.base,
        doors: f.doors.clone(),
        ..NavTile::default()
    };
    poly::build(&contours, f.climb, &mut tile);
    detail::build(&f, cfg, &mut tile);
    tile
}

/// Cells along a tile's side.
pub(crate) const CELLS: usize = CHUNK;
