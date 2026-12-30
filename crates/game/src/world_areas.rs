//! World enemy areas (FATE-128, world lane step 5): where the Hollow live in
//! an open world. Every number is in `data/world_areas.ron`; the design page
//! is `docs/design/world-areas.md`.
//!
//! [`place`] turns a world seed into a list of [`SpawnArea`]s. It is a pure
//! function of the seed, the settlement, the points of interest and the
//! ground: sites are visited in a fixed order, every random number comes
//! from the seed's own stream and the maths is plain arithmetic and libm, so
//! the server and every client place the same areas. [`install`] turns each
//! area into a Hollow [`Nest`](crate::ai::Nest) with its [`AreaTuning`]:
//! the Hollow's own spawn rules (the active cap near players, no spawn near
//! a player or in view, whole nests) still decide when it fills.
//!
//! Three kinds:
//!
//! | Kind | Where | Behaviour |
//! | --- | --- | --- |
//! | Nest | grid sites, mostly in the hills | rests at its site |
//! | Patrol | grid sites on the plains | walks a loop of points around its site |
//! | Hot zone | beside each point of interest | a big, short-tempered nest |
//!
//! Difficulty rises with distance from the settlement: the tier sets the
//! drone count, the Wasp share and a hit-point multiplier.

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::Vec3;
use fate_core::rng::{self, Rng};
use serde::Deserialize;

use crate::ai::{AreaTuning, Nests};
use crate::scenarios::uniform;

/// `data/world_areas.ron`, compiled in.
pub const WORLD_AREAS_RON: &str = include_str!("../../../data/world_areas.ron");

/// What kind of area.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum AreaKind {
    /// Drones resting at their site.
    Nest,
    /// Drones walking a loop around their site.
    Patrol,
    /// A big nest beside a point of interest.
    Hot,
}

impl AreaKind {
    /// Its name in the docs and the map legend.
    pub fn name(self) -> &'static str {
        match self {
            Self::Nest => "nest",
            Self::Patrol => "patrol",
            Self::Hot => "hot zone",
        }
    }
}

/// One difficulty tier.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tier {
    /// Shown name (`"T1"`).
    pub name: String,
    /// Areas closer to the settlement than this are in this tier (or an
    /// earlier one), m.
    pub to_m: f32,
    /// Drones per fill, fewest and most, before the kind's scale.
    pub count: (u32, u32),
    /// The chance each drone is a Wasp.
    pub wasp_share: f32,
    /// Hit points times this.
    pub hp_mult: f32,
    /// Kills here claim the kind's loot source plus this (`".t1"`:
    /// `data/loot/hollow_drone_t1.ron`).
    pub loot_suffix: String,
}

/// What a kind of area does once placed.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AreaRules {
    /// Its drones see a target this far, m.
    pub aggro_m: f32,
    /// A drone this far from home gives up, m.
    pub leash_m: f32,
    /// A cleared area refills after this long, s.
    pub respawn_s: f32,
    /// The tier's count times this.
    pub count_scale: f32,
    /// and at most this many.
    pub max_count: u32,
}

/// A kind placed on the site grid.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct GridKind {
    /// Which kind.
    pub kind: AreaKind,
    /// The chance a plains site takes it.
    pub chance_plains: f32,
    /// The chance a site in any other biome takes it.
    pub chance_hills: f32,
    /// The steepest ground it sits on (rise over run).
    pub max_slope: f32,
    /// The gap to the nearest area of the same kind, m.
    pub spacing_m: f32,
    /// What it does.
    pub rules: AreaRules,
}

/// How a patrol walks.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PatrolDef {
    /// The loop's radius around the site, m.
    pub radius_m: f32,
    /// Points on the loop.
    pub points: u32,
    /// Seconds at each point.
    pub leg_s: f32,
    /// Walking pace, m/s.
    pub speed_mps: f32,
}

/// Hot zones beside points of interest.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HotDef {
    /// Only points of interest at least this far from the settlement, m.
    pub min_from_settlement_m: f32,
    /// The zone sits this far from its point, m.
    pub offset_m: f32,
    /// What it does.
    pub rules: AreaRules,
}

