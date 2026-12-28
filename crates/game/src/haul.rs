//! Hauling (FATE-52, Mission 2 "Running Water"): collect cargo pickups at a
//! depot, carry them in the bed, and unload them at a drop-off, for
//! `ObjectiveKind::Haul(item, n, area, depot)`.
//!
//! - **Collect.** The depot's items are cargo pickups ([`crate::cargo::spawn_pickup_in`]):
//!   driving within the pickup radius collects one into the inventory, and
//!   [`load_collected`] puts it in the bed (at the lowest free spot).
//! - **Unload.** Stopped in the drop-off area, [`unload`] takes every such
//!   item out of the bed and counts it; [`place_delivered`] stacks fixed
//!   copies there (the pump stage lays them).
//! - **Breakage.** An item that breaks in transit ([`crate::cargo::CargoBreaks`])
//!   is replaced at the depot ([`respawn_broken`]).

use bevy_ecs::prelude::*;
use fate_core::Vec3;
use fate_sim::{BodyDesc, BodyKind, ColliderDesc, Isometry, PhysicsWorld};

use crate::cargo::{CargoBreaks, CargoContent, CargoQueue, LoadCargo};
use crate::items::{Inventory, item_flags};
use crate::physics::Physics;
use crate::vehicle::Vehicles;

/// Gap between depot items laid side by side, m.
pub const DEPOT_GAP_M: f32 = 0.15;

/// How many `item`s are in vehicle `v`'s bed.
pub fn bed_count(world: &World, v: usize, item: &str) -> u32 {
    world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.get(v))
        .and_then(|e| e.cargo.as_ref())
        .map_or(0, |c| {
            c.manifest
                .entries
                .iter()
                .filter(|x| x.item_id == item)
                .count() as u32
        })
}

/// Moves every collected `item` (cargo-flagged, in the inventory) into
/// vehicle `v`'s bed. Returns how many.
pub fn load_collected(world: &mut World, v: usize, item: &str) -> u32 {
    let n = {
        let mut inv = world.resource_mut::<Inventory>();
        let before = inv.items.len();
        inv.items
            .retain(|x| !(x.archetype == item && x.flags & item_flags::CARGO != 0));
        before - inv.items.len()
    };
    let mut q = world.resource_mut::<CargoQueue>();
    for _ in 0..n {
        q.0.push(LoadCargo {
            vehicle: v,
            item_id: item.to_string(),
            at: None,
            strapped: false,
        });
    }
    n as u32
}

/// Takes every `item` out of vehicle `v`'s bed and removes it. Returns how
/// many.
pub fn unload(world: &mut World, v: usize, item: &str) -> u32 {
    let entities: Vec<Entity> = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.get(v))
        .and_then(|e| e.cargo.as_ref())
        .map(|c| {
            c.items
                .iter()
                .zip(&c.manifest.entries)
                .filter(|(_, m)| m.item_id == item)
                .map(|(i, _)| i.entity)
                .collect()
        })
        .unwrap_or_default();
    let mut n = 0;
    for e in entities {
        if let Some((body, _)) = crate::cargo::take_item(world, e) {
            world.resource_mut::<Physics>().world.remove_body(body);
            world.despawn(e);
            n += 1;
        }
    }
    n
}

/// Where the `k`th item lies in a row at `at` (facing its way): side by
/// side along its right, `width` apart.
fn row(at: &Isometry, k: u32, width: f32, height: f32) -> Isometry {
    let right = at.rot * Vec3::X;
    Isometry {
        pos: at.pos
            + right * ((k as f32 - 2.5) * (width + DEPOT_GAP_M))
            + Vec3::new(0.0, height + 0.02, 0.0),
        rot: at.rot,
    }
}

/// The item's width across its length and its half height, m.
fn footprint(world: &World, item: &str) -> Option<(f32, f32)> {
    let def = world.get_resource::<CargoContent>()?.lib.get(item)?.clone();
    let he = def.shape.half_extents();
    Some((2.0 * he.x, he.y))
}

/// Spawns `count` pickups of `item` in a row at `at` (the depot), from slot
/// `first` on: `fixed` ones rest where they are laid, loose ones are bodies
/// (see [`crate::cargo::spawn_pickup_in`]). Returns their entities.
pub fn spawn_row(
    world: &mut World,
    item: &str,
    at: &Isometry,
    first: u32,
    count: u32,
    fixed: bool,
) -> Vec<Entity> {
    let Some((w, h)) = footprint(world, item) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for k in first..first + count {
        let pose = row(at, k % 6, w, h + (k / 6) as f32 * 2.0 * h);
        let Some((e, body)) = crate::cargo::spawn_pickup_in(world, item, pose, fixed) else {
            continue;
        };
        // Terrain colliders follow a loose one, so it rests on the ground.
        if !fixed && let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
            t.focus.push((body, false));
        }
        out.push(e);
    }
    out
}

/// Replaces every broken `item` with a pickup at the depot, resting there
/// (fixed). Returns how many.
pub fn respawn_broken(world: &mut World, item: &str, depot: &Isometry) -> u32 {
    let n = {
        let Some(mut b) = world.get_resource_mut::<CargoBreaks>() else {
            return 0;
        };
        let before = b.events.len();
        b.events.retain(|e| e.item_id != item);
        (before - b.events.len()) as u32
    };
    if n > 0 {
        spawn_row(world, item, depot, 0, n, true);
    }
    n
}

/// A delivered item: fixed, drawn from its model.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Delivered {
    /// Cargo prefab id.
    pub item: String,
}

/// Lays the `k`th delivered `item` at `at`: fixed, in rows of six, stacked.
pub fn place_delivered(world: &mut World, item: &str, at: &Isometry, k: u32) {
    let Some(def) = world
        .get_resource::<CargoContent>()
        .and_then(|c| c.lib.get(item).cloned())
    else {
        return;
    };
    let he = def.shape.half_extents();
    let pose = row(at, k % 6, 2.0 * he.x, he.y + (k / 6) as f32 * 2.0 * he.y);
    let (shape, srot) = def.shape.physics();
    let body = {
        let mut p = world.resource_mut::<Physics>();
        let b = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: pose.pos,
            rot: pose.rot,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(shape.clone());
        c.rot = srot;
        p.world.add_collider(b, &c);
        b
    };
    let e = crate::physics::track_in(
        world,
        body,
        BodyKind::Fixed,
        vec![(
            shape,
            Isometry {
                pos: Vec3::ZERO,
                rot: srot,
            },
        )],
    );
    world.entity_mut(e).insert(Delivered { item: item.into() });
    if let Some((glb, node)) = &def.model {
        world
            .entity_mut(e)
            .insert(crate::structure::StructureModel {
                model: glb.clone(),
                node: node.clone(),
                local: Isometry::IDENTITY,
            });
    }
}
