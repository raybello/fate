//! World loot caches (FATE-128, world lane step 5): salvage crates,
//! abandoned wrecks to strip and supply drops, placed beside the world's
//! enemy areas ([`crate::world_areas`]) and points of interest. Every
//! number is in `data/world_areas.ron` (`caches`); the models and their
//! collision are `data/caches/*.ron` (prefab files, with `assets/props/`
//! models split into their moving parts).
//!
//! A cache is a [`SalvageNode`] like any wreck: hold Interact beside it and
//! the store rolls its table, one charge at a time. Its table is its kind's
//! plus the area tier's suffix (`salvage.crate.t3`). [`place`] is a pure
//! function of the seed and the areas, so the server and the clients agree
//! on every cache and its id.
//!
//! **Respawn rule (owner, 2026-12-30).** An activity map is built fresh
//! each run, so its caches start full every time and never refill within
//! the run. A player world keeps a [`LootedCaches`] record of each emptied
//! cache and the time it was emptied (in the local save, [`SaveFile`]'s
//! `looted_caches`), and refills a cache `refill_s` (24 hours) after that,
//! on load or while the world runs. The time is real time from the server
//! or the world store ([`StoreClock`]), never the client's clock: without a
//! store clock nothing refills.
//!
//! [`SaveFile`]: crate::save::SaveFile

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::rng::{self, Rng};
use fate_core::{Quat, Vec3};
use fate_world::prefab::PrefabDef;
use serde::Deserialize;

use crate::scavenge::SalvageNode;
use crate::scenarios::uniform;
use crate::world_areas::{AreaKind, AreasFile, Ground, SpawnArea};

/// What kind of cache.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Deserialize)]
pub enum CacheKind {
    /// A salvage crate: one charge, its lid opens.
    Crate,
    /// An abandoned van to strip: several charges, its rear doors open.
    Wreck,
    /// A supply drop pod: its petals open.
    Supply,
    /// A car's boot, on a wreck by the road ([`PropCachesDef`]).
    Trunk,
    /// A locker, by a shack or in a ruined building.
    Locker,
    /// Luggage, strewn round a crash site.
    Luggage,
}

impl CacheKind {
    /// Its name in the docs.
    pub fn name(self) -> &'static str {
        match self {
            Self::Crate => "salvage crate",
            Self::Wreck => "abandoned wreck",
            Self::Supply => "supply drop",
            Self::Trunk => "car trunk",
            Self::Locker => "locker",
            Self::Luggage => "luggage",
        }
    }

    /// Its label on the HUD's cue ([`crate::objective_cues`]).
    pub fn label(self) -> &'static str {
        match self {
            Self::Crate => "Salvage crate",
            Self::Wreck => "Abandoned wreck",
            Self::Supply => "Supply drop",
            Self::Trunk => "Car trunk",
            Self::Locker => "Locker",
            Self::Luggage => "Luggage",
        }
    }
}

/// One moving part of a cache's model: a glb node, child of the model's
/// root node, with its origin on its hinge.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachePart {
    /// Node name.
    pub node: String,
    /// Hinge axis in the model's frame (unit).
    pub axis: (f32, f32, f32),
    /// How far it swings when the cache is opened, degrees.
    pub open_deg: f32,
}

/// One kind of cache.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CacheKindDef {
    /// Which kind.
    pub kind: CacheKind,
    /// Its prefab file in `data/caches/` (collision, model, charges).
    pub prefab: String,
    /// Its table: the store source before the tier suffix
    /// (`salvage.crate`).
    pub table: String,
    /// The chance an area of each kind (nest, patrol, hot zone) gets one.
    pub per_area: (f32, f32, f32),
    /// Caches beside each point of interest.
    pub per_poi: u32,
    /// Only in areas of this tier or farther (index into the tiers).
    pub min_tier: usize,
    /// Its moving parts.
    pub parts: Vec<CachePart>,
}