/// `data/world_areas.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize, Resource)]
#[serde(deny_unknown_fields)]
pub struct AreasFile {
    /// Format version (1).
    pub version: u32,
    /// Areas are placed at all (scenes turn this on).
    pub enabled: bool,
    /// Site grid cell, m.
    pub grid_m: f32,
    /// Site jitter, as a share of a cell.
    pub jitter: f32,
    /// No area this close to the settlement, m.
    pub safe_radius_m: f32,
    /// None farther, m.
    pub max_radius_m: f32,
    /// No two areas closer, m.
    pub min_gap_m: f32,
    /// Slope baseline, m.
    pub slope_step_m: f32,
    /// Tiers, nearest first.
    pub tiers: Vec<Tier>,
    /// Kinds tried on each grid site, in order.
    pub grid_kinds: Vec<GridKind>,
    /// How patrols walk.
    pub patrol: PatrolDef,
    /// Hot zones.
    pub hot: HotDef,
    /// World loot caches ([`crate::world_caches`]).
    pub caches: crate::world_caches::CachesDef,
}

impl AreasFile {
    /// Parses and checks the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let f: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if f.version != 1 {
            return Err(format!("world_areas.ron: version {}", f.version));
        }
        if f.grid_m <= 0.0 || !(0.0..=1.0).contains(&f.jitter) || f.slope_step_m <= 0.0 {
            return Err("world_areas.ron: grid_m and slope_step_m positive, jitter in 0..1".into());
        }
        if f.safe_radius_m >= f.max_radius_m {
            return Err("world_areas.ron: need safe_radius_m < max_radius_m".into());
        }
        if f.tiers.is_empty() || f.tiers.windows(2).any(|w| w[0].to_m >= w[1].to_m) {
            return Err("world_areas.ron: tiers must exist and grow in to_m".into());
        }
        let cap = crate::ai::hollow().spawn.max_active;
        for t in &f.tiers {
            if t.count.0 == 0 || t.count.0 > t.count.1 || t.hp_mult <= 0.0 {
                return Err(format!(
                    "world_areas.ron: tier {} counts or hp_mult",
                    t.name
                ));
            }
            if !(0.0..=1.0).contains(&t.wasp_share) {
                return Err(format!("world_areas.ron: tier {} wasp_share", t.name));
            }
        }
        let rules = f.grid_kinds.iter().map(|k| k.rules).chain([f.hot.rules]);
        for r in rules {
            if r.aggro_m <= 0.0 || r.leash_m <= r.aggro_m || r.respawn_s <= 0.0 {
                return Err("world_areas.ron: need 0 < aggro_m < leash_m, respawn_s > 0".into());
            }
            if r.count_scale <= 0.0 || r.max_count == 0 || r.max_count > cap {
                return Err(format!(
                    "world_areas.ron: count_scale > 0 and 0 < max_count <= {cap} (hollow max_active)"
                ));
            }
        }
        if f.patrol.points < 2 || f.patrol.leg_s <= 0.0 || f.patrol.speed_mps <= 0.0 {
            return Err(
                "world_areas.ron: a patrol needs 2+ points, leg_s and speed_mps > 0".into(),
            );
        }
        f.caches.check(f.tiers.len())?;
        Ok(f)
    }

    /// The tier for an area `d` metres from the settlement.
    pub fn tier(&self, d: f32) -> usize {
        self.tiers
            .iter()
            .position(|t| d < t.to_m)
            .unwrap_or(self.tiers.len() - 1)
    }

    /// The rules for a kind.
    pub fn rules(&self, kind: AreaKind) -> AreaRules {
        match kind {
            AreaKind::Hot => self.hot.rules,
            k => self
                .grid_kinds
                .iter()
                .find(|g| g.kind == k)
                .map_or(self.hot.rules, |g| g.rules),
        }
    }

    /// Drones per fill for `kind` in tier `tier`: the tier's range times
    /// the kind's scale, rounded, at least 1 and at most its `max_count`.
    pub fn count(&self, kind: AreaKind, tier: usize) -> (u32, u32) {
        let r = self.rules(kind);
        let t = &self.tiers[tier];
        let scale = |n: u32| ((n as f32 * r.count_scale + 0.5) as u32).clamp(1, r.max_count);
        (scale(t.count.0), scale(t.count.1))
    }
}

/// The compiled-in file.
pub fn areas() -> &'static AreasFile {
    static F: OnceLock<AreasFile> = OnceLock::new();
    F.get_or_init(|| AreasFile::parse(WORLD_AREAS_RON).expect("data/world_areas.ron"))
}

/// What the placer needs to know about the ground at a point.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Ground {
    /// Height, m.
    pub height: f32,
    /// Any biome but plains (hills, mesas).
    pub hills: bool,
    /// Under water (a river or a lake): nothing is placed.
    pub wet: bool,
}

