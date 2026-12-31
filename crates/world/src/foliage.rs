//! Foliage and props of the open world (FATE-128): trees, rocks and bushes
//! scattered by rules from the seed, as a pure function of `(seed, cell)`,
//! so the server and every client place the same ones.
//!
//! The ground is cut into cells of `cell_m`. In each cell, each species
//! tries `per_ha` × cell area candidates (the fractional part by a draw),
//! scaled by a forest field so trees gather into woods and clearings. A
//! candidate lands at a uniform point in the cell and stays only if the
//! ground there suits the species: its biome, a slope under `max_slope`,
//! dry land, no road within `road_clear_m`, no town or settlement pad.
//! Each draw comes from the cell's own stream, so a cell never depends on
//! its neighbours or on the order cells are made in.
//!
//! **Digging removes the foliage it touches**: an instance is gone once a
//! removing edit reaches its base ([`FoliageInstance::removed_by`]). Every
//! machine applies the same edits in the same order, so they agree on that
//! too.
//!
//! Trees and big rocks collide (a trunk capsule, a rock ball); bushes do
//! not. Grass is the client's alone and is not placed here.
//!
//! A cell's instances end with the roadside props whose base is in it
//! ([`crate::roadside`]): power pylons, guard rails, signs, wrecks, fences
//! and outposts, placed along the roads from the seed. Plants and rocks keep
//! clear of the ground those props stand on.

use std::sync::OnceLock;

use fate_core::rng::{self, Rng};
use fate_core::{Vec2, Vec3, WorldPos};
use serde::Deserialize;

use crate::edit::{Edit, EditOp};
use crate::noise::{fbm2, smoothstep};
use crate::voxel::{I64Vec3, Material};
use crate::worldgen::{Biome, Generator};

/// What a species is, for colliders and drawing.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Deserialize)]
pub enum FoliageKind {
    /// Sways in the wind; a trunk collider.
    Tree,
    /// Still; a ball collider.
    Rock,
    /// Sways; no collider.
    Bush,
    /// A roadside or landmark prop (FATE-128, [`crate::roadside`]): still,
    /// with a box collider, never scattered (its `per_ha` is 0); placed
    /// along the roads and drawn farther out than plants.
    Prop,
}

/// A collider for a species, in its model's frame at scale 1.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
pub enum FoliageCollider {
    /// An upright capsule from the ground: radius and height, m.
    Trunk {
        /// Radius, m.
        radius_m: f32,
        /// Height, m.
        height_m: f32,
    },
    /// A box, half-extents `half_m`, centred `centre_m` above the ground,
    /// turned with the model (flat rocks).
    Box {
        /// Half-extents, m.
        half_m: (f32, f32, f32),
        /// Height of its centre, m.
        centre_m: f32,
    },
    /// A ball centred `centre_m` above the ground, m.
    Ball {
        /// Radius, m.
        radius_m: f32,
        /// Height of its centre, m.
        centre_m: f32,
    },
}

/// One species (`data/foliage.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoliageSpecies {
    /// Id.
    pub id: String,
    /// The streamed model and the node to draw.
    pub model: (String, String),
    /// Kind.
    pub kind: FoliageKind,
    /// Biomes it grows in.
    pub biomes: Vec<Biome>,
    /// Candidates per hectare at full forest strength.
    pub per_ha: f32,
    /// How much the forest field thins it out, 0 (not at all) to 1 (only in
    /// woods).
    pub forest: f32,
    /// Scale range, uniform.
    pub scale: (f32, f32),
    /// Steepest ground it stands on (rise over run).
    pub max_slope: f32,
    /// Least distance from a road's centre line, m.
    pub road_clear_m: f32,
    /// Its collider at scale 1, if it has one.
    pub collider: Option<FoliageCollider>,
    /// Wind sway at the top of a 10 m tree, m (0 for rocks).
    pub sway_m: f32,
    /// Its variant group, its band in it and the group's size: the species
    /// of a group share the land between them in broad areas (birch woods
    /// here, oak woods there), so each area keeps one look. `None`: it
    /// grows everywhere its rules allow.
    #[serde(default)]
    pub group: Option<(String, u8, u8)>,
}

