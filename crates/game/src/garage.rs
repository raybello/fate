//! The garage (FATE-35, spec 06b §15): swapping and repairing parts on a
//! vehicle at the workbench.
//!
//! A swap takes items from the [`Inventory`] and puts them where the vehicle
//! has parts of the same kind (named by their mount anchor, for example
//! `ANCHOR_wheel_fl`). It:
//!
//! 1. detaches each old part into the inventory as an item with its health;
//! 2. reassembles the vehicle with the new parts, at the same pose
//!    ([`fate_sim::vehicle::assemble`] through [`crate::vehicle::spawn_vehicle`]);
//! 3. recomputes its stats (here, [`TireSummary`] until FATE-33 lands).
//!
//! Swaps and repairs happen within `workbench_radius_m` of a [`Workbench`],
//! or anywhere while the mission-scoped [`FieldToolkit`] is on.

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::Vec3;
use fate_sim::vehicle::{PartLibrary, VehicleDef, iso_inv, iso_mul};
use fate_sim::{Isometry, PhysicsWorld};

use crate::content;
use crate::craft::{CraftError, CraftRules, pay, repair_cost};
use crate::items::{Inventory, ItemInstance, Rarity};
use crate::physics::Physics;
use crate::scavenge::Player;
use crate::terrain::Terrain;
use crate::vehicle::{DriverInput, PartHealth, Vehicle, Vehicles};

/// A workbench: the camp's crafting station.
#[derive(Component, Copy, Clone, Debug, PartialEq)]
pub struct Workbench {
    /// Position, local coordinates.
    pub pos: Vec3,
}

/// Lets a mission swap parts away from a workbench (Mission 1's tyre change).
/// Missions turn it on and off; it is not saved.
#[derive(Resource, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct FieldToolkit(pub bool);

/// The definition a vehicle was last assembled from, kept on its entity so
/// the next swap starts from it.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Loadout(pub VehicleDef);

/// What a swap did.
#[derive(Clone, Debug, PartialEq)]
pub struct SwapReport {
    /// The rebuilt vehicle's entity (the old one is gone).
    pub vehicle: Entity,
    /// Items made from the parts taken off, with their health.
    pub removed: Vec<ItemInstance>,
    /// Anchors that got a new part.
    pub fitted: Vec<String>,
    /// Time to tear down and reassemble, ms (0 where there is no clock).
    pub rebuild_ms: f64,
}

/// Mean tyre stats of a vehicle's fitted tyres, 0 to 100: off-road
/// traction and asphalt grip. FATE-33 replaces this with the full stat set.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TireSummary {
    /// Mean `offroad_traction`.
    pub traction: f32,
    /// Mean `asphalt_grip`.
    pub grip: f32,
}

/// The part library, parsed once.
pub fn library() -> &'static PartLibrary {
    static LIB: OnceLock<PartLibrary> = OnceLock::new();
    LIB.get_or_init(|| content::library().expect("embedded part data"))
}

/// Mean traction and grip of vehicle `v`'s tyres.
pub fn tire_summary(world: &World, v: usize) -> Option<TireSummary> {
    let vehicles = world.get_resource::<Vehicles>()?;
    let a = &vehicles.0.get(v)?.assembly;
    let lib = library();
    let stats: Vec<_> = a
        .wheels
        .iter()
        .filter_map(|w| lib.part(&a.parts[w.part].part_id)?.tire().cloned())
        .collect();
    if stats.is_empty() {
        return None;
    }
    let n = stats.len() as f32;
    Some(TireSummary {
        traction: stats
            .iter()
            .map(|s| f32::from(s.offroad_traction))
            .sum::<f32>()
            / n,
        grip: stats.iter().map(|s| f32::from(s.asphalt_grip)).sum::<f32>() / n,
    })
}

/// Whether vehicle `v` may be worked on: within the workbench radius of a
/// workbench (horizontally), or with the field toolkit on.
pub fn can_work_on(world: &mut World, v: usize) -> bool {
    if world.get_resource::<FieldToolkit>().is_some_and(|f| f.0) {
        return true;
    }
    let Some(root) = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.get(v).map(|e| e.assembly.root))
    else {
        return false;
    };
    let at = world.resource::<Physics>().world.body_state(root).pos;
    let r = CraftRules::builtin().workbench_radius_m;
    let mut q = world.query::<&Workbench>();
    q.iter(world)
        .any(|w| Vec3::new(at.x - w.pos.x, 0.0, at.z - w.pos.z).length() <= r)
}

