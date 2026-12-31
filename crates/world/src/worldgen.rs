//! Procedural world generation (FATE-28, spec 06b §7).
//!
//! [`Generator`] is a pure function of the seed and a chunk coordinate: the
//! same `(seed, ChunkCoord)` gives the same chunk on every platform. It
//! implements [`ChunkSource`], so [`WorldData`](crate::WorldData) and the
//! residency manager use it directly.
//!
//! The height of a column is built in layers (numbers from
//! `data/worldgen.ron`):
//!
//! 1. **Continents**: fBm, 4 octaves, 4 km. Raised around spawn so the Dead
//!    Town is always on land.
//! 2. **Mountains**: ridged noise, 1 km, 120 m, weighted by the biome.
//! 3. **Rivers**: channels 3 m deep along the zero lines of a noise field, plus
//!    one placed river that crosses the settlement road at a ford.
//! 4. **Biomes**: temperate plains or rocky hills, from temperature minus
//!    moisture.
//! 5. **Ore veins**: a 3D noise threshold below 4 m depth.
//! 6. **Ruins**: the Dead Town at the origin (flattened, a grid of asphalt
//!    roads, prefab placements) and a settlement site 1.2 km away on a dirt
//!    road.
//! 7. **Caves** (FATE-133, generator version 2): worm tunnels and caverns
//!    carved out of the ground in cave districts, between a roof and a
//!    floor depth, with entrances where the roof thins to nothing. None
//!    within `clear_outer_m` of the route, so the missions' ground is the
//!    same as before. A world saved by generator version 1 keeps generating
//!    without them ([`Generator::with_gen_version`]).
//! 8. **Open-world shaping** (FATE-128, [`Generator::open_world`] only):
//!    eroded uplands from derivative-damped fBm, broad valleys along the
//!    river field, and mesa regions with terraces and plateaus on cliffs.
//!    Faded out near the route like mountains; mission worlds never run it.
//!    The same generator builds the road network and its tunnels
//!    ([`crate::roads`]): columns are cut and filled to the roads, chunks
//!    carve the tunnels, and a portal prefab stands at each tunnel mouth.
//!
//! Every value comes from `+ − × ÷`, `floor`, `sqrt` and `libm`, so wasm and
//! native agree bit for bit (`tests/cross_platform.rs`).

use std::sync::OnceLock;

use fate_core::rng::{self, Rng};
use fate_core::{Quat, Vec2, Vec3, WorldPos};
use serde::{Deserialize, Serialize};

use crate::noise::{eroded2, fbm2, ridged2, smoothstep, value3};
use crate::voxel::{Chunk, ChunkCoord, I64Vec3, Material, SAMPLES, index, quantise};
use crate::water::{ColumnWater, WaterGrid, WaterKind, WaterParams};
use crate::world_data::{ChunkSource, sample_index};

// ---------------------------------------------------------------------------
// Parameters (data/worldgen.ron)

/// Continent layer.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ContinentParams {
    /// Wavelength, m.
    pub scale_m: f32,
    /// fBm octaves.
    pub octaves: u32,
    /// Height of a continent value of 1, m.
    pub amplitude_m: f32,
    /// Height of a continent value of 0, m.
    pub offset_m: f32,
    /// Radius around spawn kept on land, m.
    pub spawn_land_radius_m: f32,
    /// Lowest continent value within that radius.
    pub spawn_land_min: f32,
}

/// A fractal noise layer.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NoiseLayer {
    /// Wavelength, m.
    pub scale_m: f32,
    /// Octaves.
    pub octaves: u32,
    /// Amplitude, m.
    pub amplitude_m: f32,
}

/// Biome selection.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BiomeParams {
    /// Temperature noise wavelength, m.
    pub temperature_scale_m: f32,
    /// Moisture noise wavelength, m.
    pub moisture_scale_m: f32,
    /// Hills start where temperature − moisture passes this.
    pub hills_from: f32,
    /// ...and are full here.
    pub hills_full: f32,
}

/// Rivers.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RiverParams {
    /// Wavelength of the river field, m.
    pub scale_m: f32,
    /// Channel half-width in noise units.
    pub width: f32,
    /// Bank width in noise units.
    pub bank: f32,
    /// Channel depth, m.
    pub depth_m: f32,
}

/// Surface layering.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SurfaceParams {
    /// Grass thickness, m.
    pub grass_depth_m: f32,
    /// Dirt (below the top layer) down to this depth, m.
    pub dirt_depth_m: f32,
    /// Ground within this of sea level is beach sand, m.
    pub beach_m: f32,
    /// Hill slopes steeper than this show rock.
    pub rock_slope: f32,
}

/// One ore kind and its share of veins.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OreKind {
    /// The ore.
    pub material: Material,
    /// Share of vein volume, 0..1.
    pub share: f32,
}

/// Ore veins.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OreParams {
    /// No ore shallower than this, m.
    pub min_depth_m: f32,
    /// Vein noise wavelength, m.
    pub scale_m: f32,
    /// Vein where the noise passes this.
    pub vein_threshold: f32,
    /// Kind selector wavelength, m.
    pub kinds_scale_m: f32,
    /// Kinds by share.
    pub kinds: Vec<OreKind>,
}

/// The Dead Town.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TownParams {
    /// Flat radius, m.
    pub radius_m: f32,
    /// Blend back to terrain over this, m.
    pub blend_m: f32,
    /// Road grid spacing, m.
    pub block_m: f32,
    /// Road lines per axis.
    pub roads: u32,
    /// Road width, m.
    pub road_width_m: f32,
    /// Asphalt thickness, m.
    pub asphalt_depth_m: f32,
    /// Fewest houses.
    pub houses_min: u32,
    /// Most houses.
    pub houses_max: u32,
    /// Car wrecks.
    pub wrecks: u32,
}

/// The settlement site and its road.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SettlementParams {
    /// Distance from the town centre, m.
    pub distance_m: f32,
    /// Flat pad radius, m.
    pub pad_radius_m: f32,
    /// Pad blend, m.
    pub pad_blend_m: f32,
    /// Dirt road width, m.
    pub road_width_m: f32,
    /// Road cut-and-fill blend, m.
    pub road_blend_m: f32,
    /// Where along the road the river crosses, 0..1.
    pub ford_at: f32,
    /// Water depth over the ford, m.
    pub ford_depth_m: f32,
    /// Ford width along the river, m.
    pub ford_width_m: f32,
    /// Placed river length each side of the road, m.
    pub river_half_length_m: f32,
    /// Placed river meander amplitude, m.
    pub river_meander_m: f32,
    /// No mountains or wild rivers within this of the route, m.
    pub clear_inner_m: f32,
    /// Full strength beyond this, m.
    pub clear_outer_m: f32,
}

/// Caves (FATE-133): worm tunnels where two 3D noise fields are both near
/// zero, and caverns where a third passes a threshold, in districts picked
/// by a 2D field.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CaveParams {
    /// District field wavelength, m.
    pub district_scale_m: f32,
    /// Caves where the district field passes this.
    pub district_threshold: f32,
    /// Caves fade in over this beyond `clear_outer_m` from the route, m.
    pub fade_m: f32,
    /// No cave shallower than this under the ground (but at entrances), m.
    pub roof_m: f32,
    /// No cave deeper than this under the ground, m.
    pub floor_m: f32,
    /// Worm field wavelength, m.
    pub worm_scale_m: f32,
    /// Worm half-width in noise units: a tunnel where both fields are
    /// within this of zero.
    pub worm_width: f32,
    /// Vertical frequency multiplier: above 1 keeps tunnels flatter.
    pub worm_squash: f32,
    /// Cavern field wavelength, m.
    pub cavern_scale_m: f32,
    /// A cavern where the cavern field passes this.
    pub cavern_threshold: f32,
    /// Entrance field wavelength, m.
    pub entrance_scale_m: f32,
    /// The roof thins to nothing where the entrance field passes this.
    pub entrance_threshold: f32,
}

/// Eroded uplands (FATE-128, open worlds only): erosion-like fBm on all
/// land, strongest in the rocky hills.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct UplandParams {
    /// Wavelength, m.
    pub scale_m: f32,
    /// Octaves.
    pub octaves: u32,
    /// Height at the field's top in full rocky hills, m.
    pub amplitude_m: f32,
    /// Share of the amplitude on the plains, 0..1.
    pub plains_share: f32,
    /// How strongly slope damps the finer octaves.
    pub erosion: f32,
}