/// `caches` in `data/world_areas.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CachesDef {
    /// Caches sit this far from their area's site or point, m (closest,
    /// farthest).
    pub ring_m: (f32, f32),
    /// No two caches closer, m.
    pub min_gap_m: f32,
    /// A player world refills an emptied cache this long after it was
    /// emptied, s of real (store) time. Activity maps never refill.
    pub refill_s: f32,
    /// The kinds.
    pub kinds: Vec<CacheKindDef>,
    /// Containers on the world's props: a kind by prop species.
    #[serde(default)]
    pub props: Vec<PropCachesDef>,
}

/// Containers on one species of prop (FATE-128 world loot, part 2): a trunk
/// on a roadside wreck, a locker by a shack, luggage round a crash site. A
/// prop is matched by its species id in `data/foliage.ron`, so a landmark
/// gets its containers in data alone, and a species no world has yet is
/// skipped.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropCachesDef {
    /// The prop's species id (`wreck_roadside`).
    pub species: String,
    /// The kind of container (one of [`CachesDef::kinds`]).
    pub kind: CacheKind,
    /// The chance a prop of this species has them.
    pub chance: f32,
    /// Where they sit, in the prop's frame (x, up, z), m: one container a
    /// spot. Each stands on the ground there, `up` above it.
    pub spots: Vec<(f32, f32, f32)>,
    /// Each container's yaw relative to the prop, degrees.
    #[serde(default)]
    pub yaw_deg: f32,
}

impl CachesDef {
    /// Checks the numbers.
    pub fn check(&self, tiers: usize) -> Result<(), String> {
        if self.refill_s <= 0.0 {
            return Err("world_areas.ron caches: refill_s must be positive".into());
        }
        if !(0.0 < self.ring_m.0 && self.ring_m.0 <= self.ring_m.1) {
            return Err("world_areas.ron caches: need 0 < ring_m.0 <= ring_m.1".into());
        }
        for k in &self.kinds {
            let (a, b, c) = k.per_area;
            if ![a, b, c].iter().all(|p| (0.0..=1.0).contains(p)) {
                return Err(format!("{:?}: per_area chances must be in 0..1", k.kind));
            }
            if k.min_tier >= tiers {
                return Err(format!("{:?}: min_tier past the last tier", k.kind));
            }
            if prefab(&k.prefab).is_none() {
                return Err(format!("{:?}: no data/caches/{}.ron", k.kind, k.prefab));
            }
        }
        for p in &self.props {
            if !(0.0..=1.0).contains(&p.chance) || p.spots.is_empty() {
                return Err(format!(
                    "props {}: need a chance in 0..1 and a spot",
                    p.species
                ));
            }
            if !self.kinds.iter().any(|k| k.kind == p.kind) {
                return Err(format!("props {}: no cache kind {:?}", p.species, p.kind));
            }
        }
        Ok(())
    }
}

/// The cache prefab files, compiled in.
const CACHE_FILES: &[(&str, &str)] = &[
    (
        "cache_crate",
        include_str!("../../../data/caches/cache_crate.ron"),
    ),
    (
        "cache_supply",
        include_str!("../../../data/caches/cache_supply.ron"),
    ),
    (
        "cache_wreck",
        include_str!("../../../data/caches/cache_wreck.ron"),
    ),
    (
        "cache_trunk",
        include_str!("../../../data/caches/cache_trunk.ron"),
    ),
    (
        "cache_locker",
        include_str!("../../../data/caches/cache_locker.ron"),
    ),
    (
        "cache_luggage",
        include_str!("../../../data/caches/cache_luggage.ron"),
    ),
];

/// A cache prefab by file name (`cache_crate`).
pub fn prefab(name: &str) -> Option<&'static PrefabDef> {
    static L: OnceLock<Vec<(String, PrefabDef)>> = OnceLock::new();
    L.get_or_init(|| {
        CACHE_FILES
            .iter()
            .map(|(n, src)| {
                let p = fate_world::prefab::parse(src)
                    .unwrap_or_else(|e| panic!("data/caches/{n}.ron: {e}"));
                (n.to_string(), p)
            })
            .collect()
    })
    .iter()
    .find(|(n, _)| n == name)
    .map(|(_, p)| p)
}

