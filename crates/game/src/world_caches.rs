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
//! **Respawn rule.** Caches never refill within a world. An activity map
//! is built fresh each run, so it starts full every time; a player world
//! keeps a [`LootedCaches`] set (in the local save, [`SaveFile`]'s
//! `looted_caches`) and spawns those caches already emptied.
//!
//! [`SaveFile`]: crate::save::SaveFile

use std::collections::BTreeSet;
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
}

impl CacheKind {
    /// Its name in the docs.
    pub fn name(self) -> &'static str {
        match self {
            Self::Crate => "salvage crate",
            Self::Wreck => "abandoned wreck",
            Self::Supply => "supply drop",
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
    /// The kinds.
    pub kinds: Vec<CacheKindDef>,
}

impl CachesDef {
    /// Checks the numbers.
    pub fn check(&self, tiers: usize) -> Result<(), String> {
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

/// The caches a player world has emptied (by placement id). Activity maps
/// leave it empty and never save it.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct LootedCaches {
    /// Emptied caches.
    pub ids: BTreeSet<u64>,
    /// This world keeps them (a player world).
    pub persist: bool,
}

impl LootedCaches {
    /// A player world's set for world `seed`, from the save.
    pub fn from_save(save: &crate::save::SaveFile, seed: u64) -> Self {
        Self {
            ids: save.looted_caches.get(&seed).cloned().unwrap_or_default(),
            persist: true,
        }
    }

    /// Writes a player world's set into the save (an activity map's is
    /// never kept).
    pub fn write_save(&self, save: &mut crate::save::SaveFile, seed: u64) {
        if self.persist && !self.ids.is_empty() {
            save.looted_caches.insert(seed, self.ids.clone());
        }
    }
}

/// Spawns every cache: its prefab at its spot with its tier's table. One
/// already in [`LootedCaches`] spawns emptied.
pub fn install(world: &mut World, f: &AreasFile, caches: &[CachePlacement]) {
    world.init_resource::<LootedCaches>();
    let looted = world.resource::<LootedCaches>().ids.clone();
    for c in caches {
        let def = &f.caches.kinds[c.kind];
        let Some(p) = prefab(&def.prefab) else {
            continue;
        };
        let e =
            crate::scavenge::spawn_prefab_in(world, p, c.pos, Quat::from_rotation_y(c.yaw), c.seed);
        if let Some(mut n) = world.get_mut::<SalvageNode>(e) {
            n.table = c.table.clone();
            if looted.contains(&c.id) {
                n.used = n.charges;
            }
        }
        world.entity_mut(e).insert(Cache {
            id: c.id,
            kind: c.kind,
        });
    }
}

/// Notes every emptied cache in [`LootedCaches`] (a player world saves the
/// set).
pub fn note_looted(q: Query<(&Cache, &SalvageNode)>, mut looted: ResMut<LootedCaches>) {
    for (c, n) in &q {
        if n.left() == 0 && !looted.ids.contains(&c.id) {
            looted.ids.insert(c.id);
        }
    }
}

/// Adds [`note_looted`] after scavenging, and the [`LootedCaches`] set.
/// Call after [`crate::scavenge::install`].
pub fn add_systems(app: &mut fate_core::App) {
    app.world.init_resource::<LootedCaches>();
    app.fixed.add_systems(
        note_looted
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
    fn a_player_world_keeps_its_looted_set_and_an_activity_map_does_not() {
        let mut save = crate::save::SaveFile::new(crate::items::Inventory::default());
        let mut l = LootedCaches::default();
        l.ids.insert(7);
        l.write_save(&mut save, 26);
        assert!(save.looted_caches.is_empty(), "activity maps never save");
        l.persist = true;
        l.write_save(&mut save, 26);
        let text = save.to_text().expect("save");
        let back = crate::save::SaveFile::from_text(&text).expect("load");
        assert_eq!(LootedCaches::from_save(&back, 26).ids, l.ids);
        assert!(LootedCaches::from_save(&back, 27).ids.is_empty());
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
}