/// Broad valleys along the river field (FATE-128, open worlds only), so
/// rivers run in valley floors.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ValleyParams {
    /// Half-width in river-field noise units (rivers are `rivers.width`).
    pub width: f32,
    /// Deepest cut, m; never more than `relief_share` of the hills there.
    pub depth_m: f32,
    /// Share of the uplands and mountains a valley may cut away.
    pub relief_share: f32,
}

/// Mesas and terraces (FATE-128, open worlds only): in mesa regions the
/// ground steps in terraces, and flat-topped plateaus rise on cliffs.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MesaParams {
    /// Region field wavelength, m.
    pub region_scale_m: f32,
    /// Mesa regions where the region field passes `region_from`, full at
    /// `region_full`.
    pub region_from: f32,
    /// See `region_from`.
    pub region_full: f32,
    /// Plateau outline field wavelength, m.
    pub shape_scale_m: f32,
    /// A plateau where the outline field passes this.
    pub shape_threshold: f32,
    /// Outline field change over which the cliff rises (smaller: steeper).
    pub cliff: f32,
    /// Plateau height above the ground around it, m.
    pub height_m: f32,
    /// Terrace step height, m.
    pub terrace_m: f32,
    /// Share of each step that is riser (steep), 0..1.
    pub riser: f32,
}

/// The open-world shaping layer (FATE-128): on only for a generator made
/// with [`Generator::open_world`], so mission worlds keep their ground.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OpenWorldParams {
    /// Eroded uplands.
    pub uplands: UplandParams,
    /// Valleys.
    pub valleys: ValleyParams,
    /// Mesas.
    pub mesas: MesaParams,
    /// The road network and its tunnels.
    pub roads: crate::roads::RoadParams,
}

/// The whole file.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WorldgenParams {
    /// Format version (1).
    pub version: u32,
    /// Sea level, m.
    pub sea_level_m: f32,
    /// Layer 1.
    pub continent: ContinentParams,
    /// Layer 2.
    pub mountains: NoiseLayer,
    /// Small bumps.
    pub detail: NoiseLayer,
    /// Layer 4.
    pub biomes: BiomeParams,
    /// Layer 3.
    pub rivers: RiverParams,
    /// Surface layering.
    pub surface: SurfaceParams,
    /// Layer 5.
    pub ores: OreParams,
    /// Layer 6.
    pub town: TownParams,
    /// The settlement.
    pub settlement: SettlementParams,
    /// Layer 7 (generator version 2).
    pub caves: CaveParams,
    /// Layer 8 (FATE-128): open-world shaping, off unless asked for.
    pub open_world: OpenWorldParams,
}

/// The data file, compiled in.
pub const WORLDGEN_RON: &str = include_str!("../../../data/worldgen.ron");

impl WorldgenParams {
    /// Parses and validates the file.
    pub fn parse(src: &str) -> Result<Self, String> {
        let p: WorldgenParams = ron::from_str(src).map_err(|e| e.to_string())?;
        if p.version != 1 {
            return Err(format!("unsupported version {}", p.version));
        }
        let share: f32 = p.ores.kinds.iter().map(|k| k.share).sum();
        if (share - 1.0).abs() > 1e-3 {
            return Err(format!("ore shares sum to {share}, not 1"));
        }
        if p.town.houses_min > p.town.houses_max || p.town.roads < 2 {
            return Err("town needs houses_min <= houses_max and at least 2 roads".into());
        }
        Ok(p)
    }

    /// The compiled-in parameters.
    ///
    /// On wasm32 built by code `build.rs` generates from the file, so the
    /// browser build carries no deserializer for it (FATE-128, wasm size).
    pub fn builtin() -> &'static WorldgenParams {
        static P: OnceLock<WorldgenParams> = OnceLock::new();
        P.get_or_init(|| {
            #[cfg(target_arch = "wasm32")]
            {
                generated_params()
            }
            #[cfg(not(target_arch = "wasm32"))]
            {
                WorldgenParams::parse(WORLDGEN_RON).expect("data/worldgen.ron is valid")
            }
        })
    }
}

/// `data/worldgen.ron` as code, from `build.rs`.
#[allow(clippy::all)]
pub fn generated_params() -> WorldgenParams {
    include!(concat!(env!("OUT_DIR"), "/worldgen_data.rs"))
}

// ---------------------------------------------------------------------------
// Outputs

/// The two Phase 1 biomes.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Biome {
    /// Temperate plains: grass over dirt.
    Plains,
    /// Rocky hills: mountains, rock on steep slopes.
    RockyHills,
    /// Mesas (FATE-128, open worlds only): terraces and plateaus on cliffs,
    /// dry dirt over rock.
    Mesa,
}

/// A prefab to place (06b §7): structures are prefab objects made of
/// breakable pieces, not voxels.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct PrefabPlacement {
    /// Prefab id, a file in `data/prefabs/`.
    pub prefab_id: String,
    /// Where its origin goes (on the ground).
    pub pos: WorldPos,
    /// Its rotation (about +Y).
    pub rot: Quat,
    /// Seed for its own variation (damage, loot).
    pub seed: u64,
}

/// What generation decided for one column.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Column {
    /// Ground height, m.
    pub height: f32,
    /// Biome.
    pub biome: Biome,
    /// How much of a river channel this is, 0..1.
    pub river: f32,
    /// Surface material.
    pub surface: Material,
    /// Thickness of the surface material, m.
    pub surface_depth: f32,
    /// The water standing in it, if any (FATE-137; render only).
    pub water: Option<ColumnWater>,
}

/// The world generator.
#[derive(Clone, Debug)]
pub struct Generator {
    /// World seed.
    pub seed: u64,
    /// The generator version it makes ([`crate::persist::GEN_VERSION`] by
    /// default; caves from [`CAVES_FROM`]).
    gen_version: u32,
    p: WorldgenParams,
    seeds: [u32; 8],
    town_base: f32,
    settle_base: f32,
    settle: Vec2,
    ford: Vec2,
    road_dir: Vec2,
    placements: Vec<PrefabPlacement>,
    /// Open-world shaping on (FATE-128).
    open: bool,
    /// The open world's roads and tunnels (FATE-128).
    roads: Option<std::sync::Arc<crate::roads::RoadNetwork>>,
}

const S_CONT: usize = 0;
const S_MOUNT: usize = 1;
const S_DETAIL: usize = 2;
const S_TEMP: usize = 3;
const S_MOIST: usize = 4;
const S_RIVER: usize = 5;
const S_ORE: usize = 6;
const S_KIND: usize = 7;

/// The first generator version with caves (FATE-133).
pub const CAVES_FROM: u32 = 2;

/// Seeds of the cave fields, mixed from the ore seed so the existing
/// streams (and so every older world) stay as they were.
const CAVE_SALT: [u32; 5] = [
    0x0c4e_0001,
    0x0c4e_0002,
    0x0c4e_0003,
    0x0c4e_0004,
    0x0c4e_0005,
];

/// Seeds of the open-world fields (FATE-128), mixed from the ore seed so
/// the existing streams stay as they were.
const OPEN_SALT: [u32; 3] = [0x0f3e_0001, 0x0f3e_0002, 0x0f3e_0003];

/// The most a road may turn across a tunnel mouth for it to get a portal,
/// rad (FATE-128): about 20°.
const PORTAL_TURN: f32 = 0.35;

/// Terraces: `h` in steps of `step` m, each flat for `1 − riser` of its
/// rise and climbing steeply over the rest. Continuous, so the ground
/// meshes without cracks.
fn terrace(h: f32, step: f32, riser: f32) -> f32 {
    let k = (h / step).floor();
    let f = h / step - k;
    step * (k + smoothstep(1.0 - riser, 1.0, f))
}

/// How much a value noise field can change per wavelength, at most about:
/// turns a field margin into metres without overshooting the true distance.
const NOISE_SLOPE: f32 = 1.5;

fn dist_to_segment(p: Vec2, a: Vec2, b: Vec2) -> (f32, f32) {
    let ab = b - a;
    let t = ((p - a).dot(ab) / ab.length_squared()).clamp(0.0, 1.0);
    ((p - (a + ab * t)).length(), t)
}

impl Generator {
    /// The generator for `seed` with the compiled-in parameters.
    pub fn new(seed: u64) -> Self {
        Self::with_params(seed, WorldgenParams::builtin().clone())
    }