fn now_ms() -> f64 {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        START
            .get_or_init(std::time::Instant::now)
            .elapsed()
            .as_secs_f64()
            * 1e3
    }
    #[cfg(target_arch = "wasm32")]
    {
        0.0
    }
}

/// Fits inventory items onto vehicle `v`: each `(anchor, instance_id)` puts
/// that item where the part mounted at `anchor` is. See the module docs.
pub fn fit(world: &mut World, v: usize, swaps: &[(&str, u64)]) -> Result<SwapReport, CraftError> {
    if !can_work_on(world, v) {
        return Err(CraftError::NotAtWorkbench);
    }
    let lib = library();
    // Check everything before touching anything.
    let (old_entity, root, def, removed, cargo_loaded) = {
        let vehicles = world.resource::<Vehicles>();
        let entry = vehicles
            .0
            .get(v)
            .ok_or_else(|| CraftError::Unknown(format!("vehicle {v}")))?;
        let def = match world.get::<Loadout>(entry.entity) {
            Some(l) => l.0.clone(),
            None => {
                let id = &world
                    .get::<Vehicle>(entry.entity)
                    .expect("vehicle entity")
                    .id;
                content::vehicle(id).map_err(|e| CraftError::Unknown(e.to_string()))?
            }
        };
        let inv = world.resource::<Inventory>();
        let mut removed = Vec::new();
        let mut used = std::collections::BTreeSet::new();
        for (anchor, id) in swaps {
            let item = inv
                .items
                .iter()
                .find(|i| i.instance_id == *id)
                .ok_or_else(|| CraftError::Unknown(format!("item {id}")))?;
            if !used.insert(*id) {
                return Err(CraftError::Incompatible(format!("item {id} used twice")));
            }
            let new = lib.part(&item.archetype).ok_or_else(|| {
                CraftError::Incompatible(format!("{} is not a part", item.archetype))
            })?;
            let idx = entry
                .assembly
                .mounted_at(anchor)
                .ok_or_else(|| CraftError::Unknown(format!("nothing at {anchor}")))?;
            let old = &entry.assembly.parts[idx];
            if !old.attached {
                return Err(CraftError::Incompatible(format!(
                    "{anchor}: the part is off"
                )));
            }
            if old.kind != new.kind {
                return Err(CraftError::Incompatible(format!(
                    "{anchor} takes a {:?}, {} is a {:?}",
                    old.kind, item.archetype, new.kind
                )));
            }
            let health = world
                .get::<PartHealth>(entry.parts[idx])
                .map_or(1.0, |h| if h.max > 0.0 { h.current / h.max } else { 1.0 });
            removed.push(ItemInstance {
                instance_id: 0,
                archetype: old.part_id.clone(),
                rarity: Rarity::Common,
                perks: Vec::new(),
                health: health.clamp(0.0, 1.0),
                flags: 0,
            });
        }
        let cargo_loaded = entry.cargo.as_ref().is_some_and(|c| !c.items.is_empty());
        (
            entry.entity,
            entry.assembly.root,
            def,
            removed,
            cargo_loaded,
        )
    };
    if cargo_loaded {
        return Err(CraftError::Incompatible(
            "unload the bed before a part swap".into(),
        ));
    }
    let mut new_def = def;
    for ((anchor, id), _) in swaps.iter().zip(&removed) {
        let archetype = world
            .resource::<Inventory>()
            .items
            .iter()
            .find(|i| i.instance_id == *id)
            .map(|i| i.archetype.clone())
            .expect("checked");
        for m in new_def.mounts.iter_mut().filter(|m| m.anchor == *anchor) {
            m.part = archetype.clone();
        }
    }

    // Tear down and reassemble at the same pose.
    let t0 = now_ms();
    let (frame_world, frame_vs, old_wheels, bodies, part_entities) = {
        let vehicles = world.resource::<Vehicles>();
        let e = &vehicles.0[v];
        let s = world.resource::<Physics>().world.body_state(root);
        (
            Isometry {
                pos: s.pos,
                rot: s.rot,
            },
            e.assembly.parts[0].pose_vs,
            e.assembly.wheels.map(|w| w.body),
            e.assembly
                .parts
                .iter()
                .filter(|p| p.attached)
                .map(|p| p.body)
                .collect::<Vec<_>>(),
            e.assembly
                .parts
                .iter()
                .zip(&e.parts)
                .filter(|(p, _)| p.attached)
                .map(|(_, e)| *e)
                .collect::<Vec<_>>(),
        )
    };
    let driver = world.get::<DriverInput>(old_entity).copied();
    {
        let mut p = world.resource_mut::<Physics>();
        for b in bodies {
            if p.world.body_exists(b) {
                p.world.remove_body(b);
            }
        }
    }
    for e in part_entities {
        world.despawn(e);
    }
    world.despawn(old_entity);
    let at = iso_mul(&frame_world, &iso_inv(&frame_vs));
    let new_entity = crate::vehicle::spawn_vehicle_in(world, &new_def, lib, at)
        .map_err(|e| CraftError::Incompatible(e.to_string()))?;
    let (new_root, new_wheels) = {
        let mut vehicles = world.resource_mut::<Vehicles>();
        // spawn_vehicle appended the new vehicle; put it in the old one's place.
        vehicles.0.swap_remove(v);
        let a = &vehicles.0[v].assembly;
        (a.root, a.wheels.map(|w| w.body))
    };
    let rebuild_ms = now_ms() - t0;
    world.entity_mut(new_entity).insert(Loadout(new_def));
    if let Some(d) = driver {
        world.entity_mut(new_entity).insert(d);
    }
    if let Some(mut p) = world.get_resource_mut::<Player>()
        && p.body == root
    {
        p.body = new_root;
    }
    if let Some(mut t) = world.get_resource_mut::<Terrain>() {
        for (b, _) in t.focus.iter_mut() {
            if *b == root {
                *b = new_root;
            } else if let Some(k) = old_wheels.iter().position(|w| w == b) {
                *b = new_wheels[k];
            }
        }
    }

    // Inventory: the new parts leave it, the old ones come back.
    let mut inv = world.resource_mut::<Inventory>();
    let ids: Vec<u64> = swaps.iter().map(|(_, id)| *id).collect();
    inv.items.retain(|i| !ids.contains(&i.instance_id));
    let mut back = Vec::new();
    for item in removed {
        let id = inv.add_item(item);
        back.push(inv.items.last().cloned().expect("just added"));
        debug_assert_eq!(back.last().map(|i| i.instance_id), Some(id));
    }
    Ok(SwapReport {
        vehicle: new_entity,
        removed: back,
        fitted: swaps.iter().map(|(a, _)| a.to_string()).collect(),
        rebuild_ms,
    })
}

