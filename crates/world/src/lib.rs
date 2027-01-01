//! Fate world: chunked terrain, world streaming and the floating origin.
//!
//! - [`voxel`]: chunk coordinates, the quantised 33³ SDF [`Chunk`] and
//!   [`Material`] ids (FATE-26).
//! - [`materials`]: material properties from `data/materials.ron`.
//! - [`edit`]: brushes and edits; [`world_data`]: [`WorldData`], the loaded
//!   chunks plus the edit log, with `apply`, `sample` and `mined_yield`.
//! - [`residency`]: which chunks stay loaded, at which LOD.
//! - [`colliders`]: budgeted trimesh colliders near dynamic bodies, and
//!   [`tuning`], their numbers from `data/terrain_edits.ron` (FATE-29).
//! - [`serial`]: chunk save records (RLE + zstd).
//! - [`worldgen`]: the procedural world (FATE-28): continents, mountains,
//!   rivers, biomes, ores, the Dead Town and the settlement road, from
//!   `data/worldgen.ron`, on the hand-rolled [`noise`].
//! - [`nav`]: the navmesh, Recast's tiled build over the SDF (FATE-126).
//! - [`source`]: simple terrain sources for tests.
//! - [`mesher`]: production surface nets with seams, skirts and blend data,
//!   and [`mesh_queue`], the meshing jobs on the job pool (FATE-27).
//! - [`mesh::MeshData`], the triangle mesh the renderer uploads, and the
//!   FATE-18 spike: [`sdf`], naive [`surface_nets`] and [`bench`].
//!
//! See `docs/architecture/world.md`.

pub mod ambient;
pub mod bench;
pub mod colliders;
pub mod edit;
pub mod foliage;
pub mod ground_decals;
pub mod islands;
pub mod landmarks;
pub mod look;
pub mod materials;
pub mod mesh;
pub mod mesh_queue;
pub mod mesher;
pub mod nav;
pub mod noise;
pub mod persist;
pub mod prefab;
pub mod residency;
pub mod roads;
pub mod roadside;
pub mod sdf;
pub mod serial;
pub mod source;
pub mod surface_nets;
pub mod tuning;
pub mod voxel;
pub mod water;
pub mod weather;
pub mod world_data;
pub mod worldgen;
pub use edit::{Brush, Edit, EditOp};
pub use materials::{MaterialProps, MaterialTable, TireSurface};
pub use mesh::{MeshData, MeshLod};
pub use residency::{Residency, ResidencyConfig};
pub use voxel::{CHUNK, Chunk, ChunkCoord, Material, VOXEL};
pub use world_data::{ChunkEvent, ChunkSource, WorldData};

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME, fate_sim::CRATE_NAME];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-world");
    }
}