/// One placed area.
#[derive(Clone, Debug, PartialEq)]
pub struct SpawnArea {
    /// Which kind.
    pub kind: AreaKind,
    /// Its site, on the ground.
    pub pos: Vec3,
    /// Its tier (index into [`AreasFile::tiers`]).
    pub tier: usize,
    /// Distance from the settlement, m (on the ground plane).
    pub from_settlement_m: f32,
    /// Its random stream's seed (its nest's).
    pub seed: u64,
    /// The tuning its nest gets.
    pub tuning: AreaTuning,
    /// The Wasp share.
    pub wasp_share: f32,
}

/// A float in `[0, 1)` from a draw.
fn unit(v: u64) -> f32 {
    uniform(v, 0.0, 1.0)
}

/// Rise over run at `(x, z)`, over `step` metres.
fn slope(ground: &impl Fn(f32, f32) -> Ground, x: f32, z: f32, h: f32, step: f32) -> f32 {
    let dx = ground(x + step, z).height - h;
    let dz = ground(x, z + step).height - h;
    libm::sqrtf(dx * dx + dz * dz) / step
}

/// Places the areas of a world. `seed` is the world seed, `settlement` the
/// settlement's centre, `pois` the points of interest (in order; a hot zone
/// goes beside each far enough out) and `ground` the ground at a point.
/// Pure: the same inputs give the same areas, in the same order.
pub fn place(
    f: &AreasFile,
    seed: u64,
    settlement: Vec3,
    pois: &[Vec3],
    ground: impl Fn(f32, f32) -> Ground,
) -> Vec<SpawnArea> {
    let mut out: Vec<SpawnArea> = Vec::new();
    // Two streams, so the points of interest never shift the grid's draws.
    let mut hot = rng::stream(seed ^ 0x57A1_A2EA_0000_0128, rng::WORLDGEN);
    let mut g = rng::stream(seed ^ 0x57A1_A2EA_0000_0129, rng::WORLDGEN);
    let flat = |a: Vec3, b: Vec3| {
        let (dx, dz) = (a.x - b.x, a.z - b.z);
        libm::sqrtf(dx * dx + dz * dz)
    };
    let clear = |out: &[SpawnArea], p: Vec3, kind: AreaKind, spacing: f32| {
        out.iter().all(|a| {
            let d = flat(a.pos, p);
            d >= f.min_gap_m && (a.kind != kind || d >= spacing)
        })
    };
    let push = |out: &mut Vec<SpawnArea>, kind: AreaKind, pos: Vec3, area_seed: u64| {
        let d = flat(pos, settlement);
        let tier = f.tier(d);
        let r = f.rules(kind);
        let patrol = if kind == AreaKind::Patrol {
            let n = f.patrol.points;
            let phase = unit(area_seed) * core::f32::consts::TAU;
            (0..n)
                .map(|k| {
                    let a = phase + core::f32::consts::TAU * k as f32 / n as f32;
                    let x = pos.x + f.patrol.radius_m * libm::cosf(a);
                    let z = pos.z + f.patrol.radius_m * libm::sinf(a);
                    Vec3::new(x, ground(x, z).height, z)
                })
                .collect()
        } else {
            Vec::new()
        };
        out.push(SpawnArea {
            kind,
            pos,
            tier,
            from_settlement_m: d,
            seed: area_seed,
            wasp_share: f.tiers[tier].wasp_share,
            tuning: AreaTuning {
                count: f.count(kind, tier),
                aggro_m: r.aggro_m,
                leash_m: r.leash_m,
                respawn_s: r.respawn_s,
                hp_mult: f.tiers[tier].hp_mult,
                patrol,
                leg_s: f.patrol.leg_s,
                pace_mps: f.patrol.speed_mps,
                loot_suffix: Some(f.tiers[tier].loot_suffix.clone()),
            },
        });
    };

    // Hot zones first: one beside each point of interest far enough out.
    for poi in pois {
        let (a, s) = (hot.next_u64(), hot.next_u64());
        if flat(*poi, settlement) < f.hot.min_from_settlement_m
            || flat(*poi, settlement) > f.max_radius_m
        {
            continue;
        }
        let ang = unit(a) * core::f32::consts::TAU;
        let x = poi.x + f.hot.offset_m * libm::cosf(ang);
        let z = poi.z + f.hot.offset_m * libm::sinf(ang);
        let gr = ground(x, z);
        let p = Vec3::new(x, gr.height, z);
        if gr.wet || !clear(&out, p, AreaKind::Hot, 0.0) {
            continue;
        }
        push(&mut out, AreaKind::Hot, p, s);
    }

    // Then the grid, row by row from the north-west corner.
    let cells = libm::ceilf(f.max_radius_m / f.grid_m) as i32;
    for iz in -cells..=cells {
        for ix in -cells..=cells {
            // Every site draws the same four numbers whether or not it is
            // used, so one site's fate never shifts another's.
            let (jx, jz, roll, s) = (g.next_u64(), g.next_u64(), g.next_u64(), g.next_u64());
            let half = 0.5 * f.jitter * f.grid_m;
            let x = settlement.x + ix as f32 * f.grid_m + uniform(jx, -half, half);
            let z = settlement.z + iz as f32 * f.grid_m + uniform(jz, -half, half);
            let d = flat(Vec3::new(x, 0.0, z), settlement);
            if d < f.safe_radius_m || d > f.max_radius_m {
                continue;
            }
            let gr = ground(x, z);
            if gr.wet {
                continue;
            }
            let p = Vec3::new(x, gr.height, z);
            let sl = slope(&ground, x, z, gr.height, f.slope_step_m);
            // One roll, split across the kinds in order.
            let mut u = unit(roll);
            for k in &f.grid_kinds {
                let chance = if gr.hills {
                    k.chance_hills
                } else {
                    k.chance_plains
                };
                if u >= chance {
                    u -= chance;
                    continue;
                }
                if sl <= k.max_slope && clear(&out, p, k.kind, k.spacing_m) {
                    push(&mut out, k.kind, p, s);
                }
                break;
            }
        }
    }
    out
}

