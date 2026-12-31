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
    /// A stray item of world dressing (FATE-128, [`crate::roadside`]'s
    /// `strays`): tyres, drums, crates, rubble and camps placed along the
    /// roads like props, never scattered, but small, so drawn only as far
    /// as bushes. A box collider where a vehicle would stop on it, none
    /// where it would roll over it.
    Litter,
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
    /// Gentlest ground it stands on (rise over run): cliff faces only on
    /// steep slopes. 0: any.
    #[serde(default)]
    pub min_slope: f32,
    /// Turned so its face (+Z) looks downhill (cliff faces), not any way.
    #[serde(default)]
    pub face_downhill: bool,
    /// How far its base sinks below the ground at scale 1, m, so a model on
    /// a slope meets the ground on its downhill side too.
    #[serde(default)]
    pub sink_m: f32,
    /// Smaller things gathered round each one (boulders round a boulder,
    /// scree at a cliff's foot).
    #[serde(default)]
    pub satellites: Option<Satellites>,
}

/// `satellites` of a species: `count_min` to `count_max` of species
/// `species` within `radius_m` of a centre `downhill_m` downhill of the
/// parent (both times the parent's scale). Each satellite keeps its own
/// species' ground rules (slope, water, roads). Their draws come from a
/// stream of their own per parent, so they shift no other species' draws.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Satellites {
    /// The satellite species (usually `per_ha` 0: only placed this way).
    pub species: String,
    /// Satellites per parent.
    pub count_min: u8,
    /// See `count_min`.
    pub count_max: u8,
    /// Spread round the centre, m at scale 1.
    pub radius_m: f32,
    /// The centre's shift downhill, m at scale 1.
    pub downhill_m: f32,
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
    /// Grass, drawn by the client alone.
    pub grass: GrassParams,
    /// The species.
    pub species: Vec<FoliageSpecies>,
}

/// Grass (`data/foliage.ron` `grass`): the client's alone, no colliders.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GrassParams {
    /// Cell size, m.
    pub cell_m: f32,
    /// Grid spacing of tufts, m.
    pub spacing_m: f32,
    /// Tuft height range, m.
    pub height_m: (f32, f32),
    /// Least distance from a road's centre line, m.
    pub road_clear_m: f32,
    /// Steepest ground, rise over run.
    pub max_slope: f32,
    /// Wind sway, m at 10 m (the shader's unit).
    pub sway_m: f32,
    /// Plains colour, linear RGB.
    pub plains: (f32, f32, f32),
    /// Rocky hills colour.
    pub hills: (f32, f32, f32),
    /// Mesa (dry) colour.
    pub mesa: (f32, f32, f32),
}

/// One grass tuft: where, how tall, turned how, and its biome's colour
/// (0 plains, 1 hills, 2 mesa).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct GrassTuft {
    /// Base, on the generated ground.
    pub pos: Vec3,
    /// Height, m.
    pub height: f32,
    /// Rotation about +Y, rad.
    pub yaw: f32,
    /// Colour index.
    pub colour: u8,
}