    /// The generator for `seed` with `p`.
    pub fn with_params(seed: u64, p: WorldgenParams) -> Self {
        let mut r = rng::stream(seed, rng::WORLDGEN);
        let seeds: [u32; 8] = std::array::from_fn(|_| r.next_u64() as u32);
        // The settlement direction.
        let angle = (r.next_u64() >> 40) as f32 / (1u32 << 24) as f32 * 2.0 * core::f32::consts::PI;
        let road_dir = Vec2::new(libm::cosf(angle), libm::sinf(angle));
        let settle = road_dir * p.settlement.distance_m;
        let ford = road_dir * (p.settlement.distance_m * p.settlement.ford_at);
        let mut g = Self {
            seed,
            gen_version: crate::persist::GEN_VERSION,
            p,
            seeds,
            town_base: 0.0,
            settle_base: 0.0,
            settle,
            ford,
            road_dir,
            placements: Vec::new(),
            open: false,
            roads: None,
        };
        let min = g.p.sea_level_m + 3.0;
        g.town_base = g.natural(0.0, 0.0).0.max(min);
        g.settle_base = g.natural(settle.x, settle.y).0.max(min);
        g.placements = g.layout(&mut r);
        g
    }

    /// The open-world generator for `seed` (FATE-128): the same world with
    /// the shaping layer on (eroded uplands, valleys, mesas). The town, the
    /// road and the settlement are where they are without it, since shaping
    /// fades out near the route as mountains do.
    pub fn open_world(seed: u64) -> Self {
        let mut g = Self::new(seed);
        g.open = true;
        // Roads follow the shaped ground, before any road is cut into it.
        let p = g.p.clone();
        let sea = p.sea_level_m;
        let ground = |x: f32, z: f32| g.column(x, z).height;
        let wet = |x: f32, z: f32| {
            let c = g.column(x, z);
            c.height < sea + 0.5 || c.water.is_some()
        };
        let blocked = |at: Vec2| {
            g.route_distance(at) < p.open_world.roads.poi_route_clear_m
                || wet(at.x, at.y)
                || g.column(at.x, at.y).height < sea + 3.0
        };
        let site = crate::roads::RoadSite {
            ground: &ground,
            blocked: &blocked,
            wet: &wet,
            town_radius_m: p.town.radius_m,
            settlement: (g.settle, p.settlement.pad_radius_m),
        };
        let net = crate::roads::RoadNetwork::build(seed, &p.open_world.roads, &site);
        // A portal at each end of every tunnel, out in the open cut: centred
        // half a step outside the mouth, so most of its 17.5 m stands in the
        // cut and a little reaches into the tunnel, and turned to the road
        // across the mouth. Where the road bends more than `PORTAL_TURN`
        // there, a straight portal would stand across it, so that mouth is
        // left bare rock. After the town's placements.
        for (ri, road) in net.roads.iter().enumerate() {
            let pts = &road.points;
            let n = pts.len() as isize;
            for (k, (a, b)) in road.tunnels().into_iter().enumerate() {
                // Each end: its mouth and the step outwards along the road.
                for (end, mouth, step) in [(0u64, a as isize, -1isize), (1, b as isize, 1)] {
                    let at = |i: isize| (0..n).contains(&i).then(|| pts[i as usize]);
                    let (Some(m), Some(out), Some(outer), Some(inner)) = (
                        at(mouth),
                        at(mouth + step),
                        at(mouth + 3 * step),
                        at(mouth - 2 * step),
                    ) else {
                        continue;
                    };
                    // Along the road, outwards to inwards, either side of the mouth.
                    let d_out = (m.pos - outer.pos).normalize_or(Vec2::Y);
                    let d_in = (inner.pos - m.pos).normalize_or(Vec2::Y);
                    if d_out.dot(d_in) < libm::cosf(PORTAL_TURN) {
                        continue;
                    }
                    let d = (d_out + d_in).normalize_or(d_in);
                    let c = (out.pos + m.pos) * 0.5;
                    // The model's lamp face (its +Z) looks out of the tunnel.
                    let yaw = libm::atan2f(-d.x, -d.y);
                    g.placements.push(PrefabPlacement {
                        prefab_id: "tunnel_portal".into(),
                        pos: WorldPos::new(I64Vec3::ZERO, Vec3::new(c.x, (out.h + m.h) * 0.5, c.y)),
                        rot: Quat::from_xyzw(
                            0.0,
                            libm::sinf(yaw * 0.5),
                            0.0,
                            libm::cosf(yaw * 0.5),
                        ),
                        seed: seed ^ ((ri as u64) << 32 | (k as u64) << 1 | end),
                    });
                }
            }
        }
        g.roads = Some(std::sync::Arc::new(net));
        g
    }

    /// The open world's road network (FATE-128), if this generator has one.
    pub fn roads(&self) -> Option<&crate::roads::RoadNetwork> {
        self.roads.as_deref()
    }

    /// True if the open-world shaping layer is on.
    pub fn is_open_world(&self) -> bool {
        self.open
    }

    /// The parameters in use.
    pub fn params(&self) -> &WorldgenParams {
        &self.p
    }

    /// The same generator making version `v`'s terrain (FATE-133): a world
    /// saved by version 1 keeps its ground without caves.
    pub fn with_gen_version(mut self, v: u32) -> Self {
        self.gen_version = v;
        self
    }

    /// The generator version it makes.
    pub fn gen_version(&self) -> u32 {
        self.gen_version
    }

    /// True if it carves caves (version 2 on).
    pub fn caves(&self) -> bool {
        self.gen_version >= CAVES_FROM
    }

    /// Where the player starts: the town centre, on the road.
    pub fn spawn(&self) -> WorldPos {
        WorldPos::new(I64Vec3::ZERO, Vec3::new(0.0, self.town_base, 0.0))
    }

    /// The settlement site's centre, on the ground.
    pub fn settlement(&self) -> WorldPos {
        WorldPos::new(
            I64Vec3::ZERO,
            Vec3::new(self.settle.x, self.settle_base, self.settle.y),
        )
    }

    /// Where the settlement road fords the river, on the road bed.
    pub fn ford(&self) -> WorldPos {
        let h = self.column(self.ford.x, self.ford.y).height;
        WorldPos::new(I64Vec3::ZERO, Vec3::new(self.ford.x, h, self.ford.y))
    }

    /// Every prefab placement in the world (Phase 1: the Dead Town).
    pub fn placements(&self) -> &[PrefabPlacement] {
        &self.placements
    }

    /// The placements whose origin is in LOD 0 chunk columns `min..=max`
    /// (x and z of the chunk coordinates).
    pub fn placements_in(&self, min: (i64, i64), max: (i64, i64)) -> Vec<PrefabPlacement> {
        self.placements
            .iter()
            .filter(|pl| {
                let c = pl.pos.chunk;
                (min.0..=max.0).contains(&c.x) && (min.1..=max.1).contains(&c.z)
            })
            .cloned()
            .collect()
    }

    /// Distance from the route (the town, the road and the settlement), m.
    fn route_distance(&self, p: Vec2) -> f32 {
        let s = &self.p.settlement;
        let d_town = (p.length() - self.p.town.radius_m).max(0.0);
        let d_road = dist_to_segment(p, Vec2::ZERO, self.settle).0;
        let d_settle = ((p - self.settle).length() - s.pad_radius_m).max(0.0);
        d_town.min(d_road).min(d_settle)
    }

    /// Distance from the route (the town, the mission road and the
    /// settlement pad), m (FATE-128: foliage keeps clear of it).
    pub fn route_clearance(&self, p: Vec2) -> f32 {
        self.route_distance(p)
    }

    /// Route clearance: 0 on the town, road and settlement, 1 far from them.
    fn clearance(&self, p: Vec2) -> f32 {
        let s = &self.p.settlement;
        smoothstep(s.clear_inner_m, s.clear_outer_m, self.route_distance(p))
    }