/// `data/foliage.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FoliageParams {
    /// Format version (1).
    pub version: u32,
    /// Cell size, m.
    pub cell_m: f32,
    /// Forest field wavelength, m.
    pub forest_scale_m: f32,
    /// Forest field: none below `forest_from`, full at `forest_full`.
    pub forest_from: f32,
    /// See `forest_from`.
    pub forest_full: f32,
    /// No foliage within this of the route (town, mission road, pad), m.
    pub route_clear_m: f32,
    /// How deep below a foliage base a removing edit must reach to take it
    /// away (the base is this far under the ground), m.
    pub root_m: f32,
    /// Variant areas: the group field's wavelength, m, and how soft the
    /// edge between two variants' areas is (in field units, 0 to 0.5).
    #[serde(default = "default_group_scale")]
    pub group_scale_m: f32,
    /// See `group_scale_m`.
    #[serde(default = "default_group_edge")]
    pub group_edge: f32,
    /// The species.
    pub species: Vec<FoliageSpecies>,
}

impl FoliageParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: FoliageParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        for s in &p.species {
            if s.scale.0 > s.scale.1 || s.per_ha < 0.0 {
                return Err(format!("{}: bad scale or density", s.id));
            }
        }
        Ok(p)
    }

    /// The compiled-in file: parsed at start natively, and on wasm32 built
    /// by code `build.rs` generates from it, so the browser build carries
    /// no deserializer for it (FATE-128, wasm size).
    pub fn builtin() -> &'static FoliageParams {
        static P: OnceLock<FoliageParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                FoliageParams::parse(include_str!("../../../data/foliage.ron"))
                    .expect("data/foliage.ron is valid")
            }
        })
    }
}

/// `data/foliage.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated() -> FoliageParams {
    include!(concat!(env!("OUT_DIR"), "/foliage_data.rs"))
}

fn default_group_scale() -> f32 {
    1600.0
}

fn default_group_edge() -> f32 {
    0.08
}

/// A stable 32-bit hash of a group's name (FNV-1a).
fn name_hash(name: &str) -> u32 {
    name.bytes().fold(0x811c_9dc5u32, |h, b| {
        (h ^ u32::from(b)).wrapping_mul(0x0100_0193)
    })
}

/// How much species `s` grows at `(x, z)`, 0 to 1, by its variant group:
/// the group field (0..1, stretched to spread evenly) falls in the
/// species' band, with soft edges. 1 for a species in no group.
pub fn group_weight(g: &Generator, p: &FoliageParams, s: &FoliageSpecies, x: f32, z: f32) -> f32 {
    let Some((name, band, count)) = &s.group else {
        return 1.0;
    };
    let count = f32::from((*count).max(1));
    let v = fbm2(x, z, p.group_scale_m, 2, (g.seed as u32) ^ name_hash(name));
    let u = smoothstep(-0.45, 0.45, v);
    let centre = (f32::from(*band) + 0.5) / count;
    let half = 0.5 / count;
    1.0 - smoothstep(half - p.group_edge, half + p.group_edge, (u - centre).abs())
}

/// One placed plant or rock.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct FoliageInstance {
    /// Index into [`FoliageParams::species`].
    pub species: u16,
    /// Its base, on the generated ground.
    pub pos: WorldPos,
    /// Rotation about +Y, rad.
    pub yaw: f32,
    /// Uniform scale.
    pub scale: f32,
}

impl FoliageInstance {
    /// Whether the removing edit `e` reaches this instance's base: the point
    /// `root_m` under it, where its roots hold.
    pub fn removed_by(&self, e: &Edit, root_m: f32) -> bool {
        if e.op != EditOp::Remove {
            return false;
        }
        let base =
            self.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + self.pos.local - Vec3::Y * root_m;
        let at = e.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + e.pos.local;
        e.brush_distance(base - at) < 0.0
    }
}

/// A cell's coordinates, in cells.
pub type FoliageCell = (i64, i64);

/// The stream id of foliage draws, mixed with the cell.
const FOLIAGE_STREAM: u64 = 0x0f01_1a6e_0128;