/// One placed cache.
#[derive(Clone, Debug, PartialEq)]
pub struct CachePlacement {
    /// Stable id within its world: what a player world remembers as looted.
    pub id: u64,
    /// Which kind (index into [`CachesDef::kinds`]).
    pub kind: usize,
    /// Its store table, with the tier suffix (`salvage.crate.t2`).
    pub table: String,
    /// On the ground.
    pub pos: Vec3,
    /// Yaw, radians.
    pub yaw: f32,
    /// Seed for its rolls.
    pub seed: u64,
    /// Its tier.
    pub tier: usize,
}

/// Places the caches of a world: beside its areas (each kind by its chance
/// per area kind and its tier floor) and its points of interest (tier by
/// distance from the settlement). Pure, like [`crate::world_areas::place`].
pub fn place(
    f: &AreasFile,
    seed: u64,
    settlement: Vec3,
    areas: &[SpawnArea],
    pois: &[Vec3],
    ground: impl Fn(f32, f32) -> Ground,
) -> Vec<CachePlacement> {
    let c = &f.caches;
    let mut g = rng::stream(seed ^ 0x57A1_CAC4_E500_0128, rng::WORLDGEN);
    let mut out: Vec<CachePlacement> = Vec::new();
    // Every try draws the same four numbers, placed or not.
    let draw = |g: &mut dyn FnMut() -> u64| [g(), g(), g(), g()];
    let try_at =
        |out: &mut Vec<CachePlacement>, d: [u64; 4], centre: Vec3, k: usize, tier: usize| {
            let [a, r, yaw, s] = d;
            let ang = uniform(a, 0.0, core::f32::consts::TAU);
            let rad = uniform(r, c.ring_m.0, c.ring_m.1);
            let x = centre.x + rad * libm::cosf(ang);
            let z = centre.z + rad * libm::sinf(ang);
            let gr = ground(x, z);
            let p = Vec3::new(x, gr.height, z);
            let clear = out.iter().all(|o| {
                let (dx, dz) = (o.pos.x - x, o.pos.z - z);
                dx * dx + dz * dz >= c.min_gap_m * c.min_gap_m
            });
            if gr.wet || !clear {
                return;
            }
            let def = &c.kinds[k];
            out.push(CachePlacement {
                id: s,
                kind: k,
                table: format!("{}{}", def.table, f.tiers[tier].loot_suffix),
                pos: p,
                yaw: uniform(yaw, 0.0, core::f32::consts::TAU),
                seed: s,
                tier,
            });
        };
    for a in areas {
        let which = match a.kind {
            AreaKind::Nest => 0,
            AreaKind::Patrol => 1,
            AreaKind::Hot => 2,
        };
        for (k, def) in c.kinds.iter().enumerate() {
            let roll = g.next_u64();
            let chance = [def.per_area.0, def.per_area.1, def.per_area.2][which];
            if a.tier >= def.min_tier && uniform(roll, 0.0, 1.0) < chance {
                let d = draw(&mut || g.next_u64());
                try_at(&mut out, d, a.pos, k, a.tier);
            }
        }
    }
    for poi in pois {
        let (dx, dz) = (poi.x - settlement.x, poi.z - settlement.z);
        let d = libm::sqrtf(dx * dx + dz * dz);
        if d < f.safe_radius_m || d > f.max_radius_m {
            continue;
        }
        let tier = f.tier(d);
        for (k, def) in c.kinds.iter().enumerate() {
            if tier < def.min_tier {
                continue;
            }
            for _ in 0..def.per_poi {
                let d = draw(&mut || g.next_u64());
                try_at(&mut out, d, *poi, k, tier);
            }
        }
    }
    out
}

