//! World objects' debris as store claims (FATE-136 part 2). In store mode
//! a prop chunk that breaks, or a part that comes off a vehicle the player
//! does not own, drops one pickup naming the object: the world (or
//! activity run), its placement and its catalog object. Collecting it
//! queues a `ClaimDebris`; the store prices it from its catalog (never the
//! client) and claims each placement's piece once per world, a set piece
//! once per world.
//!
//! A placement is the chunk an object spawned in and its spawn index in
//! that chunk ([`place`]): the n-th object spawned there since the world
//! opened. A scene spawns the same objects in the same order, so a reload
//! names the same placements, and what was claimed stays claimed.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use fate_core::origin::WorldOrigin;
use fate_meta::{ChunkCoord, DebrisClass, DebrisId, Placement};
use glam::Vec3;

/// Spawn indices handed out so far, by chunk.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Placements(pub BTreeMap<ChunkCoord, u32>);

/// Where a world object spawned: on a vehicle's entity and a prop chunk.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// The chunk it spawned in.
    pub chunk: ChunkCoord,
    /// Its spawn index in that chunk.
    pub index: u32,
}

impl Placed {
    /// The placement of one piece of it.
    pub fn piece(self, piece: usize, class: DebrisClass) -> Placement {
        Placement {
            chunk: self.chunk,
            index: self.index,
            piece: piece.min(usize::from(u16::MAX)) as u16,
            class,
        }
    }
}

/// Places an object spawning at `pos` (sim space): its chunk in the world
/// and the next spawn index there.
pub fn place(world: &mut World, pos: Vec3) -> Placed {
    let origin = world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default();
    let c = origin.to_world(pos).chunk;
    let narrow = |v: i64| v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32;
    let chunk = ChunkCoord {
        x: narrow(c.x),
        y: narrow(c.y),
        z: narrow(c.z),
    };
    let mut p = world.get_resource_or_insert_with(Placements::default);
    let n = p.0.entry(chunk).or_default();
    let index = *n;
    *n += 1;
    Placed { chunk, index }
}

/// The world a debris claim names: the player's world in the world store
/// when one is attached, else the terrain's seed (a scene, an activity
/// map); 0 with no terrain.
pub fn world_id(terrain: Option<&crate::terrain::Terrain>) -> u64 {
    let Some(t) = terrain else { return 0 };
    match &t.world.saved {
        Some(s) => fate_meta::key_hash(&format!("world:{}", s.meta.id.0)),
        None => fate_meta::key_hash(&format!("seed:{}", t.world.seed)),
    }
}

/// The catalog object for `object` at `placement`, when the store would
/// take the claim: the object is in its catalog, of the placement's class,
/// and the placement is inside the world's chunk grid. Anything else is
/// not queued (the store would refuse it as implausible, and a claim it
/// refuses for the rate is retried).
pub fn claimable(placement: Placement, object: &str) -> Option<DebrisId> {
    let (rules, catalog, _) = crate::meta_bridge::solo_parts();
    let id = DebrisId::of(object);
    let def = catalog.debris.get(&id)?;
    let half = rules.economy.debris_grid_half_chunks.max(0).unsigned_abs();
    let c = placement.chunk;
    let inside = [c.x, c.y, c.z].iter().all(|v| v.unsigned_abs() < half);
    (def.key == object && def.class == placement.class && inside).then_some(id)
}

/// What the store gives for `object` (its bill times `salvage_fraction`,
/// rounded down), by material key, for the HUD.
pub fn preview(object: DebrisId) -> Vec<(String, u32)> {
    let (rules, catalog, _) = crate::meta_bridge::solo_parts();
    let keys = crate::garage::store::Keys::solo();
    catalog.debris.get(&object).map_or(vec![], |d| {
        d.bill
            .iter()
            .map(|&(m, g)| {
                (
                    keys.material_key(m),
                    fate_meta::craft::salvage_grams(f64::from(g), rules.economy.salvage_fraction),
                )
            })
            .filter(|(_, g)| *g > 0)
            .collect()
    })
}