/// The instances of cell `(cx, cz)` of the open world `g`, in a fixed order.
/// Empty for a world without roads (mission worlds: no foliage).
pub fn scatter_cell(g: &Generator, p: &FoliageParams, cell: FoliageCell) -> Vec<FoliageInstance> {
    let Some(roads) = g.roads() else {
        return Vec::new();
    };
    let (cx, cz) = cell;
    let key = (cx as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
        ^ (cz as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
    let mut r = rng::stream(g.seed ^ key, FOLIAGE_STREAM);
    let area_ha = p.cell_m * p.cell_m / 10_000.0;
    let x0 = cx as f32 * p.cell_m;
    let z0 = cz as f32 * p.cell_m;
    let sea = g.params().sea_level_m;
    let roadside = crate::roadside::layout(g);
    let mut out = Vec::new();
    for (si, s) in p.species.iter().enumerate() {
        // Props are placed along the roads, not scattered (they come last in
        // the file, so skipping them shifts no plant's draws).
        if s.kind == FoliageKind::Prop {
            continue;
        }
        // Every species draws the same number of values per candidate, kept
        // or not, so one species' rules never shift another's draws.
        let centre = Vec2::new(x0 + p.cell_m * 0.5, z0 + p.cell_m * 0.5);
        let woods = smoothstep(
            p.forest_from,
            p.forest_full,
            fbm2(
                centre.x,
                centre.y,
                p.forest_scale_m,
                3,
                (g.seed as u32) ^ 0xf0e5,
            ),
        );
        let variant = group_weight(g, p, s, centre.x, centre.y);
        let expect = s.per_ha * area_ha * (1.0 - s.forest + s.forest * woods) * variant;
        let whole = expect.floor();
        let extra = u32::from(unit01(&mut r) < expect - whole);
        let n = whole as u32 + extra;
        for _ in 0..n {
            let (u, v, a, k) = (
                unit01(&mut r),
                unit01(&mut r),
                unit01(&mut r),
                unit01(&mut r),
            );
            let (x, z) = (x0 + u * p.cell_m, z0 + v * p.cell_m);
            let col = g.column(x, z);
            if !s.biomes.contains(&col.biome)
                || col.height < sea + 0.5
                || col.water.is_some()
                || col.river > 0.2
                || matches!(
                    col.surface,
                    Material::Asphalt | Material::Sand | Material::Mud
                )
            {
                continue;
            }
            if g.route_clearance(Vec2::new(x, z)) < p.route_clear_m || roadside.cleared(cell, x, z)
            {
                continue;
            }
            if roads
                .nearest(Vec2::new(x, z))
                .is_some_and(|h| h.dist < s.road_clear_m)
            {
                continue;
            }
            let sx = (g.column(x + 1.0, z).height - g.column(x - 1.0, z).height) * 0.5;
            let sz = (g.column(x, z + 1.0).height - g.column(x, z - 1.0).height) * 0.5;
            if sx * sx + sz * sz > s.max_slope * s.max_slope {
                continue;
            }
            out.push(FoliageInstance {
                species: si as u16,
                pos: WorldPos::new(I64Vec3::ZERO, Vec3::new(x, col.height, z)),
                yaw: a * core::f32::consts::TAU,
                scale: s.scale.0 + (s.scale.1 - s.scale.0) * k,
            });
        }
    }
    // The roadside props after the plants, so indices of plants stay as
    // they were placed.
    if let Some(props) = roadside.cells.get(&cell) {
        out.extend_from_slice(props);
    }
    out
}

/// A uniform draw in [0, 1) from 24 bits.
fn unit01(r: &mut impl Rng) -> f32 {
    (r.next_u64() >> 40) as f32 / (1u32 << 24) as f32
}

/// The cell containing world point `(x, z)`.
pub fn cell_of(p: &FoliageParams, x: f32, z: f32) -> FoliageCell {
    ((x / p.cell_m).floor() as i64, (z / p.cell_m).floor() as i64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_generated_data_matches_the_file() {
        assert_eq!(&generated(), FoliageParams::builtin());
    }

    #[test]
    fn the_data_file_loads() {
        let p = FoliageParams::builtin();
        assert!(p.species.len() >= 6);
        assert!(p.species.iter().any(|s| s.kind == FoliageKind::Tree));
    }

    #[test]
    fn mission_worlds_have_no_foliage() {
        let g = Generator::new(1);
        assert!(scatter_cell(&g, FoliageParams::builtin(), (10, 10)).is_empty());
    }

    #[test]
    fn cells_are_pure() {
        let g = Generator::open_world(26);
        let p = FoliageParams::builtin();
        for cell in [(10, -12), (-30, 8), (40, 40)] {
            assert_eq!(scatter_cell(&g, p, cell), scatter_cell(&g, p, cell));
        }
    }
}