/// One prop of a world, for [`place_on_props`]: its species id, its base on
/// the ground (scene coordinates) and its yaw.
#[derive(Clone, Debug, PartialEq)]
pub struct PropSite {
    /// Species id in `data/foliage.ron`.
    pub species: String,
    /// Its base.
    pub pos: Vec3,
    /// Yaw, radians.
    pub yaw: f32,
}

/// Places the containers on a world's props ([`CachesDef::props`]): each
/// prop of a listed species (each of its lists, in order), between the settlement's safe radius and the
/// areas' farthest, gets its spots by its chance, with its distance's tier.
/// Pure, with a seed stream of its own, so the other caches keep their
/// places and ids.
pub fn place_on_props(
    f: &AreasFile,
    seed: u64,
    settlement: Vec3,
    props: &[PropSite],
    ground: impl Fn(f32, f32) -> Ground,
) -> Vec<CachePlacement> {
    let c = &f.caches;
    let mut g = rng::stream(seed ^ 0x57A1_CAC4_E500_0129, rng::WORLDGEN);
    let mut out = Vec::new();
    for (prop, def) in props.iter().flat_map(|p| {
        c.props
            .iter()
            .filter(move |d| d.species == p.species)
            .map(move |d| (p, d))
    }) {
        let Some(k) = c.kinds.iter().position(|k| k.kind == def.kind) else {
            continue;
        };
        // Every listed prop draws its roll and one number a spot.
        let roll = g.next_u64();
        let ids: Vec<u64> = def.spots.iter().map(|_| g.next_u64()).collect();
        let (dx, dz) = (prop.pos.x - settlement.x, prop.pos.z - settlement.z);
        let d = libm::sqrtf(dx * dx + dz * dz);
        let tier = f.tier(d);
        if d < f.safe_radius_m
            || d > f.max_radius_m
            || tier < c.kinds[k].min_tier
            || uniform(roll, 0.0, 1.0) >= def.chance
        {
            continue;
        }
        let rot = Quat::from_rotation_y(prop.yaw);
        for (&(x, up, z), id) in def.spots.iter().zip(ids) {
            let at = prop.pos + rot * Vec3::new(x, 0.0, z);
            let gr = ground(at.x, at.z);
            if gr.wet {
                continue;
            }
            out.push(CachePlacement {
                id,
                kind: k,
                table: format!("{}{}", c.kinds[k].table, f.tiers[tier].loot_suffix),
                pos: Vec3::new(at.x, gr.height + up, at.z),
                yaw: prop.yaw + def.yaw_deg.to_radians(),
                seed: id,
                tier,
            });
        }
    }
    out
}

/// The roadside props of `g`'s world ([`fate_world::roadside`]) as
/// [`PropSite`]s, in the layout's fixed order, in the coordinates of a scene
/// at the default origin (as [`crate::world_areas::generator_pois`]).
pub fn generator_props(g: &fate_world::worldgen::Generator) -> Vec<PropSite> {
    let o = fate_core::WorldOrigin::default();
    let species = &fate_world::foliage::FoliageParams::builtin().species;
    fate_world::roadside::layout(g)
        .cells
        .values()
        .flatten()
        .filter_map(|i| {
            Some(PropSite {
                species: species.get(usize::from(i.species))?.id.clone(),
                pos: o.to_local(i.pos),
                yaw: i.yaw,
            })
        })
        .collect()
}

/// The stream id of landmark cache ids.
const LANDMARK_CACHE_STREAM: u64 = 0x1a4d_cac4_0128;