/// Repairs the part mounted at `anchor` on vehicle `v` to full health,
/// spending [`repair_cost`]. Returns what was spent.
pub fn repair_part(
    world: &mut World,
    v: usize,
    anchor: &str,
) -> Result<Vec<(String, u32)>, CraftError> {
    if !can_work_on(world, v) {
        return Err(CraftError::NotAtWorkbench);
    }
    let (entity, part_id) = {
        let vehicles = world.resource::<Vehicles>();
        let e = vehicles
            .0
            .get(v)
            .ok_or_else(|| CraftError::Unknown(format!("vehicle {v}")))?;
        let idx = e
            .assembly
            .mounted_at(anchor)
            .ok_or_else(|| CraftError::Unknown(format!("nothing at {anchor}")))?;
        (e.parts[idx], e.assembly.parts[idx].part_id.clone())
    };
    let h = *world
        .get::<PartHealth>(entity)
        .ok_or_else(|| CraftError::Unknown(format!("health of {anchor}")))?;
    let frac = if h.max > 0.0 { h.current / h.max } else { 1.0 };
    let cost = repair_cost(&part_id, frac)?;
    pay(&mut world.resource_mut::<Inventory>(), &cost)?;
    world
        .get_mut::<PartHealth>(entity)
        .expect("checked")
        .current = h.max;
    let mut vehicles = world.resource_mut::<Vehicles>();
    let e = &mut vehicles.0[v];
    if let Some(idx) = e.assembly.mounted_at(anchor) {
        e.assembly.parts[idx].health = e.assembly.parts[idx].max_health;
    }
    Ok(cost)
}