/// The ground of a generated world (`fate_world::worldgen`): its height,
/// whether the biome is plains and whether water stands there.
pub fn worldgen_ground(g: &fate_world::worldgen::Generator) -> impl Fn(f32, f32) -> Ground + '_ {
    move |x, z| {
        let c = g.column(x, z);
        Ground {
            height: c.height,
            hills: c.biome != fate_world::worldgen::Biome::Plains,
            wet: c.water.is_some() || c.river > 0.5,
        }
    }
}

/// A generated world's points of interest: its road network's sites
/// (`RoadNetwork::pois`) in the open world, or else its prefab placements
/// (the town), one per 200 m.
pub fn generator_pois(g: &fate_world::worldgen::Generator) -> Vec<Vec3> {
    // The open world's road network has the real sites (FATE-128 roads):
    // 0 the town, 1 the settlement, then the seeded sites 900 to 2,600 m
    // out. The settlement is skipped; the hot-zone rules drop any too near.
    if let Some(r) = g.roads() {
        return r
            .pois
            .iter()
            .enumerate()
            .filter(|(i, _)| *i != 1)
            .map(|(_, p)| Vec3::new(p.x, g.column(p.x, p.y).height, p.y))
            .collect();
    }
    let o = fate_core::WorldOrigin::default();
    let mut out: Vec<Vec3> = Vec::new();
    for p in g.placements() {
        let at = o.to_local(p.pos);
        if out.iter().all(|q| (*q - at).length() > 200.0) {
            out.push(at);
        }
    }
    out
}

/// The areas of a generated world: [`place`] with its seed, its settlement
/// and `pois`.
pub fn place_in_world(
    f: &AreasFile,
    seed: u64,
    g: &fate_world::worldgen::Generator,
    pois: &[Vec3],
) -> Vec<SpawnArea> {
    let s = g.settlement();
    let origin = fate_core::WorldOrigin::default();
    place(f, seed, origin.to_local(s), pois, worldgen_ground(g))
}

/// The placed areas, for the map, the HUD and the tests.
#[derive(Resource, Default, Debug, Clone)]
pub struct WorldAreas {
    /// Every area, in placement order.
    pub areas: Vec<SpawnArea>,
    /// Each area's nest in [`Nests`].
    pub nests: Vec<usize>,
}

/// The floating-origin shifts already applied to the areas' nests and the
/// caches.
#[derive(Resource, Default, Debug, Clone, Copy)]
struct ShiftsSeen(u32);

/// After a floating-origin shift, moves the area nests (and their patrol
/// points) and the caches' salvage spots by the same offset, as
/// [`crate::origin`] does for bodies. Nests without area tuning are left as
/// they were.
fn follow_origin(
    last: Res<crate::origin::LastShift>,
    mut seen: ResMut<ShiftsSeen>,
    mut nests: ResMut<Nests>,
    mut caches: Query<&mut crate::scavenge::SalvageNode, With<crate::world_caches::Cache>>,
) {
    if last.count == seen.0 {
        return;
    }
    seen.0 = last.count;
    let off = last.offset;
    for n in nests.0.iter_mut() {
        if let Some(a) = n.area.as_mut() {
            n.pos -= off;
            for p in &mut a.patrol {
                *p -= off;
            }
        }
    }
    for mut c in &mut caches {
        c.pos -= off;
    }
}