/// The grass tufts of grass cell `cell` of the open world `g` (empty for a
/// mission world), minus those a removing edit in `edits` reached.
pub fn grass_cell(
    g: &Generator,
    p: &GrassParams,
    cell: FoliageCell,
    edits: &[Edit],
) -> Vec<GrassTuft> {
    let Some(roads) = g.roads() else {
        return Vec::new();
    };
    let n = (p.cell_m / p.spacing_m).floor().max(1.0) as i64;
    let step = p.cell_m / n as f32;
    let (x0, z0) = (cell.0 as f32 * p.cell_m, cell.1 as f32 * p.cell_m);
    // One generator sample per lattice point: a tuft takes its height from
    // the four around it and its ground from the one at its corner.
    let w = (n + 1) as usize;
    let cols: Vec<crate::worldgen::Column> = (0..w * w)
        .map(|j| g.column(x0 + (j % w) as f32 * step, z0 + (j / w) as f32 * step))
        .collect();
    let mut out = Vec::new();
    for k in 0..n as usize {
        for i in 0..n as usize {
            let key = ((cell.0 * n + i as i64) as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ ((cell.1 * n + k as i64) as u64).wrapping_mul(0xc2b2_ae3d_27d4_eb4f);
            let h = |s: u32| {
                ((key ^ u64::from(s).wrapping_mul(0x1656_67b1)).wrapping_mul(0x2545_f491_4f6c_dd1d)
                    >> 40) as f32
                    / (1u32 << 24) as f32
            };
            let (u, v) = (h(1), h(2));
            let c00 = &cols[k * w + i];
            let (h00, h10) = (c00.height, cols[k * w + i + 1].height);
            let (h01, h11) = (
                cols[(k + 1) * w + i].height,
                cols[(k + 1) * w + i + 1].height,
            );
            let colour = match (c00.surface, c00.biome) {
                (Material::Grass, Biome::Plains) => 0,
                (Material::Grass, _) => 1,
                (Material::Dirt, Biome::Mesa) if h(5) < 0.5 => 2,
                _ => continue,
            };
            if c00.water.is_some() || c00.river > 0.2 {
                continue;
            }
            let (sx, sz) = ((h10 - h00) / step, (h01 - h00) / step);
            if sx * sx + sz * sz > p.max_slope * p.max_slope {
                continue;
            }
            let x = x0 + (i as f32 + u) * step;
            let z = z0 + (k as f32 + v) * step;
            if roads
                .nearest(Vec2::new(x, z))
                .is_some_and(|r| r.dist < p.road_clear_m)
            {
                continue;
            }
            let y = h00 + (h10 - h00) * u + (h01 - h00) * v + (h00 - h10 - h01 + h11) * u * v;
            let pos = Vec3::new(x, y, z);
            let dug = edits.iter().any(|e| {
                e.op == EditOp::Remove && {
                    let at = e.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + e.pos.local;
                    e.brush_distance(pos - Vec3::Y * 0.2 - at) < 0.0
                }
            });
            if dug {
                continue;
            }
            out.push(GrassTuft {
                pos,
                height: p.height_m.0 + (p.height_m.1 - p.height_m.0) * h(3),
                yaw: h(4) * core::f32::consts::TAU,
                colour,
            });
        }
    }
    out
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
        // Props and litter are placed along the roads, not scattered (they
        // come last in the file, so skipping them shifts no plant's draws).
        if matches!(s.kind, FoliageKind::Prop | FoliageKind::Litter) {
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
        for cand in 0..n {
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
            let slope2 = sx * sx + sz * sz;
            if slope2 > s.max_slope * s.max_slope || slope2 < s.min_slope * s.min_slope {
                continue;
            }
            // Downhill, flat and unit (any way on flat ground).
            let down = Vec2::new(-sx, -sz).normalize_or(Vec2::Y);
            let yaw = if s.face_downhill {
                // A turn of `yaw` takes +Z to (sin, cos).
                libm::atan2f(down.x, down.y) + (a - 0.5) * 0.6
            } else {
                a * core::f32::consts::TAU
            };
            let scale = s.scale.0 + (s.scale.1 - s.scale.0) * k;
            out.push(FoliageInstance {
                species: si as u16,
                pos: WorldPos::new(
                    I64Vec3::ZERO,
                    Vec3::new(x, col.height - s.sink_m * scale, z),
                ),
                yaw,
                scale,
            });
            if let Some(sat) = &s.satellites {
                let seed = g.seed ^ key ^ ((si as u64) << 48) ^ (u64::from(cand) << 32);
                satellites(
                    g,
                    p,
                    sat,
                    Vec2::new(x, z) + down * sat.downhill_m * scale,
                    scale,
                    seed,
                    cell,
                    &mut out,
                );
            }
        }
    }
    // The roadside props after the plants, so indices of plants stay as
    // they were placed.
    if let Some(props) = roadside.cells.get(&cell) {
        out.extend_from_slice(props);
    }
    out
}

/// The stream id of satellite draws.
const SATELLITE_STREAM: u64 = 0x005a_7e11_17e5;

/// Whether foliage may stand at `(x, z)` (of `col`): dry land off sand,
/// mud and asphalt, clear of the route and the roadside props, `road_clear`
/// from any road.
fn ground_ok(
    g: &Generator,
    p: &FoliageParams,
    col: &crate::worldgen::Column,
    cell: FoliageCell,
    x: f32,
    z: f32,
    road_clear: f32,
) -> bool {
    let sea = g.params().sea_level_m;
    !(col.height < sea + 0.5
        || col.water.is_some()
        || col.river > 0.2
        || matches!(
            col.surface,
            Material::Asphalt | Material::Sand | Material::Mud
        ))
        && g.route_clearance(Vec2::new(x, z)) >= p.route_clear_m
        && !crate::roadside::layout(g).cleared(cell, x, z)
        && g.roads().is_none_or(|net| {
            net.nearest(Vec2::new(x, z))
                .is_none_or(|h| h.dist >= road_clear)
        })
}

/// Places `sat`'s satellites round `centre` for a parent of `scale`, each
/// on the ground under its own species' rules, appended to `out`.
#[allow(clippy::too_many_arguments)]
fn satellites(
    g: &Generator,
    p: &FoliageParams,
    sat: &Satellites,
    centre: Vec2,
    scale: f32,
    seed: u64,
    cell: FoliageCell,
    out: &mut Vec<FoliageInstance>,
) {
    let Some(si) = p.species.iter().position(|s| s.id == sat.species) else {
        return;
    };
    let s = &p.species[si];
    let mut r = rng::stream(seed, SATELLITE_STREAM);
    let span = u32::from(sat.count_max.saturating_sub(sat.count_min)) + 1;
    let n = u32::from(sat.count_min) + ((unit01(&mut r) * span as f32) as u32).min(span - 1);
    for _ in 0..n {
        let (a, d, t, k) = (
            unit01(&mut r),
            unit01(&mut r),
            unit01(&mut r),
            unit01(&mut r),
        );
        let ang = a * core::f32::consts::TAU;
        // Uniform over the disc.
        let rr = sat.radius_m * scale * libm::sqrtf(d);
        let at = centre + Vec2::new(libm::cosf(ang), libm::sinf(ang)) * rr;
        // A satellite stays in its parent's cell (so a cell never depends on
        // its neighbours).
        if cell_of(p, at.x, at.y) != cell {
            continue;
        }
        let col = g.column(at.x, at.y);
        if !s.biomes.contains(&col.biome)
            || !ground_ok(g, p, &col, cell, at.x, at.y, s.road_clear_m)
        {
            continue;
        }
        let sx = (g.column(at.x + 1.0, at.y).height - g.column(at.x - 1.0, at.y).height) * 0.5;
        let sz = (g.column(at.x, at.y + 1.0).height - g.column(at.x, at.y - 1.0).height) * 0.5;
        if sx * sx + sz * sz > s.max_slope * s.max_slope {
            continue;
        }
        let sc = s.scale.0 + (s.scale.1 - s.scale.0) * k;
        out.push(FoliageInstance {
            species: si as u16,
            pos: WorldPos::new(
                I64Vec3::ZERO,
                Vec3::new(at.x, col.height - s.sink_m * sc, at.y),
            ),
            yaw: t * core::f32::consts::TAU,
            scale: sc,
        });
    }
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

    /// Every variant group has a species in each of its bands, of one kind
    /// and biome set, so no area of a biome goes bare.
    #[test]
    fn variant_groups_are_complete() {
        let p = FoliageParams::builtin();
        let mut groups: std::collections::BTreeMap<&str, Vec<&FoliageSpecies>> = Default::default();
        for s in &p.species {
            if let Some((name, _, _)) = &s.group {
                groups.entry(name.as_str()).or_default().push(s);
            }
        }
        assert!(groups.len() >= 5, "{} groups", groups.len());
        for (name, members) in groups {
            let count = members[0].group.as_ref().unwrap().2;
            let mut bands: Vec<u8> = members
                .iter()
                .map(|s| s.group.as_ref().unwrap().1)
                .collect();
            bands.sort_unstable();
            assert_eq!(bands, (0..count).collect::<Vec<_>>(), "{name}: bands");
            assert!(
                members.iter().all(|s| s.kind == members[0].kind),
                "{name}: kinds"
            );
        }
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