    /// How strongly caves are carved in the column at `(x, z)`, 0..1: 0
    /// within `clear_outer_m` of the route (where the route clearance is
    /// below 1), outside cave districts, and for a version 1 world.
    pub fn cave_strength(&self, x: f32, z: f32) -> f32 {
        if !self.caves() {
            return 0.0;
        }
        let c = &self.p.caves;
        let outer = self.p.settlement.clear_outer_m;
        let route = smoothstep(
            outer,
            outer + c.fade_m,
            self.route_distance(Vec2::new(x, z)),
        );
        if route <= 0.0 {
            return 0.0;
        }
        // Nor under the open world's roads (FATE-128): a cave roof under the
        // asphalt would open a hole in it.
        let road = self.roads.as_ref().map_or(1.0, |n| {
            let rp = &n.params;
            n.nearest(Vec2::new(x, z)).map_or(1.0, |hit| {
                smoothstep(
                    rp.cave_clear_m,
                    rp.cave_clear_m + crate::roads::CAVE_FADE_M,
                    hit.dist,
                )
            })
        });
        if road <= 0.0 {
            return 0.0;
        }
        let d = fbm2(
            x,
            z,
            c.district_scale_m,
            2,
            self.seeds[S_ORE] ^ CAVE_SALT[0],
        );
        route * road * smoothstep(c.district_threshold, c.district_threshold + 0.1, d)
    }

    /// The chunk layers that may hold the surface in a column, and with
    /// `deep`, the caves under it (LOD 0 only).
    fn layers(&self, x: i64, z: i64, lod: u8, deep: bool) -> (i64, i64) {
        let c = ChunkCoord::at_lod(x, 0, z, lod);
        let size = c.size();
        let (x0, z0) = (x as f32 * size, z as f32 * size);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        let n = 8;
        let mut cavey = false;
        for j in 0..=n {
            for i in 0..=n {
                let s = size / n as f32;
                let (px, pz) = (x0 + i as f32 * s, z0 + j as f32 * s);
                let hgt = self.column(px, pz).height;
                lo = lo.min(hgt);
                hi = hi.max(hgt);
                cavey |= deep && lod == 0 && self.caves_near(px, pz);
            }
        }
        // Margins: the quantisation band, and peaks between the probes
        // (ridges can rise a few metres between samples 8 cells apart).
        let margin = 2.0 * c.voxel() + 1.0 + 0.05 * size;
        // Where caves can be, down to their floor, so a tunnel never runs
        // into a chunk that is not loaded (FATE-133). Caves are LOD 0 only:
        // a 2 m tunnel does not show in coarser voxels.
        let below = if cavey { self.p.caves.floor_m } else { 0.0 };
        // A tunnel's floor can lie far below the hill over it (FATE-128).
        if let Some(f) = self
            .roads
            .as_ref()
            .and_then(|n| n.tunnel_floor_in(Vec2::new(x0, z0), Vec2::new(x0 + size, z0 + size)))
        {
            lo = lo.min(f - 1.0);
        }
        (
            ((lo - margin - below) / size).floor() as i64,
            ((hi + margin) / size).floor() as i64,
        )
    }

    /// True if caves may be within a few metres of the column at `(x, z)`:
    /// a looser test than [`Self::cave_strength`] above 0, for the loaded
    /// layers, whose probes are a few metres apart.
    fn caves_near(&self, x: f32, z: f32) -> bool {
        if !self.caves() {
            return false;
        }
        let c = &self.p.caves;
        if self.route_distance(Vec2::new(x, z)) < self.p.settlement.clear_outer_m - 8.0 {
            return false;
        }
        fbm2(
            x,
            z,
            c.district_scale_m,
            2,
            self.seeds[S_ORE] ^ CAVE_SALT[0],
        ) >= c.district_threshold - 0.03
    }

    /// The cave roof depth in the column at `(x, z)`, m: `roof_m`, thinning
    /// to 0 at entrances.
    fn cave_roof(&self, x: f32, z: f32) -> f32 {
        let c = &self.p.caves;
        let e = fbm2(
            x,
            z,
            c.entrance_scale_m,
            2,
            self.seeds[S_ORE] ^ CAVE_SALT[1],
        );
        c.roof_m * (1.0 - smoothstep(c.entrance_threshold, c.entrance_threshold + 0.08, e))
    }

    /// Signed distance to cave air at `p`, m (below 0 inside a cave), for a
    /// column of strength `strength` ([`Self::cave_strength`]), roof `roof`
    /// and ground `height`. Positive everywhere when `strength` is 0.
    fn cave_distance(&self, p: Vec3, strength: f32, roof: f32, height: f32) -> f32 {
        self.cave_shape(self.cave_noise_lerp(p), height - p.y, strength, roof)
    }

    /// The cave field from its noise part `noise` (m) at depth `depth`: kept
    /// within the roof and floor, and shrunk in weak columns.
    fn cave_shape(&self, noise: f32, depth: f32, strength: f32, roof: f32) -> f32 {
        let c = &self.p.caves;
        // Outside the depth band: solid, at the distance to the band.
        let band = (roof - depth).max(depth - c.floor_m);
        // A weak column shrinks its caves to nothing.
        let fade = (1.0 - strength) * 4.0;
        (noise + fade).max(band)
    }

    /// The cave noise at `p`, trilinear between the nodes of the 1 m
    /// lattice (every other LOD 0 sample), as chunks generate it.
    fn cave_noise_lerp(&self, p: Vec3) -> f32 {
        let s = 2.0 * crate::voxel::VOXEL;
        let g = p * (1.0 / s);
        let i = g.floor();
        let f = g - i;
        let at = |dx: f32, dy: f32, dz: f32| {
            self.cave_noise(Vec3::new((i.x + dx) * s, (i.y + dy) * s, (i.z + dz) * s))
        };
        let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let x00 = lerp(at(0.0, 0.0, 0.0), at(1.0, 0.0, 0.0), f.x);
        let x10 = lerp(at(0.0, 1.0, 0.0), at(1.0, 1.0, 0.0), f.x);
        let x01 = lerp(at(0.0, 0.0, 1.0), at(1.0, 0.0, 1.0), f.x);
        let x11 = lerp(at(0.0, 1.0, 1.0), at(1.0, 1.0, 1.0), f.x);
        lerp(lerp(x00, x10, f.y), lerp(x01, x11, f.y), f.z)
    }

    /// The noise part of the cave field at `p`, m: worm tunnels and
    /// caverns, below 0 inside.
    fn cave_noise(&self, p: Vec3) -> f32 {
        let c = &self.p.caves;
        let q = Vec3::new(p.x, p.y * c.worm_squash, p.z) * (1.0 / c.worm_scale_m);
        let a = value3(q, self.seeds[S_ORE] ^ CAVE_SALT[2]);
        let b = value3(q, self.seeds[S_ORE] ^ CAVE_SALT[3]);
        let worm = ((a * a + b * b).sqrt() - c.worm_width) * c.worm_scale_m / NOISE_SLOPE;
        let v = value3(
            p * (1.0 / c.cavern_scale_m),
            self.seeds[S_ORE] ^ CAVE_SALT[4],
        );
        let cavern = (c.cavern_threshold - v) * c.cavern_scale_m / NOISE_SLOPE;
        worm.min(cavern)
    }

    /// The signed distance to cave air at `p` (world metres near the
    /// origin), m: below 0 inside a cave. For tests, tools and scenes.
    pub fn cave_air(&self, p: Vec3) -> f32 {
        let s = self.cave_strength(p.x, p.z);
        if s <= 0.0 {
            return f32::MAX;
        }
        let col = self.column(p.x, p.z);
        let s = s * (1.0 - smoothstep(0.05, 0.3, col.river));
        if s <= 0.0 {
            return f32::MAX;
        }
        self.cave_distance(p, s, self.cave_roof(p.x, p.z), col.height)
    }

