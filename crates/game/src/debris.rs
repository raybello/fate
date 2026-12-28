//! World objects' debris as store claims (FATE-136 part 2). In store mode
//! a prop chunk that breaks, or a part that comes off a vehicle the player
//! does not own, drops one pickup naming the object: the world (or
//! activity run), its placement and its catalog object. Collecting it
//! queues a `ClaimDebris`; the store prices it from its catalog (never the
//! client) and claims each placement's piece once per world, a set piece
//! once per world.
//!
//! A placement is the chunk an object spawned in and its spawn index in
//! that chunk ([`place`]). There are two placement spaces:
//!
//! - **World-placed** objects, spawned with the scene before its first
//!   tick: the n-th object spawned in the chunk since the world opened. A
//!   scene spawns the same objects in the same order, so a reload names the
//!   same placements, and what was claimed stays claimed.
//! - **Run-time** spawns (a vehicle that arrives during play, an enemy): the
//!   n-th run-time spawn in the chunk this session, claimed in the session's
//!   own world id ([`claim_world`]: the world mixed with the session
//!   nonce). So a later session's spawn at the same index is a new object,
//!   and an earlier session's claims never mark it.
//!
//! In store mode an object the store cannot price (a part with no store
//! item, an object outside the catalog or the grid) grants nothing: it is
//! logged and counted in [`Unpriced`], and the tests keep it at zero.

use std::collections::BTreeMap;

use bevy_ecs::prelude::*;
use fate_core::origin::WorldOrigin;
use fate_meta::{ChunkCoord, DebrisClass, DebrisId, Placement};
use glam::Vec3;

/// Spawn indices handed out so far, by chunk: world-placed, and run-time
/// this session.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Placements {
    /// World-placed objects.
    pub world: BTreeMap<ChunkCoord, u32>,
    /// Run-time spawns.
    pub live: BTreeMap<ChunkCoord, u32>,
}

/// What a debris claim needs from the world (store mode, the world, the
/// session, the unpriced count), for the systems that break things.
#[derive(bevy_ecs::system::SystemParam)]
pub struct DebrisCtx<'w> {
    store: Option<Res<'w, crate::garage::store::StoreMode>>,
    terrain: Option<Res<'w, crate::terrain::Terrain>>,
    session: Option<Res<'w, crate::meta_bridge::MetaRequests>>,
    unpriced: Option<ResMut<'w, Unpriced>>,
}

impl DebrisCtx<'_> {
    /// The store mode is on: debris is the store's to price.
    pub fn store_on(&self) -> bool {
        self.store.as_ref().is_some_and(|s| s.0)
    }

    /// [`claim_world`] for an object placed as `placed`.
    pub fn world(&self, placed: Placed) -> u64 {
        claim_world(self.terrain.as_deref(), placed, self.session.as_deref())
    }

    /// [`unpriced`]: logged, counted, granted nothing.
    pub fn unpriced(&mut self, what: &str) {
        unpriced(self.unpriced.as_deref_mut(), what);
    }
}

/// Debris the store could not price, in store mode (granted nothing).
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Unpriced(pub u32);

/// Notes debris the store cannot price: logged, counted, granted nothing.
pub fn unpriced(n: Option<&mut Unpriced>, what: &str) {
    tracing::warn!("debris with no store price, nothing granted: {what}");
    if let Some(n) = n {
        n.0 += 1;
    }
}

/// Where a world object spawned: on a vehicle's entity and a prop chunk.
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Placed {
    /// The chunk it spawned in.
    pub chunk: ChunkCoord,
    /// Its spawn index in that chunk, in its placement space.
    pub index: u32,
    /// Spawned at run time (after the scene's first tick): its index is
    /// this session's.
    pub live: bool,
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
/// and the next spawn index there, world-placed before the first tick and
/// run-time after.
pub fn place(world: &mut World, pos: Vec3) -> Placed {
    let live = world
        .get_resource::<fate_core::Tick>()
        .is_some_and(|t| t.0 > 0);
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
    let n = if live { &mut p.live } else { &mut p.world }
        .entry(chunk)
        .or_default();
    let index = *n;
    *n += 1;
    Placed { chunk, index, live }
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

/// The world a claim for an object placed as `placed` names: the world
/// ([`world_id`]), and for a run-time spawn the world mixed with this
/// session's nonce (`MetaRequests::nonce`), its own placement space.
pub fn claim_world(
    terrain: Option<&crate::terrain::Terrain>,
    placed: Placed,
    session: Option<&crate::meta_bridge::MetaRequests>,
) -> u64 {
    let w = world_id(terrain);
    if !placed.live {
        return w;
    }
    let nonce = session.map_or(0, |r| r.nonce);
    fate_meta::key_hash(&format!("live:{w:016x}:{nonce:016x}"))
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