/// The loot caches of a generated world's landmarks (FATE-128,
/// `data/landmarks.ron`): each landmark's own caches at their spots in its
/// frame, rolling its own table (no tier suffix: a landmark's loot is its
/// story). A spot whose cache prefab is not one of `f`'s kinds, or on wet
/// ground, is left out. Pure in the seed, like [`place`]; ids come from
/// their own stream, so they never meet [`place`]'s.
pub fn place_landmarks(f: &AreasFile, g: &fate_world::worldgen::Generator) -> Vec<CachePlacement> {
    let lp = fate_world::landmarks::LandmarkParams::builtin();
    let origin = fate_core::WorldOrigin::default();
    let settle = origin.to_local(g.settlement());
    let layout = fate_world::roadside::layout(g);
    let mut out = Vec::new();
    for (si, site) in layout.landmarks.iter().enumerate() {
        let def = &lp.kinds[site.kind];
        for (li, loot) in def.loot.iter().enumerate() {
            let Some(kind) = f.caches.kinds.iter().position(|k| k.prefab == loot.cache) else {
                continue;
            };
            let q = site.to_world(&loot.at);
            let c = g.column(q.x, q.y);
            if c.water.is_some() {
                continue;
            }
            let pos = origin.to_local(fate_core::WorldPos::new(
                fate_world::voxel::I64Vec3::ZERO,
                Vec3::new(q.x, c.height, q.y),
            ));
            let mut r = rng::stream(
                g.seed ^ ((si as u64) << 40 | (li as u64) << 24),
                LANDMARK_CACHE_STREAM,
            );
            let (id, yaw) = (r.next_u64(), r.next_u64());
            let d = Vec3::new(pos.x - settle.x, 0.0, pos.z - settle.z).length();
            out.push(CachePlacement {
                id,
                kind,
                table: loot.table.clone(),
                pos,
                yaw: uniform(yaw, 0.0, core::f32::consts::TAU),
                seed: id,
                tier: f.tier(d),
            });
        }
    }
    out
}

/// A cache in the world: its placement id and kind, for the looted set and
/// the clients' moving parts.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Cache {
    /// Placement id.
    pub id: u64,
    /// Index into [`CachesDef::kinds`].
    pub kind: usize,
}

impl Cache {
    /// How open its moving parts are, 0 (shut) to 1: open once it has been
    /// scavenged at all.
    pub fn open(node: &SalvageNode) -> f32 {
        if node.used > 0 { 1.0 } else { 0.0 }
    }
}

/// A moving part's turn from its rest pose about its hinge (its node's
/// origin), `open` from 0 (shut) to 1 (open): the clients draw it as the
/// part's rest pose times this.
pub fn part_turn(part: &CachePart, open: f32) -> Quat {
    let (x, y, z) = part.axis;
    let axis = Vec3::new(x, y, z).normalize_or_zero();
    if axis == Vec3::ZERO {
        return Quat::IDENTITY;
    }
    Quat::from_axis_angle(axis, (part.open_deg * open).to_radians())
}

/// The server's or the world store's time (ms since the epoch), read when
/// the player world attaches its store ([`crate::terrain::attach_world_store`]
/// asks [`fate_world::persist::WorldStore::now_ms`]) and again at each
/// flush, and carried forward by the simulation's own ticks between reads:
/// never the client's wall clock, and the same on every machine replaying
/// the world. Activity maps and headless scenes have none, so nothing
/// refills there.
#[derive(Resource, Clone, Copy, Debug, PartialEq, Eq)]
pub struct StoreClock {
    /// The store's time at `anchor_tick`, ms since the epoch.
    pub anchor_ms: u64,
    /// The tick the store's time was read.
    pub anchor_tick: u32,
}

impl StoreClock {
    /// The store said `ms` at tick `tick`.
    pub fn at(ms: u64, tick: u32) -> Self {
        Self {
            anchor_ms: ms,
            anchor_tick: tick,
        }
    }

    /// The store's time at tick `tick`: the last reading plus the ticks
    /// since (60 a second).
    pub fn now_ms(&self, tick: u32) -> u64 {
        let ticks = u64::from(tick.saturating_sub(self.anchor_tick));
        self.anchor_ms + ticks * 1000 / u64::from(fate_core::TICK_HZ)
    }
}

/// Reads the store's time into [`StoreClock`] (a player world, on attach
/// and on each flush). A store without a clock (a local file store) leaves
/// it as it was.
pub fn read_store_clock(world: &mut World, store: &mut dyn fate_world::persist::WorldStore) {
    if let Some(ms) = store.now_ms() {
        let tick = world.get_resource::<fate_core::Tick>().map_or(0, |t| t.0);
        world.insert_resource(StoreClock::at(ms, tick));
    }
}