/// Keeps the areas and caches with the floating origin. Call after
/// [`crate::origin::install`].
pub fn add_systems(app: &mut fate_core::App) {
    app.world.init_resource::<ShiftsSeen>();
    app.fixed.add_systems(
        follow_origin
            .after(crate::origin::floating_origin)
            .in_set(fate_core::FixedPostUpdate),
    );
}

/// Adds every area as a Hollow nest. Needs [`crate::ai::install`] first.
pub fn install(world: &mut World, areas: Vec<SpawnArea>) {
    let nests: Vec<usize> = {
        let mut n = world.resource_mut::<Nests>();
        areas
            .iter()
            .map(|a| n.add_area(a.pos, a.seed, a.wasp_share, a.tuning.clone()))
            .collect()
    };
    world.insert_resource(WorldAreas { areas, nests });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rolling(x: f32, z: f32) -> Ground {
        Ground {
            height: 8.0 * libm::sinf(x / 300.0) * libm::cosf(z / 250.0),
            hills: x > 600.0,
            wet: (z - 900.0).abs() < 15.0,
        }
    }

    #[test]
    fn the_data_parses() {
        let f = areas();
        assert!(!f.enabled, "areas stay off unless a scene turns them on");
        assert_eq!(f.tiers.len(), 4);
    }

    #[test]
    fn placement_is_a_pure_function_of_the_seed() {
        let f = areas();
        let pois = [
            Vec3::new(1200.0, 0.0, -400.0),
            Vec3::new(-2000.0, 0.0, 300.0),
        ];
        let a = place(f, 26, Vec3::ZERO, &pois, rolling);
        let b = place(f, 26, Vec3::ZERO, &pois, rolling);
        assert_eq!(a, b);
        let c = place(f, 27, Vec3::ZERO, &pois, rolling);
        assert_ne!(a, c);
        assert!(a.len() > 20, "{}", a.len());
    }

    #[test]
    fn areas_keep_the_rules() {
        let f = areas();
        let pois = [
            Vec3::new(200.0, 0.0, 0.0),
            Vec3::new(1200.0, 0.0, -400.0),
            Vec3::new(-2000.0, 0.0, 300.0),
        ];
        for seed in 0..20 {
            let a = place(f, seed, Vec3::ZERO, &pois, rolling);
            // The POI inside 600 m gets no hot zone; the other two do.
            assert_eq!(a.iter().filter(|x| x.kind == AreaKind::Hot).count(), 2);
            for (i, x) in a.iter().enumerate() {
                assert!(x.from_settlement_m >= f.safe_radius_m || x.kind == AreaKind::Hot);
                assert!(x.from_settlement_m <= f.max_radius_m + f.hot.offset_m);
                assert_eq!(x.tier, f.tier(x.from_settlement_m));
                let (lo, hi) = x.tuning.count;
                assert!(lo >= 1 && lo <= hi && hi <= crate::ai::hollow().spawn.max_active);
                assert!(!rolling(x.pos.x, x.pos.z).wet);
                assert_eq!(x.tuning.patrol.is_empty(), x.kind != AreaKind::Patrol);
                for y in &a[..i] {
                    let d = (Vec3::new(x.pos.x - y.pos.x, 0.0, x.pos.z - y.pos.z)).length();
                    assert!(d >= f.min_gap_m - 1e-3, "seed {seed}: {d}");
                }
            }
            // Plains only get patrols.
            assert!(
                a.iter()
                    .filter(|x| x.kind == AreaKind::Patrol)
                    .all(|x| !rolling(x.pos.x, x.pos.z).hills)
            );
        }
    }

    #[test]
    fn every_tier_has_a_table_for_every_kind() {
        let f = areas();
        for t in &f.tiers {
            for k in &crate::ai::hollow().kinds {
                let s = format!("{}{}", k.loot, t.loot_suffix);
                assert!(crate::loot::table(&s).is_some(), "no table {s}");
            }
        }
    }

    #[test]
    fn difficulty_rises_with_distance() {
        let f = areas();
        let near = f.count(AreaKind::Nest, f.tier(500.0));
        let far = f.count(AreaKind::Nest, f.tier(2800.0));
        assert!(far.0 > near.0 && far.1 > near.1);
        assert!(f.tiers[f.tier(2800.0)].hp_mult > f.tiers[f.tier(500.0)].hp_mult);
    }
}