    /// Terrain before the town, road and placed river: (height, hills
    /// weight, wild-river channel).
    fn natural(&self, x: f32, z: f32) -> (f32, f32, f32) {
        let p = &self.p;
        let pos = Vec2::new(x, z);
        let mut cont = fbm2(
            x,
            z,
            p.continent.scale_m,
            p.continent.octaves,
            self.seeds[S_CONT],
        );
        // Keep spawn on land: a smooth maximum (no crease) with the minimum,
        // fading out over a radius wobbled by noise (no perfect circle).
        let wobble = 1.0 + 0.3 * fbm2(x, z, 1500.0, 2, self.seeds[S_CONT] ^ 0x77);
        let r0 = pos.length() * wobble;
        let r = p.continent.spawn_land_radius_m;
        let keep = 1.0 - smoothstep(0.5 * r, r, r0);
        let floor = p.continent.spawn_land_min * keep - (1.0 - keep);
        let k = 0.2;
        cont = 0.5 * (cont + floor + ((cont - floor) * (cont - floor) + k * k).sqrt());
        let base = p.continent.offset_m + p.continent.amplitude_m * cont;
        let temp = fbm2(x, z, p.biomes.temperature_scale_m, 2, self.seeds[S_TEMP]);
        let moist = fbm2(x, z, p.biomes.moisture_scale_m, 2, self.seeds[S_MOIST]);
        let hills = smoothstep(p.biomes.hills_from, p.biomes.hills_full, temp - moist);
        let clear = self.clearance(pos);
        let land = smoothstep(p.sea_level_m, p.sea_level_m + 10.0, base);
        let mountain = ridged2(
            x,
            z,
            p.mountains.scale_m,
            p.mountains.octaves,
            self.seeds[S_MOUNT],
        ) * p.mountains.amplitude_m
            * hills
            * clear
            * land;
        let detail = fbm2(
            x,
            z,
            p.detail.scale_m,
            p.detail.octaves,
            self.seeds[S_DETAIL],
        ) * p.detail.amplitude_m;
        let rv = fbm2(x, z, p.rivers.scale_m, 3, self.seeds[S_RIVER]).abs();
        let channel =
            (1.0 - smoothstep(p.rivers.width, p.rivers.width + p.rivers.bank, rv)) * clear;
        let mut h = base + mountain + detail - p.rivers.depth_m * channel;
        if self.open {
            h = self.shape(x, z, h, mountain, hills, clear * land, rv);
        }
        (h, hills, channel)
    }

    /// The mesa region field at `(x, z)`, 0..1, before the route mask.
    fn mesa_field(&self, x: f32, z: f32) -> f32 {
        let m = &self.p.open_world.mesas;
        smoothstep(
            m.region_from,
            m.region_full,
            fbm2(x, z, m.region_scale_m, 2, self.seeds[S_ORE] ^ OPEN_SALT[1]),
        )
    }

    /// How much of a mesa region `pos` is in, 0..1 (0 near the route).
    fn mesa_weight(&self, pos: Vec2) -> f32 {
        self.mesa_field(pos.x, pos.y) * self.clearance(pos)
    }

    /// The open-world shaping layer (FATE-128) on a natural height `h`:
    /// eroded uplands, valleys along the river field `rv`, then terraces
    /// and plateaus in mesa regions. `mask` is 0 on the route and at sea,
    /// where the ground stays as it was.
    #[allow(clippy::too_many_arguments)]
    fn shape(&self, x: f32, z: f32, h: f32, mountain: f32, hills: f32, mask: f32, rv: f32) -> f32 {
        if mask <= 0.0 {
            return h;
        }
        let o = &self.p.open_world;
        let seed = |salt: u32| self.seeds[S_ORE] ^ salt;
        let u = &o.uplands;
        let e = eroded2(x, z, u.scale_m, u.octaves, u.erosion, seed(OPEN_SALT[0])) * 0.5 + 0.5;
        let share = u.plains_share + (1.0 - u.plains_share) * hills;
        let upland = u.amplitude_m * e * e * share * mask;
        let v = &o.valleys;
        let relief = (upland + mountain) * v.relief_share;
        let valley = (1.0 - smoothstep(0.0, v.width, rv)) * relief.min(v.depth_m);
        let mut out = h + upland - valley;
        let m = &o.mesas;
        let region = self.mesa_field(x, z)
            * mask
            * smoothstep(
                self.p.sea_level_m + m.terrace_m,
                self.p.sea_level_m + 2.0 * m.terrace_m,
                out,
            );
        if region > 0.0 {
            let outline = fbm2(x, z, m.shape_scale_m, 3, seed(OPEN_SALT[2]));
            let plateau = smoothstep(m.shape_threshold, m.shape_threshold + m.cliff, outline);
            let raised = out + m.height_m * plateau;
            let stepped =
                terrace(raised - self.p.sea_level_m, m.terrace_m, m.riser) + self.p.sea_level_m;
            out += (stepped - out) * region;
        }
        out
    }

    /// Everything about the column at `(x, z)`.
    pub fn column(&self, x: f32, z: f32) -> Column {
        let p = &self.p;
        let (t, s) = (&p.town, &p.settlement);
        let pos = Vec2::new(x, z);
        let (mut h, hills, mut river) = self.natural(x, z);
        // How deep the wild river cut here; the blends below fill it in as
        // they flatten the ground (water, FATE-137).
        let mut wild_carve = p.rivers.depth_m * river;
        // The town: flat.
        let w_town = 1.0 - smoothstep(t.radius_m, t.radius_m + t.blend_m, pos.length());
        h += (self.town_base - h) * w_town;
        wild_carve *= 1.0 - w_town;
        // The settlement pad.
        let w_pad = 1.0
            - smoothstep(
                s.pad_radius_m,
                s.pad_radius_m + s.pad_blend_m,
                (pos - self.settle).length(),
            );
        h += (self.settle_base - h) * w_pad;
        wild_carve *= 1.0 - w_pad;
        // The dirt road: cut and fill to a straight grade.
        let (d_road, along) = dist_to_segment(pos, Vec2::ZERO, self.settle);
        let half = s.road_width_m * 0.5;
        let w_road = (1.0 - smoothstep(half, half + s.road_blend_m, d_road)) * (1.0 - w_town);
        let grade = self.town_base + (self.settle_base - self.town_base) * along;
        h += (grade - h) * w_road;
        wild_carve *= 1.0 - w_road;
        // The placed river across the road, with a shallow ford on the road.
        let across = Vec2::new(-self.road_dir.y, self.road_dir.x);
        let rel = pos - self.ford;
        let signed_along = rel.dot(across);
        let along_river = signed_along.abs();
        // Meander: shift the channel along the road direction, but not at the
        // ford itself, so the crossing stays square to the road.
        let bend = fbm2(signed_along, 0.0, 320.0, 2, self.seeds[S_RIVER] ^ 0x51)
            * s.river_meander_m
            * smoothstep(s.ford_width_m, s.ford_width_m + 120.0, along_river);
        let d_line = (rel.dot(self.road_dir) - bend).abs();
        let reach = 1.0
            - smoothstep(
                s.river_half_length_m * 0.8,
                s.river_half_length_m,
                along_river,
            );
        let ch = (1.0 - smoothstep(6.0, 14.0, d_line)) * reach;
        let on_ford = 1.0
            - smoothstep(
                s.ford_width_m * 0.5,
                s.ford_width_m * 0.5 + 6.0,
                along_river,
            );
        let depth = p.rivers.depth_m + (s.ford_depth_m - p.rivers.depth_m) * on_ford;
        h -= depth * ch;
        river = river.max(ch);
        // The open world's roads (FATE-128): cut and fill to the road's
        // profile, over the asphalt, the shoulders and a blend back to the
        // ground. Water stops at the road (a culvert under it). Tunnels
        // leave the ground above them alone; the chunks carve them.
        let mut cut = wild_carve + depth * ch;
        let mut paved = None;
        if let Some(hit) = self.roads.as_ref().and_then(|n| n.nearest(pos))
            && !hit.tunnel
        {
            let rp = &p.open_world.roads;
            let half = rp.width_m * 0.5;
            let edge = half + rp.shoulder_m;
            let w = 1.0 - smoothstep(edge, edge + rp.blend_m, hit.dist);
            if w > 0.0 {
                h += (hit.height - h) * w;
                cut *= 1.0 - w;
                river *= 1.0 - w;
                if hit.dist < half {
                    paved = Some(Material::Asphalt);
                } else if hit.dist < edge {
                    paved = Some(Material::Dirt);
                }
            }
        }
        let water = Self::water_at(h, cut);

        // Surface material.
        // The mesa edge wanders with a 60 m noise, so dry ground meets the
        // grass in a ragged line rather than a smooth curve.
        let biome = if self.open
            && self.mesa_weight(pos)
                > 0.5 + 0.2 * fbm2(x, z, 60.0, 2, self.seeds[S_ORE] ^ OPEN_SALT[2] ^ 0x5a)
        {
            Biome::Mesa
        } else if hills > 0.5 {
            Biome::RockyHills
        } else {
            Biome::Plains
        };
        let extent = (t.roads - 1) as f32 * 0.5 * t.block_m + t.road_width_m * 0.5;
        let on_grid = |v: f32| {
            let k = (v / t.block_m).round();
            (v - k * t.block_m).abs() < t.road_width_m * 0.5
                && k.abs() <= ((t.roads - 1) / 2) as f32
        };
        let in_town = x.abs() <= extent && z.abs() <= extent;
        let (surface, surface_depth) = if let Some(m) = paved {
            (m, t.asphalt_depth_m)
        } else if in_town && (on_grid(x) || on_grid(z)) && river < 0.1 {
            (Material::Asphalt, t.asphalt_depth_m)
        } else if ch > 0.3 && on_ford > 0.3 {
            (Material::Rock, 1.0)
        } else if river > 0.5 {
            (Material::Mud, 0.8)
        } else if d_road < half && w_town < 0.99 {
            (Material::Dirt, 0.6)
        } else if h < p.sea_level_m + p.surface.beach_m {
            (Material::Sand, 1.5)
        } else if biome == Biome::Mesa {
            (Material::Dirt, p.surface.grass_depth_m)
        } else {
            (Material::Grass, p.surface.grass_depth_m)
        };
        Column {
            height: h,
            biome,
            river,
            surface,
            surface_depth,
            water,
        }
    }