/// The caches a player world has emptied: placement id to the store time
/// it was emptied, ms since the epoch. Activity maps keep it only for the
/// run and never save it.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct LootedCaches {
    /// Emptied caches and when.
    pub emptied: BTreeMap<u64, u64>,
    /// This world keeps them, and refills them (a player world).
    pub persist: bool,
}

impl LootedCaches {
    /// A player world's record for world `seed`, from the save.
    pub fn from_save(save: &crate::save::SaveFile, seed: u64) -> Self {
        Self {
            emptied: save.looted_caches.get(&seed).cloned().unwrap_or_default(),
            persist: true,
        }
    }

    /// Writes a player world's record into the save (an activity map's is
    /// never kept).
    pub fn write_save(&self, save: &mut crate::save::SaveFile, seed: u64) {
        if !self.persist {
            return;
        }
        if self.emptied.is_empty() {
            save.looted_caches.remove(&seed);
        } else {
            save.looted_caches.insert(seed, self.emptied.clone());
        }
    }

    /// Is cache `id` still empty at `now_ms`, refilling `refill_s` after
    /// it was emptied? An activity map's caches, or any without a store
    /// time, stay empty.
    pub fn still_empty(&self, id: u64, now_ms: Option<u64>, refill_s: f32) -> bool {
        let Some(&at) = self.emptied.get(&id) else {
            return false;
        };
        match now_ms {
            Some(now) if self.persist => now.saturating_sub(at) < refill_ms(refill_s),
            _ => true,
        }
    }

    /// Forgets every cache that has refilled by `now_ms`; returns their ids.
    pub fn refill(&mut self, now_ms: u64, refill_s: f32) -> Vec<u64> {
        if !self.persist {
            return Vec::new();
        }
        let due: Vec<u64> = self
            .emptied
            .iter()
            .filter(|(_, at)| now_ms.saturating_sub(**at) >= refill_ms(refill_s))
            .map(|(id, _)| *id)
            .collect();
        for id in &due {
            self.emptied.remove(id);
        }
        due
    }
}

/// `refill_s` in whole ms.
fn refill_ms(refill_s: f32) -> u64 {
    (f64::from(refill_s) * 1000.0) as u64
}

/// Spawns every cache: its prefab at its spot with its tier's table. One
/// in [`LootedCaches`] spawns emptied, unless it has refilled by the store
/// clock's time (then it is forgotten and spawns full).
pub fn install(world: &mut World, f: &AreasFile, caches: &[CachePlacement]) {
    world.init_resource::<LootedCaches>();
    let tick = world.get_resource::<fate_core::Tick>().map_or(0, |t| t.0);
    let now = world.get_resource::<StoreClock>().map(|c| c.now_ms(tick));
    if let Some(now) = now {
        world
            .resource_mut::<LootedCaches>()
            .refill(now, f.caches.refill_s);
    }
    let looted = world.resource::<LootedCaches>().clone();
    for c in caches {
        let def = &f.caches.kinds[c.kind];
        let Some(p) = prefab(&def.prefab) else {
            continue;
        };
        let e =
            crate::scavenge::spawn_prefab_in(world, p, c.pos, Quat::from_rotation_y(c.yaw), c.seed);
        if let Some(mut n) = world.get_mut::<SalvageNode>(e) {
            n.table = c.table.clone();
            if looted.still_empty(c.id, now, f.caches.refill_s) {
                n.used = n.charges;
            }
        }
        world.entity_mut(e).insert(Cache {
            id: c.id,
            kind: c.kind,
        });
    }
}

/// Notes every newly emptied cache in [`LootedCaches`] with the store
/// clock's time (0 without one: an activity map, which never refills).
pub fn note_looted(
    tick: Res<fate_core::Tick>,
    q: Query<(&Cache, &SalvageNode)>,
    clock: Option<Res<StoreClock>>,
    mut looted: ResMut<LootedCaches>,
) {
    for (c, n) in &q {
        if n.left() == 0 && !looted.emptied.contains_key(&c.id) {
            let at = clock.as_ref().map_or(0, |k| k.now_ms(tick.0));
            looted.emptied.insert(c.id, at);
        }
    }
}

/// While a player world runs, refills every cache whose `refill_s` has
/// passed by the store clock: its charges come back and its parts close.
/// Checks once a second (every 60 ticks).
pub fn refill_caches(
    tick: Res<fate_core::Tick>,
    clock: Option<Res<StoreClock>>,
    mut looted: ResMut<LootedCaches>,
    mut q: Query<(&Cache, &mut SalvageNode)>,
) {
    let Some(clock) = clock else { return };
    if !looted.persist || looted.emptied.is_empty() || !tick.0.is_multiple_of(60) {
        return;
    }
    let due = looted.refill(clock.now_ms(tick.0), caches().refill_s);
    if due.is_empty() {
        return;
    }
    for (c, mut n) in &mut q {
        if due.contains(&c.id) {
            n.used = 0;
        }
    }
}

/// Adds [`refill_caches`] and [`note_looted`] after scavenging, and the
/// [`LootedCaches`] record. Call after [`crate::scavenge::install`].
pub fn add_systems(app: &mut fate_core::App) {
    app.world.init_resource::<LootedCaches>();
    app.fixed.add_systems(
        (refill_caches, note_looted)
            .chain()
            .after(crate::scavenge::ScavengePost)
            .in_set(fate_core::FixedUpdate),
    );
}

/// The compiled-in cache rules.
pub fn caches() -> &'static CachesDef {
    &crate::world_areas::areas().caches
}