    /// The water of a column with bed `bed`, cut `cut` m by rivers: the
    /// surface stands `freeboard_m` below the uncut ground, so it is flat
    /// across a channel and continuous over the ford (`data/water.ron`).
    fn water_at(bed: f32, cut: f32) -> Option<ColumnWater> {
        if cut <= 0.0 {
            return None;
        }
        let w = WaterParams::builtin();
        let level = bed + cut - w.freeboard_m;
        (level - bed >= w.min_depth_m).then_some(ColumnWater {
            level,
            kind: WaterKind::River,
        })
    }

    /// The water grid of chunk `c` from its columns, laid out as in
    /// [`ChunkSource::chunk`]: `n`² columns from sample −1.
    fn water_grid(c: ChunkCoord, cols: &[Column], n: usize) -> Option<Box<WaterGrid>> {
        let fb = WaterParams::builtin().freeboard_m;
        // The uncut ground: smooth across a channel and continuous along it.
        let ground = |col: &Column| col.water.map_or(col.height, |w| w.level + fb);
        let h = c.voxel();
        WaterGrid::build(c, |i, k| {
            let at = |di: usize, dk: usize| ground(&cols[(k + dk) * n + (i + di)]);
            let col = &cols[(k + 1) * n + (i + 1)];
            // Downhill, from the columns either side (the window's apron
            // holds them at the chunk's edge).
            let flow = [
                -(at(2, 1) - at(0, 1)) / (2.0 * h),
                -(at(1, 2) - at(1, 0)) / (2.0 * h),
            ];
            (col.height, col.water, flow)
        })
    }

    /// The material at depth `depth` (m) under a column, at position `p`.
    fn material(&self, col: &Column, rocky: bool, depth: f32, p: Vec3) -> Material {
        let s = &self.p.surface;
        if depth < col.surface_depth {
            return if rocky && col.surface == Material::Grass {
                Material::Rock
            } else {
                col.surface
            };
        }
        if depth < s.dirt_depth_m && !rocky {
            return Material::Dirt;
        }
        let o = &self.p.ores;
        if depth >= o.min_depth_m
            && value3(p * (1.0 / o.scale_m), self.seeds[S_ORE]) > o.vein_threshold
        {
            let k = value3(p * (1.0 / o.kinds_scale_m), self.seeds[S_KIND]) * 0.5 + 0.5;
            let mut acc = 0.0;
            for kind in &o.kinds {
                acc += kind.share;
                if k < acc {
                    return kind.material;
                }
            }
            return o.kinds.last().map_or(Material::Rock, |k| k.material);
        }
        Material::Rock
    }

    /// The Dead Town's prefab placements, rule-placed from the seed.
    fn layout(&self, r: &mut impl Rng) -> Vec<PrefabPlacement> {
        let t = &self.p.town;
        let lines = ((t.roads - 1) / 2) as i32;
        let mut out = Vec::new();
        let at = |x: f32, z: f32| WorldPos::new(I64Vec3::ZERO, Vec3::new(x, self.town_base, z));
        let yaw = |q: u64| Quat::from_rotation_y((q % 4) as f32 * core::f32::consts::FRAC_PI_2);
        // Blocks between grid lines, nearest the centre first.
        let mut blocks: Vec<(i32, i32)> = Vec::new();
        for bz in -lines..lines {
            for bx in -lines..lines {
                blocks.push((bx, bz));
            }
        }
        // The gas station takes the block nearest the settlement road.
        let toward = self.road_dir * (t.block_m * 0.9);
        let centre = |b: (i32, i32)| {
            Vec2::new(
                (b.0 as f32 + 0.5) * t.block_m,
                (b.1 as f32 + 0.5) * t.block_m,
            )
        };
        let gi = (0..blocks.len())
            .min_by(|a, b| {
                (centre(blocks[*a]) - toward)
                    .length_squared()
                    .total_cmp(&(centre(blocks[*b]) - toward).length_squared())
            })
            .unwrap_or(0);
        let g = blocks.remove(gi);
        let gc = centre(g);
        out.push(PrefabPlacement {
            prefab_id: "gas_station".into(),
            pos: at(gc.x, gc.y),
            rot: yaw(r.next_u64()),
            seed: r.next_u64(),
        });
        // Houses on shuffled blocks.
        let span = (t.houses_max - t.houses_min + 1) as u64;
        let n = t.houses_min as usize + (r.next_u64() % span) as usize;
        for i in (1..blocks.len()).rev() {
            let j = (r.next_u64() % (i as u64 + 1)) as usize;
            blocks.swap(i, j);
        }
        for (k, b) in blocks.iter().take(n).enumerate() {
            let c = centre(*b);
            let jitter = |v: u64| ((v >> 40) as f32 / (1u32 << 24) as f32 - 0.5) * t.block_m * 0.3;
            let (jx, jz) = (jitter(r.next_u64()), jitter(r.next_u64()));
            out.push(PrefabPlacement {
                prefab_id: if k % 3 == 2 {
                    "house.large"
                } else {
                    "house.small"
                }
                .into(),
                pos: at(c.x + jx, c.y + jz),
                rot: yaw(r.next_u64()),
                seed: r.next_u64(),
            });
        }
        // Car wrecks on the roads.
        let extent = lines as f32 * t.block_m;
        for _ in 0..t.wrecks {
            let line = (r.next_u64() % (2 * lines as u64 + 1)) as i32 - lines;
            let along = ((r.next_u64() >> 40) as f32 / (1u32 << 24) as f32 * 2.0 - 1.0) * extent;
            let off =
                ((r.next_u64() >> 40) as f32 / (1u32 << 24) as f32 - 0.5) * t.road_width_m * 0.6;
            let (x, z) = if r.next_u64() & 1 == 0 {
                (line as f32 * t.block_m + off, along)
            } else {
                (along, line as f32 * t.block_m + off)
            };
            let angle =
                (r.next_u64() >> 40) as f32 / (1u32 << 24) as f32 * 2.0 * core::f32::consts::PI;
            out.push(PrefabPlacement {
                prefab_id: "wreck.car".into(),
                pos: at(x, z),
                rot: Quat::from_rotation_y(angle),
                seed: r.next_u64(),
            });
        }
        out
    }
}

impl ChunkSource for Generator {
    fn set_gen_version(&mut self, v: u32) -> bool {
        std::mem::replace(&mut self.gen_version, v) != v
    }

    fn profile(&self) -> crate::persist::WorldProfile {
        if self.is_open_world() {
            crate::persist::WorldProfile::OpenWorld
        } else {
            crate::persist::WorldProfile::Mission
        }
    }

    fn chunk(&self, c: ChunkCoord) -> Chunk {
        let h = c.voxel();
        let g0 = sample_index(c, 0, 0, 0);
        // Columns −1..=33 so every sample column has neighbours for the slope.
        const N: usize = SAMPLES + 2;
        let mut cols = Vec::with_capacity(N * N);
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for k in 0..N {
            for i in 0..N {
                let x = (g0.x + i as i64 - 1) as f32 * h;
                let z = (g0.z + k as i64 - 1) as f32 * h;
                let col = self.column(x, z);
                lo = lo.min(col.height);
                hi = hi.max(col.height);
                cols.push(col);
            }
        }
        let y0 = g0.y as f32 * h;
        let band = 2.0 * h;
        let water = Self::water_grid(c, &cols, N);
        if y0 > hi + band {
            return Chunk::air();
        }
        // Caves (FATE-133): per column (strength, roof), only when the chunk
        // reaches into the cave band of some column.
        let y1 = y0 + (SAMPLES - 1) as f32 * h;
        let cave_cols: Vec<(f32, f32)> =
            if self.caves() && c.lod == 0 && y1 >= lo - self.p.caves.floor_m - band && y0 <= hi {
                let mut v = Vec::with_capacity(SAMPLES * SAMPLES);
                for k in 0..SAMPLES {
                    for i in 0..SAMPLES {
                        let x = (g0.x + i as i64) as f32 * h;
                        let z = (g0.z + k as i64) as f32 * h;
                        let col = &cols[(k + 1) * N + (i + 1)];
                        let s = self.cave_strength(x, z) * (1.0 - smoothstep(0.05, 0.3, col.river));
                        v.push(if s > 0.0 {
                            (s, self.cave_roof(x, z))
                        } else {
                            (0.0, 0.0)
                        });
                    }
                }
                v
            } else {
                Vec::new()
            };
        let floor_m = self.p.caves.floor_m;
        // The cave noise on the 1 m lattice (every other sample), filled in
        // as samples need it; samples between nodes interpolate. Lattice
        // nodes sit on even global samples, so neighbours agree on shared
        // faces.
        const L: usize = SAMPLES / 2 + 1;
        let mut lattice = vec![f32::NAN; if cave_cols.is_empty() { 0 } else { L * L * L }];
        let mut node = |a: usize, b: usize, cc: usize| {
            let n = &mut lattice[(cc * L + b) * L + a];
            if n.is_nan() {
                *n = self.cave_noise(Vec3::new(
                    (g0.x + 2 * a as i64) as f32 * h,
                    (g0.y + 2 * b as i64) as f32 * h,
                    (g0.z + 2 * cc as i64) as f32 * h,
                ));
            }
            *n
        };
        let mut cave_noise_at = |i: usize, j: usize, k: usize| {
            let (a, b, cc) = (i / 2, j / 2, k / 2);
            let (fa, fb, fc) = (i % 2, j % 2, k % 2);
            let mut sum = 0.0;
            let mut n = 0.0;
            for dc in 0..=fc {
                for db in 0..=fb {
                    for da in 0..=fa {
                        sum += node(a + da, b + db, cc + dc);
                        n += 1.0;
                    }
                }
            }
            sum / n
        };
        let mut chunk = Chunk::air();
        let rock_slope = self.p.surface.rock_slope;
        let layer_scale = (1u32 << c.lod) as f32;
        for k in 0..SAMPLES {
            for i in 0..SAMPLES {
                let col = &cols[(k + 1) * N + (i + 1)];
                let sx =
                    (cols[(k + 1) * N + i + 2].height - cols[(k + 1) * N + i].height) / (2.0 * h);
                let sz =
                    (cols[(k + 2) * N + i + 1].height - cols[k * N + i + 1].height) / (2.0 * h);
                let slope2 = sx * sx + sz * sz;
                // Vertical distance scaled toward the true distance to the
                // surface plane.
                let scale = 1.0 / (1.0 + slope2).sqrt();
                let rocky = matches!(col.biome, Biome::RockyHills | Biome::Mesa)
                    && slope2 > rock_slope * rock_slope;
                let x = (g0.x + i as i64) as f32 * h;
                let z = (g0.z + k as i64) as f32 * h;
                let (strength, roof) = cave_cols
                    .get(k * SAMPLES + i)
                    .copied()
                    .unwrap_or((0.0, 0.0));
                // A tunnel through this column (FATE-128): its distance from
                // the centre line and its floor.
                let tunnel = self.roads.as_ref().and_then(|n| {
                    let hit = n.nearest(Vec2::new(x, z))?;
                    (hit.tunnel && hit.dist < n.params.tunnel_width_m * 0.5 + 2.0 * h)
                        .then_some((n, hit.dist, hit.height))
                });
                for j in 0..SAMPLES {
                    let y = (g0.y + j as i64) as f32 * h;
                    let mut d = (y - col.height) * scale;
                    // Carve only solid samples near or inside the cave band:
                    // elsewhere the cave cannot reach within the stored band.
                    if strength > 0.0 && d < band {
                        let depth = col.height - y;
                        if depth >= roof - band && depth <= floor_m + band {
                            let noise = cave_noise_at(i, j, k);
                            d = d.max(-self.cave_shape(noise, depth, strength, roof));
                        }
                    }
                    let mut tunnel_floor = false;
                    if let Some((n, lateral, floor)) = tunnel {
                        let up = y - floor;
                        d = d.max(-n.tunnel_section(lateral, up));
                        tunnel_floor = up > -0.6 && lateral < n.params.tunnel_width_m * 0.5;
                    }
                    let idx = index(i, j, k);
                    let q = quantise(d / h);
                    chunk.sdf[idx] = q;
                    if q < 0 && tunnel_floor {
                        chunk.mat[idx] = Material::Asphalt as u8;
                    } else if q < 0 {
                        // Layer depths scale with the cell size, so a coarse
                        // LOD, whose solid samples sit up to a cell below the
                        // surface, still shows the surface layer.
                        let depth = (col.height - y) / layer_scale;
                        chunk.mat[idx] = self.material(col, rocky, depth, Vec3::new(x, y, z)) as u8;
                    }
                }
            }
        }
        chunk.water = water;
        chunk
    }

    fn water(&self, c: ChunkCoord) -> Option<Box<WaterGrid>> {
        let h = c.voxel();
        let g0 = sample_index(c, 0, 0, 0);
        const N: usize = SAMPLES + 2;
        let mut cols = Vec::with_capacity(N * N);
        for k in 0..N {
            for i in 0..N {
                let x = (g0.x + i as i64 - 1) as f32 * h;
                let z = (g0.z + k as i64 - 1) as f32 * h;
                cols.push(self.column(x, z));
            }
        }
        Self::water_grid(c, &cols, N)
    }

    fn surface_layers(&self, x: i64, z: i64, lod: u8) -> (i64, i64) {
        self.layers(x, z, lod, false)
    }