/// A cache kind's definition by its [`Cache::kind`].
pub fn kind_def(kind: usize) -> Option<&'static CacheKindDef> {
    caches().kinds.get(kind)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::world_areas::{self, areas};

    fn flat(x: f32, _z: f32) -> Ground {
        Ground {
            height: 0.0,
            hills: x > 0.0,
            wet: false,
        }
    }

    #[test]
    fn the_cache_data_parses_and_every_table_exists() {
        let f = areas();
        f.caches.check(f.tiers.len()).expect("caches");
        for k in &f.caches.kinds {
            let p = prefab(&k.prefab).expect("prefab");
            assert!(p.salvage.is_some(), "{} is a salvage node", k.prefab);
            for t in &f.tiers[k.min_tier..] {
                let s = format!("{}{}", k.table, t.loot_suffix);
                assert!(crate::loot::table(&s).is_some(), "no table {s}");
            }
        }
    }

    #[test]
    fn a_player_world_keeps_its_looted_record_and_an_activity_map_does_not() {
        let mut save = crate::save::SaveFile::new(crate::items::Inventory::default());
        let mut l = LootedCaches::default();
        l.emptied.insert(7, 1_000);
        l.write_save(&mut save, 26);
        assert!(save.looted_caches.is_empty(), "activity maps never save");
        l.persist = true;
        l.write_save(&mut save, 26);
        let text = save.to_text().expect("save");
        let back = crate::save::SaveFile::from_text(&text).expect("load");
        assert_eq!(LootedCaches::from_save(&back, 26).emptied, l.emptied);
        assert!(LootedCaches::from_save(&back, 27).emptied.is_empty());
    }

    #[test]
    fn an_emptied_cache_refills_after_the_refill_time_by_the_store_clock() {
        let day = caches().refill_s;
        assert_eq!(day, 86_400.0, "the owner's 24 hours");
        let t0 = 1_798_000_000_000u64;
        let mut l = LootedCaches {
            persist: true,
            ..Default::default()
        };
        l.emptied.insert(1, t0);
        l.emptied.insert(2, t0 + 3_600_000);
        let ms = refill_ms(day);
        assert!(l.still_empty(1, Some(t0 + ms - 1), day));
        assert!(!l.still_empty(1, Some(t0 + ms), day));
        // No store clock: nothing refills.
        assert!(l.still_empty(1, None, day));
        assert_eq!(l.refill(t0 + ms - 1, day), Vec::<u64>::new());
        assert_eq!(l.refill(t0 + ms, day), vec![1]);
        assert_eq!(l.refill(t0 + ms + 3_600_000, day), vec![2]);
        assert!(l.emptied.is_empty());
        // An activity map never refills, whatever the clock says.
        let mut a = LootedCaches::default();
        a.emptied.insert(1, t0);
        assert!(a.still_empty(1, Some(t0 + 10 * ms), day));
        assert!(a.refill(t0 + 10 * ms, day).is_empty());
    }

    #[test]
    fn caches_are_a_pure_function_of_the_seed() {
        let f = areas();
        let pois = [Vec3::new(1500.0, 0.0, 200.0)];
        let a = world_areas::place(f, 5, Vec3::ZERO, &pois, flat);
        let c1 = place(f, 5, Vec3::ZERO, &a, &pois, flat);
        let c2 = place(f, 5, Vec3::ZERO, &a, &pois, flat);
        assert_eq!(c1, c2);
        assert!(c1.len() > 10, "{}", c1.len());
        let ids: BTreeSet<u64> = c1.iter().map(|c| c.id).collect();
        assert_eq!(ids.len(), c1.len(), "ids are unique");
        for c in &c1 {
            let def = &f.caches.kinds[c.kind];
            assert!(c.tier >= def.min_tier);
            assert!(c.table.starts_with(&def.table));
        }
        for (i, x) in c1.iter().enumerate() {
            for y in &c1[..i] {
                assert!((x.pos - y.pos).length() >= f.caches.min_gap_m - 1e-3);
            }
        }
    }

    #[test]
    fn the_props_get_their_containers_by_the_seed_and_nothing_else_moves() {
        let f = areas();
        let pois = [Vec3::new(1500.0, 0.0, 200.0)];
        let a = world_areas::place(f, 5, Vec3::ZERO, &pois, flat);
        let before = place(f, 5, Vec3::ZERO, &a, &pois, flat);
        let plane = PropSite {
            species: "airliner_crashed".into(),
            pos: Vec3::new(2000.0, 0.0, 300.0),
            yaw: 0.4,
        };
        let props = [
            PropSite {
                species: "no_such_prop".into(),
                pos: Vec3::new(1200.0, 0.0, 0.0),
                yaw: 0.0,
            },
            // Inside the settlement's safe radius: nothing.
            PropSite {
                species: "airliner_crashed".into(),
                pos: Vec3::new(10.0, 0.0, 0.0),
                yaw: 0.0,
            },
            plane.clone(),
        ];
        let c1 = place_on_props(f, 5, Vec3::ZERO, &props, flat);
        let c2 = place_on_props(f, 5, Vec3::ZERO, &props, flat);
        assert_eq!(c1, c2);
        // The airliner always has its luggage (chance 1), all of it near it.
        let luggage = f
            .caches
            .kinds
            .iter()
            .position(|k| k.kind == CacheKind::Luggage)
            .unwrap();
        let def = f
            .caches
            .props
            .iter()
            .find(|d| d.species == "airliner_crashed")
            .unwrap();
        assert_eq!(c1.len(), def.spots.len());
        for c in &c1 {
            assert_eq!(c.kind, luggage);
            assert!(c.table.starts_with("salvage.luggage.t"), "{}", c.table);
            assert!((c.pos - plane.pos).length() < 30.0);
            assert!(c.tier >= f.caches.kinds[luggage].min_tier);
        }
        let ids: BTreeSet<u64> = before.iter().chain(&c1).map(|c| c.id).collect();
        assert_eq!(ids.len(), before.len() + c1.len(), "ids are unique");
        // The other caches are as they were.
        assert_eq!(before, place(f, 5, Vec3::ZERO, &a, &pois, flat));
    }
}