    fn deep_layers(&self, x: i64, z: i64, lod: u8) -> (i64, i64) {
        self.layers(x, z, lod, true)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_generated_params_match_the_file() {
        assert_eq!(&super::generated_params(), WorldgenParams::builtin());
    }

    use super::*;
    use crate::materials::{MaterialTable, TireSurface};
    use crate::voxel::CHUNK;

    /// An absolute position near the origin as metres.
    fn abs(w: WorldPos) -> Vec3 {
        w.chunk.as_vec3() * fate_core::CHUNK_SIZE + w.local
    }

    #[test]
    fn the_data_file_loads() {
        let p = WorldgenParams::builtin();
        assert_eq!(p.continent.scale_m, 4000.0);
        assert_eq!(p.continent.octaves, 4);
        assert_eq!(p.mountains.scale_m, 1000.0);
        assert_eq!(p.mountains.amplitude_m, 120.0);
        assert_eq!(p.rivers.depth_m, 3.0);
        assert_eq!(p.ores.min_depth_m, 4.0);
        assert_eq!(p.town.road_width_m, 12.0);
        assert_eq!(p.settlement.distance_m, 1200.0);
        let bad = WORLDGEN_RON.replacen("sea_level_m: 0.0,", "sea_level_m: 0.0, extra: 1,", 1);
        assert!(WorldgenParams::parse(&bad).is_err());
    }

    #[test]
    fn the_dead_town_is_at_spawn_for_any_seed() {
        for seed in [0u64, 1, 2, 7, 42, 1234, 99_999, u64::MAX] {
            let g = Generator::new(seed);
            let p = g.params().clone();
            let houses = g
                .placements()
                .iter()
                .filter(|pl| pl.prefab_id.starts_with("house."))
                .count();
            assert!(
                (p.town.houses_min as usize..=p.town.houses_max as usize).contains(&houses),
                "seed {seed}: {houses} houses"
            );
            assert_eq!(
                g.placements()
                    .iter()
                    .filter(|pl| pl.prefab_id == "gas_station")
                    .count(),
                1
            );
            assert_eq!(
                g.placements()
                    .iter()
                    .filter(|pl| pl.prefab_id == "wreck.car")
                    .count(),
                8
            );
            // On land, flat, with asphalt at the centre crossing.
            let c = g.column(0.0, 0.0);
            assert!(
                c.height > p.sea_level_m + 2.0,
                "seed {seed}: town at {}",
                c.height
            );
            assert_eq!(c.surface, Material::Asphalt, "seed {seed}");
            assert_eq!(
                MaterialTable::builtin().get(c.surface).map(|m| m.surface),
                Some(TireSurface::Asphalt)
            );
            for (x, z) in [(50.0, 20.0), (-70.0, 90.0), (110.0, -100.0)] {
                assert!(
                    (g.column(x, z).height - c.height).abs() < 0.01,
                    "seed {seed}: town not flat at ({x}, {z})"
                );
            }
            // Every placement is in the town and on its ground.
            for pl in g.placements() {
                let v = abs(pl.pos);
                assert!(v.x.abs() < 150.0 && v.z.abs() < 150.0, "{pl:?}");
                assert_eq!(v.y, c.height);
            }
        }
    }

    /// FATE-137: the ford holds its shallow water, the river is deep, and
    /// the surface is level across the channel and continuous over the ford.
    #[test]
    fn the_ford_and_the_river_hold_water() {
        let fb = WaterParams::builtin().freeboard_m;
        for seed in [1u64, 2, 7, 42] {
            let g = Generator::new(seed);
            let s = &g.params().settlement;
            let f = g.column(g.ford.x, g.ford.y);
            let w = f.water.expect("water on the ford");
            assert!(
                (w.level - f.height - (s.ford_depth_m - fb)).abs() < 0.05,
                "seed {seed}"
            );
            // Down the river, past the ford.
            let across = Vec2::new(-g.road_dir.y, g.road_dir.x);
            let at = g.ford + across * (s.ford_width_m + 40.0);
            let mut wet: Vec<(f32, f32)> = Vec::new();
            for d in -16..=16 {
                let p = at + g.road_dir * d as f32;
                let c = g.column(p.x, p.y);
                if let Some(w) = c.water {
                    wet.push((w.level, w.level - c.height));
                }
            }
            assert!(wet.len() >= 8, "seed {seed}: {} wet columns", wet.len());
            let deepest = wet.iter().map(|w| w.1).fold(0.0f32, f32::max);
            let full = g.params().rivers.depth_m;
            assert!(
                (deepest - (full - fb)).abs() < 0.3,
                "seed {seed}: {deepest} m deep"
            );
            let (lo, hi) = wet
                .iter()
                .fold((f32::MAX, f32::MIN), |a, w| (a.0.min(w.0), a.1.max(w.0)));
            assert!(hi - lo < 0.5, "seed {seed}: level spread {} m", hi - lo);
            // From the ford into the river, the surface steps by less than
            // the ground does.
            let mut last: Option<f32> = None;
            for d in 0..40 {
                let p = g.ford + across * d as f32;
                if let Some(w) = g.column(p.x, p.y).water {
                    if let Some(l) = last {
                        assert!((w.level - l).abs() < 0.25, "seed {seed}: step at {d} m");
                    }
                    last = Some(w.level);
                }
            }
        }
    }

    /// FATE-137: no cave opens the bed of a water column, so no water is
    /// ever seen from inside a cave or tunnel.
    #[test]
    fn no_cave_opens_under_water() {
        let mut checked = 0;
        for seed in [1u64, 2, 7] {
            let g = Generator::new(seed);
            for k in -60..=60 {
                for i in -60..=60 {
                    let p = g.ford + Vec2::new(i as f32, k as f32) * 5.0;
                    let c = g.column(p.x, p.y);
                    if c.water.is_none() || g.cave_strength(p.x, p.y) <= 0.0 {
                        continue;
                    }
                    checked += 1;
                    for d in [0.25f32, 0.5, 1.0, 2.0] {
                        let air = g.cave_air(Vec3::new(p.x, c.height - d, p.y));
                        assert!(air > 0.0, "seed {seed}: cave {d} m under water at {p}");
                    }
                }
            }
        }
        eprintln!("{checked} water columns over cave districts checked");
    }

    #[test]
    fn the_settlement_road_is_dirt_and_fords_a_river() {
        for seed in [1u64, 2, 3, 77] {
            let g = Generator::new(seed);
            let s = abs(g.settlement());
            assert!(((s.x * s.x + s.z * s.z).sqrt() - 1200.0).abs() < 0.5);
            // Halfway to the ford the road is dirt and on grade.
            let f = abs(g.ford());
            let mid = Vec2::new(f.x, f.z) * 0.5;
            assert_eq!(
                g.column(mid.x, mid.y).surface,
                Material::Dirt,
                "seed {seed}"
            );
            // At the ford: a rocky bed, shallow, with deep channel beside it.
            let ford = g.column(f.x, f.z);
            assert_eq!(ford.surface, Material::Rock, "seed {seed}");
            let dir = Vec2::new(f.x, f.z).normalize();
            let beside = Vec2::new(f.x, f.z) + Vec2::new(-dir.y, dir.x) * 60.0;
            let deep = g.column(beside.x, beside.y);
            assert!(deep.river > 0.9, "seed {seed}");
            let bank = Vec2::new(f.x, f.z) - dir * 40.0;
            let road_h = g.column(bank.x, bank.y).height;
            assert!(
                road_h - ford.height < 1.5,
                "seed {seed}: ford {} below the road",
                road_h - ford.height
            );
        }
    }

    #[test]
    fn roads_read_as_asphalt_through_world_sampling() {
        // What a wheel on the town road reads: the material WorldData::sample
        // returns just under the surface, mapped to its tyre surface.
        for seed in [1u64, 4, 8] {
            let g = Generator::new(seed);
            let mut w = crate::WorldData::new(seed, Box::new(g.clone()));
            let spawn = g.spawn();
            let (lo, hi) = g.surface_layers(0, 0, 0);
            for y in lo..=hi {
                for (cx, cz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    w.load(ChunkCoord::new(cx, y, cz));
                }
            }
            for (x, z) in [(1.0, 1.0), (3.0, 7.5), (12.0, 2.0)] {
                let at = WorldPos::new(spawn.chunk, spawn.local + Vec3::new(x, 0.05, z));
                let (d, m) = w.sample(at);
                assert!(d.abs() < 0.1, "seed {seed}: on the surface, {d}");
                assert_eq!(m, Material::Asphalt, "seed {seed} at ({x}, {z})");
                assert_eq!(
                    MaterialTable::builtin().get(m).map(|p| p.surface),
                    Some(TireSurface::Asphalt)
                );
            }
            // Off the road, in a block: grass.
            let block = WorldPos::new(spawn.chunk, spawn.local + Vec3::new(20.0, 0.05, 20.0));
            assert_eq!(w.sample(block).1, Material::Grass, "seed {seed}");
        }
    }

    #[test]
    fn generation_is_pure_and_apron_samples_agree() {
        let g = Generator::new(5);
        let a = ChunkCoord::new(3, 0, -2);
        assert_eq!(g.chunk(a).hash(), Generator::new(5).chunk(a).hash());
        let (ca, cb) = (g.chunk(a), g.chunk(ChunkCoord::new(4, 0, -2)));
        for z in 0..SAMPLES {
            for y in 0..SAMPLES {
                assert_eq!(ca.sdf[index(CHUNK, y, z)], cb.sdf[index(0, y, z)]);
                assert_eq!(ca.mat[index(CHUNK, y, z)], cb.mat[index(0, y, z)]);
            }
        }
    }

    #[test]
    fn ores_sit_below_four_metres() {
        let g = Generator::new(9);
        let mut ores = 0;
        for x in -4..4 {
            for z in -4..4 {
                let (lo, _) = g.surface_layers(x, z, 0);
                let c = ChunkCoord::new(x, lo - 1, z);
                let ch = g.chunk(c);
                for k in 0..SAMPLES {
                    for i in 0..SAMPLES {
                        let col = g.column(
                            (x * 32 + i as i64) as f32 * 0.5,
                            (z * 32 + k as i64) as f32 * 0.5,
                        );
                        for j in 0..SAMPLES {
                            let m = Material::from_id(ch.mat[index(i, j, k)]);
                            if matches!(
                                m,
                                Material::OreIron
                                    | Material::OreCopper
                                    | Material::OreBauxite
                                    | Material::RareEarth
                            ) {
                                let y = ((lo - 1) * 32 + j as i64) as f32 * 0.5;
                                assert!(col.height - y >= 4.0, "{m:?} at depth {}", col.height - y);
                                ores += 1;
                            }
                        }
                    }
                }
            }
        }
        assert!(ores > 100, "{ores} ore samples");
    }
}
