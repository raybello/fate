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
//! 3. recomputes its stats ([`crate::stats`]; the rebuilt vehicle gets a
//!    fresh [`crate::stats::StatsOf`] on the next tick, and [`stats_of`]
//!    gives them at once).
//!
//! Swaps and repairs happen within `workbench_radius_m` of a [`Workbench`],
//! or anywhere while the mission-scoped [`FieldToolkit`] is on.
//!
//! What may go where is [`validate_fit`] ([`fitting`], FATE-98), the same
//! check the garage ops ([`roster`]) and the FATE-43 reducer use.

pub mod fitting;
pub mod roster;
pub mod store;

pub use fitting::{Finish, FitError, GarageRules, Loadout, validate_fit};
pub use roster::{
    BreakdownReceipt, Choice, Garage, GarageError, GarageId, GarageOp, GarageStore, GarageVehicle,
    Receipt, Selected, SoloGarage, VehicleState, WreckRules, breakdown_preview,
};

use bevy_ecs::prelude::*;
use fate_core::Vec3;
use fate_sim::vehicle::{PartLibrary, VehicleDef, iso_inv, iso_mul};
use fate_sim::{Isometry, PhysicsWorld};

use crate::content;
use crate::craft::{CraftError, CraftRules, pay, repair_cost};
use crate::items::{Inventory, ItemInstance, Rarity};
use crate::physics::Physics;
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
pub struct Assembled(pub VehicleDef);

/// The inventory items fitted to a vehicle, by mount anchor (FATE-111), so
/// a part keeps its rarity and perks when it comes off again. Parts the
/// vehicle was built with have no entry and come off as Common.
#[derive(Component, Clone, Debug, Default, PartialEq)]
pub struct Fitted(pub std::collections::BTreeMap<String, ItemInstance>);

/// One part mounted on a vehicle, for the garage screen.
#[derive(Clone, Debug, PartialEq)]
pub struct FittedPart {
    /// Mount anchor (`ANCHOR_wheel_fl`); `None` for the frame.
    pub anchor: Option<String>,
    /// Part archetype id.
    pub part_id: String,
    /// Part kind.
    pub kind: fate_sim::vehicle::PartKind,
    /// Still attached (not broken off).
    pub attached: bool,
    /// Condition, 0 to 1.
    pub health: f32,
    /// The inventory item it came from, when it was fitted from one.
    pub item: Option<ItemInstance>,
}

/// Every part of vehicle `v`, in assembly order, with its fitted item.
pub fn fitted_parts(world: &World, v: usize) -> Vec<FittedPart> {
    let Some(entry) = world.get_resource::<Vehicles>().and_then(|vs| vs.0.get(v)) else {
        return Vec::new();
    };
    let fitted = world.get::<Fitted>(entry.entity);
    entry
        .assembly
        .parts
        .iter()
        .zip(&entry.parts)
        .map(|(p, e)| FittedPart {
            anchor: p.anchor.clone(),
            part_id: p.part_id.clone(),
            kind: p.kind,
            attached: p.attached,
            health: world.get::<PartHealth>(*e).map_or(1.0, |h| {
                if h.max > 0.0 {
                    (h.current / h.max).clamp(0.0, 1.0)
                } else {
                    1.0
                }
            }),
            item: p
                .anchor
                .as_ref()
                .and_then(|a| fitted.and_then(|f| f.0.get(a)).cloned()),
        })
        .collect()
}

/// One weapon mount on a vehicle, for the garage and the HUD (FATE-109).
#[derive(Clone, Debug, PartialEq)]
pub struct MountSlot {
    /// Mount anchor (`ANCHOR_mount_hood`).
    pub anchor: String,
    /// Weapon size it takes.
    pub size: fate_sim::vehicle::MountSize,
    /// Short label (`HOOD L`).
    pub label: String,
    /// The weapon fitted there; `None` for an empty mount.
    pub fitted: Option<FittedPart>,
}

/// The weapon mounts of vehicle `v`, in its file's order, each with what is
/// fitted (FATE-109). Only the mounts the vehicle has: the HUD shows these.
pub fn weapon_mounts(world: &World, v: usize) -> Vec<MountSlot> {
    let Some(entry) = world.get_resource::<Vehicles>().and_then(|vs| vs.0.get(v)) else {
        return Vec::new();
    };
    let parts = fitted_parts(world, v);
    entry
        .weapon_mounts
        .iter()
        .map(|m| MountSlot {
            anchor: m.anchor.clone(),
            size: m.size,
            label: m.label.clone(),
            fitted: parts
                .iter()
                .find(|p| p.anchor.as_deref() == Some(m.anchor.as_str()))
                .cloned(),
        })
        .collect()
}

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

/// The part library, parsed once.
///
/// On the web the sim's models stream in (FATE-132): a library built before
/// some arrived is rebuilt, once per batch, after they do. The superseded
/// one is leaked, since callers hold `&'static` references to it; that
/// happens at most a few times a session.
pub fn library() -> &'static PartLibrary {
    #[cfg(not(target_arch = "wasm32"))]
    {
        static LIB: std::sync::OnceLock<PartLibrary> = std::sync::OnceLock::new();
        LIB.get_or_init(|| content::library().expect("embedded part data"))
    }
    #[cfg(target_arch = "wasm32")]
    {
        let generation = content::models_generation();
        let mut l = lock(&LIB);
        match *l {
            Some((g, lib)) if g == generation => lib,
            _ => {
                let lib = content::library().expect("embedded part data");
                let lib: &'static PartLibrary = Box::leak(Box::new(lib));
                *l = Some((generation, lib));
                lib
            }
        }
    }
}

/// The library the web last built, and for which models.
#[cfg(target_arch = "wasm32")]
static LIB: std::sync::Mutex<Option<(u64, &'static PartLibrary)>> = std::sync::Mutex::new(None);

#[cfg(target_arch = "wasm32")]
fn lock<T>(m: &std::sync::Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Builds what [`library`] returns ahead of its first use, a file at a time
/// until `slice` is over (FATE-65); true once it is built.
pub fn prepare_library(slice: &fate_core::Slice) -> bool {
    #[cfg(target_arch = "wasm32")]
    if !slice.is_whole() {
        static BUILD: std::sync::Mutex<Option<(u64, content::LibraryBuild)>> =
            std::sync::Mutex::new(None);
        let generation = content::models_generation();
        if lock(&LIB).is_some_and(|(g, _)| g == generation) {
            return true;
        }
        let mut b = lock(&BUILD);
        // More models have arrived since: start again with them.
        if b.as_ref().is_none_or(|(g, _)| *g != generation) {
            *b = Some((generation, content::LibraryBuild::default()));
        }
        let Some((_, build)) = b.as_mut() else {
            return false;
        };
        while !build.step().expect("embedded part data") {
            if slice.over() {
                return false;
            }
        }
        if let Some((_, build)) = b.take() {
            *lock(&LIB) = Some((generation, Box::leak(Box::new(build.lib))));
        }
        return true;
    }
    let _ = (slice, library());
    true
}

/// The definition vehicle `e` was last assembled from: its [`Assembled`],
/// else its vehicle file with the parts actually mounted. A scene may spawn
/// a vehicle from a modified definition without an `Assembled` (`test.craft.fit`
/// spawns street tyres), and the file alone would give the wrong parts.
pub fn loadout_of(world: &World, e: Entity) -> Option<VehicleDef> {
    if let Some(l) = world.get::<Assembled>(e) {
        return Some(l.0.clone());
    }
    let mut def = content::vehicle(&world.get::<Vehicle>(e)?.id).ok()?;
    let entry = world
        .get_resource::<Vehicles>()?
        .0
        .iter()
        .find(|x| x.entity == e)?;
    for p in &entry.assembly.parts {
        if let Some(a) = &p.anchor {
            for m in def.mounts.iter_mut().filter(|m| &m.anchor == a) {
                m.part.clone_from(&p.part_id);
            }
        }
    }
    Some(def)
}

/// Vehicle `v`'s current stats ([`crate::stats::compute`]), with each
/// part's current health.
pub fn stats_of(world: &World, v: usize) -> Option<crate::stats::VehicleStats> {
    let vehicles = world.get_resource::<Vehicles>()?;
    let e = vehicles.0.get(v)?;
    let def = loadout_of(world, e.entity)?;
    let mut a = e.assembly.clone();
    for (p, pe) in a.parts.iter_mut().zip(&e.parts) {
        if let Some(h) = world.get::<PartHealth>(*pe) {
            p.health = h.current;
        }
    }
    Some(crate::stats::compute(&def, &a, library()))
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
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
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
/// that item where the part mounted at `anchor` is, or on the empty weapon
/// mount `anchor` (FATE-109; the weapon's size word must match the mount).
/// See the module docs.
pub fn fit(world: &mut World, v: usize, swaps: &[(&str, u64)]) -> Result<SwapReport, CraftError> {
    if !can_work_on(world, v) {
        return Err(CraftError::NotAtWorkbench);
    }
    let lib = library();
    let rules = GarageRules::builtin();
    let store_ids = crate::inventory_store::active(world);
    // Check everything before touching anything.
    let (old_entity, def, removed, cargo_loaded) = {
        let vehicles = world.resource::<Vehicles>();
        let entry = vehicles
            .0
            .get(v)
            .ok_or_else(|| CraftError::Unknown(format!("vehicle {v}")))?;
        let def = match world.get::<Assembled>(entry.entity) {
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
        // What is on the vehicle as each swap is checked, so the limits
        // count them all: its fitted items, and its other parts as Common
        // items.
        let mut scratch = Loadout::stock(&def, None);
        if let Some(f) = world.get::<Fitted>(entry.entity) {
            scratch.fitted.extend(f.0.clone());
        }
        for (anchor, id) in swaps {
            let item = inv
                .items
                .iter()
                .find(|i| i.instance_id == *id)
                .ok_or_else(|| CraftError::Unknown(format!("item {id}")))?;
            if !used.insert(*id) {
                return Err(CraftError::Incompatible(format!("item {id} used twice")));
            }
            validate_fit(rules, lib, &def, &scratch, anchor, item).map_err(|e| match e {
                FitError::NoMount(a) => CraftError::Unknown(format!("nothing at {a}")),
                e => CraftError::Incompatible(e.to_string()),
            })?;
            scratch.fitted.insert((*anchor).to_string(), item.clone());
            let Some(idx) = entry.assembly.mounted_at(anchor) else {
                // An empty weapon mount (validate_fit checked its size), or
                // a part that broke off.
                if !def.weapon_mounts.iter().any(|m| m.anchor == *anchor) {
                    return Err(CraftError::Incompatible(format!(
                        "{anchor}: the part is off"
                    )));
                }
                removed.push(None);
                continue;
            };
            let old = &entry.assembly.parts[idx];
            let health = world
                .get::<PartHealth>(entry.parts[idx])
                .map_or(1.0, |h| if h.max > 0.0 { h.current / h.max } else { 1.0 });
            // A part fitted from the inventory comes back as that item.
            let back = match world
                .get::<Fitted>(entry.entity)
                .and_then(|f| f.0.get(*anchor))
            {
                Some(item) => ItemInstance {
                    // The store's id, in store mode (FATE-136).
                    instance_id: if store_ids { item.instance_id } else { 0 },
                    health: health.clamp(0.0, 1.0),
                    flags: item.flags & !crate::items::item_flags::EQUIPPED,
                    ..item.clone()
                },
                None => ItemInstance {
                    instance_id: 0,
                    archetype: old.part_id.clone(),
                    rarity: Rarity::Common,
                    perks: Vec::new(),
                    health: health.clamp(0.0, 1.0),
                    flags: 0,
                },
            };
            removed.push(Some(back));
        }
        let cargo_loaded = entry.cargo.as_ref().is_some_and(|c| !c.items.is_empty());
        (entry.entity, def, removed, cargo_loaded)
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
        let mut found = false;
        for m in new_def.mounts.iter_mut().filter(|m| m.anchor == *anchor) {
            m.part = archetype.clone();
            found = true;
        }
        if !found {
            // A weapon on an empty mount.
            new_def.mounts.push(fate_sim::vehicle::MountDef {
                anchor: (*anchor).to_string(),
                part: archetype,
                suffix: String::new(),
                mirror: false,
                node: None,
            });
        }
    }

    // The fitted items, with the swapped ones in place.
    let mut fitted = world.get::<Fitted>(old_entity).cloned().unwrap_or_default();
    for (anchor, id) in swaps {
        if let Some(item) = world
            .resource::<Inventory>()
            .items
            .iter()
            .find(|i| i.instance_id == *id)
        {
            let mut item = item.clone();
            item.flags |= crate::items::item_flags::EQUIPPED;
            fitted.0.insert((*anchor).to_string(), item);
        }
    }

    // Tear down and reassemble at the same pose.
    let (new_entity, rebuild_ms) = rebuild(world, v, &new_def, None)?;
    world.entity_mut(new_entity).insert(fitted);

    // In store mode (FATE-136) a garage vehicle's swaps go to the store as
    // `equip` calls, and the parts that come off keep their store ids.
    let store = store_ids;
    if store && let Some(GarageId(vehicle)) = world.get::<GarageId>(new_entity).copied() {
        let keys = store::Keys::solo();
        let tick = world.get_resource::<fate_core::Tick>().map_or(0, |t| t.0);
        let calls: Vec<(fate_meta::MountSlot, u64)> = swaps
            .iter()
            .filter_map(|(anchor, id)| {
                let inv = world.resource::<Inventory>();
                let a = &inv.items.iter().find(|i| i.instance_id == *id)?.archetype;
                Some((store::slot_of(keys, anchor, a), *id))
            })
            .collect();
        let mut reqs = world.resource_mut::<crate::meta_bridge::MetaRequests>();
        for (slot, item) in calls {
            reqs.push(tick, 0, |req| fate_meta::wire::Call::Equip {
                req,
                vehicle,
                slot,
                item,
            });
        }
    }
    // Inventory: the new parts leave it, the old ones come back.
    let mut inv = world.resource_mut::<Inventory>();
    let ids: Vec<u64> = swaps.iter().map(|(_, id)| *id).collect();
    inv.items.retain(|i| !ids.contains(&i.instance_id));
    let mut back = Vec::new();
    for mut item in removed.into_iter().flatten() {
        if store && item.instance_id != 0 {
            item.flags &= !crate::items::item_flags::EQUIPPED;
            inv.next_instance = inv.next_instance.max(item.instance_id);
            inv.items.push(item.clone());
            back.push(item);
            continue;
        }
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

/// Tears vehicle `v` down and assembles `def` in its place, at `at` or (with
/// `None`) where it stands, keeping its index in [`Vehicles`], its driver,
/// its [`Fitted`] items, its [`GarageId`] and its [`Finish`]. The player, the terrain focus, the floating-origin
/// focus and possession follow the new bodies. Returns the new entity and
/// the rebuild time, ms.
pub fn rebuild(
    world: &mut World,
    v: usize,
    def: &VehicleDef,
    at: Option<Isometry>,
) -> Result<(Entity, f64), CraftError> {
    let lib = library();
    let t0 = now_ms();
    let (old_entity, root, frame_world, frame_vs, old_wheels, bodies, part_entities) = {
        let vehicles = world.resource::<Vehicles>();
        let e = vehicles
            .0
            .get(v)
            .ok_or_else(|| CraftError::Unknown(format!("vehicle {v}")))?;
        let root = e.assembly.root;
        let s = world.resource::<Physics>().world.body_state(root);
        (
            e.entity,
            root,
            Isometry {
                pos: s.pos,
                rot: s.rot,
            },
            e.assembly.parts[0].pose_vs,
            e.assembly.wheels.iter().map(|w| w.body).collect::<Vec<_>>(),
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
    let fitted = world.get::<Fitted>(old_entity).cloned();
    // Which garage vehicle it is, and its finish (FATE-98), stay with it.
    let garage_id = world.get::<GarageId>(old_entity).copied();
    let finish = world.get::<Finish>(old_entity).copied();
    let parked = world.get::<crate::possess::Parked>(old_entity).is_some();
    let possessable = world
        .get::<crate::possess::Possessable>(old_entity)
        .is_some();
    let at = at.unwrap_or_else(|| iso_mul(&frame_world, &iso_inv(&frame_vs)));
    // Validate the replacement before tearing down the old vehicle so a failed
    // assembly (such as a missing sim model) leaves the existing vehicle and
    // `Vehicles` entry intact, while still removing old bodies/entities before
    // spawning new ones so physics handle order stays bit-identical.
    crate::vehicle::validate_vehicle(def, lib, at)
        .map_err(|e| CraftError::Incompatible(e.to_string()))?;
    {
        let mut p = world.resource_mut::<Physics>();
        for b in bodies {
            if p.world.body_exists(b) {
                p.world.remove_body(b);
            }
        }
    }
    for e in part_entities {
        if world.get_entity(e).is_ok() {
            world.despawn(e);
        }
    }
    world.despawn(old_entity);
    let new_entity = crate::vehicle::spawn_vehicle_in(world, def, lib, at)
        .map_err(|e| CraftError::Incompatible(e.to_string()))?;
    let (new_root, new_wheels) = {
        let mut vehicles = world.resource_mut::<Vehicles>();
        // spawn_vehicle appended the new vehicle; put it in the old one's place.
        vehicles.0.swap_remove(v);
        let a = &vehicles.0[v].assembly;
        (a.root, a.wheels.iter().map(|w| w.body).collect::<Vec<_>>())
    };
    let rebuild_ms = now_ms() - t0;
    world.entity_mut(new_entity).insert(Assembled(def.clone()));
    if let Some(f) = fitted {
        world.entity_mut(new_entity).insert(f);
    }
    if let Some(d) = driver {
        world.entity_mut(new_entity).insert(d);
    }
    if let Some(id) = garage_id {
        world.entity_mut(new_entity).insert(id);
    }
    if let Some(f) = finish {
        world.entity_mut(new_entity).insert(f);
    }
    if parked {
        world.entity_mut(new_entity).insert(crate::possess::Parked);
    }
    if possessable {
        crate::possess::make_possessable_vehicle_in(world, new_entity);
    }
    crate::possess::rehome(world, old_entity, new_entity);
    crate::scavenge::rebuilt(world, root, new_root);
    if let Some(mut f) = world.get_resource_mut::<crate::origin::Focus>()
        && f.0 == root
    {
        f.0 = new_root;
    }
    if let Some(mut t) = world.get_resource_mut::<Terrain>() {
        for (b, _) in t.focus.iter_mut() {
            if *b == root {
                *b = new_root;
            } else if let Some(k) = old_wheels.iter().position(|w| w == b) {
                // Another class may have fewer wheels.
                *b = new_wheels.get(k).copied().unwrap_or(new_root);
            }
        }
    }
    Ok((new_entity, rebuild_ms))
}

/// Spawns a vehicle from `loadout` at `at` (FATE-98): its parts as fitted
/// items ([`Fitted`]), each part's health from its item's condition, and
/// `selected` marking it ([`GarageId`] for a garage vehicle, the loaner's
/// [`Finish`] for the loaner). Returns the entity; it is the last entry in
/// [`Vehicles`].
pub fn spawn_loadout(
    world: &mut World,
    loadout: &Loadout,
    selected: Selected,
    at: Isometry,
) -> Result<Entity, CraftError> {
    let base =
        content::vehicle(&loadout.vehicle).map_err(|e| CraftError::Unknown(e.to_string()))?;
    let def = loadout.def(&base);
    let e = crate::vehicle::spawn_vehicle_in(world, &def, library(), at)
        .map_err(|e| CraftError::Incompatible(e.to_string()))?;
    world
        .entity_mut(e)
        .insert((Assembled(def), Fitted(loadout.fitted.clone())));
    match selected {
        Selected::Owned(id) => {
            world.entity_mut(e).insert(GarageId(id));
        }
        Selected::Loaner => {
            world
                .entity_mut(e)
                .insert(GarageRules::builtin().loaner.look);
        }
    }
    let v = world.resource::<Vehicles>().0.len() - 1;
    apply_condition(world, v, loadout);
    debug_assert_one_live_each(world);
    Ok(e)
}

/// Debug builds: panics if two live vehicles are the same garage vehicle
/// (FATE-37: the stacked pickups at spawn were first taken for one).
#[track_caller]
pub fn debug_assert_one_live_each(world: &mut World) {
    if cfg!(debug_assertions) {
        let mut ids: Vec<u64> = world
            .query::<&GarageId>()
            .iter(world)
            .map(|g| g.0)
            .collect();
        let n = ids.len();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), n, "a garage vehicle is live more than once");
    }
}

/// Sets each part of vehicle `v` to the condition of its item in `loadout`.
pub(crate) fn apply_condition(world: &mut World, v: usize, loadout: &Loadout) {
    let parts: Vec<(usize, Entity, f32)> = {
        let entry = &world.resource::<Vehicles>().0[v];
        entry
            .assembly
            .parts
            .iter()
            .zip(&entry.parts)
            .enumerate()
            .filter_map(|(i, (p, pe))| {
                let item = loadout.fitted.get(p.anchor.as_ref()?)?;
                Some((i, *pe, item.health.clamp(0.0, 1.0)))
            })
            .collect()
    };
    for (i, pe, frac) in parts {
        if let Some(mut h) = world.get_mut::<PartHealth>(pe) {
            h.current = h.max * frac;
        }
        let mut vs = world.resource_mut::<Vehicles>();
        let p = &mut vs.0[v].assembly.parts[i];
        p.health = p.max_health * frac;
    }
}

/// Sets vehicle `v`'s parts to the condition in its garage record (its
/// [`GarageId`]), after the record changed under it: a repair through the
/// store (FATE-98). Unlike [`swap_in`], it does not write the vehicle back
/// to the record first. Does nothing for a vehicle that is not a garage
/// vehicle.
pub fn load_condition(world: &mut World, v: usize) {
    let Some(id) = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.get(v))
        .and_then(|e| world.get::<GarageId>(e.entity))
        .map(|g| g.0)
    else {
        return;
    };
    let Some(loadout) = world
        .get_resource::<Garage>()
        .and_then(|g| g.get(id))
        .map(|r| r.loadout.clone())
    else {
        return;
    };
    apply_condition(world, v, &loadout);
}

/// Vehicle `v` as a [`Loadout`]: its [`Fitted`] items, and the other parts
/// it carries as Common items (id 0), each with its current condition.
/// Parts broken off are not on it.
pub fn loadout_from_world(world: &World, v: usize) -> Option<Loadout> {
    let entry = world.get_resource::<Vehicles>()?.0.get(v)?;
    let id = world.get::<Vehicle>(entry.entity)?.id.clone();
    let fitted = world.get::<Fitted>(entry.entity);
    let mut l = Loadout {
        vehicle: id,
        fitted: Default::default(),
    };
    for (p, pe) in entry.assembly.parts.iter().zip(&entry.parts) {
        let Some(anchor) = &p.anchor else { continue };
        if !p.attached {
            continue;
        }
        let mut item = fitted
            .and_then(|f| f.0.get(anchor).cloned())
            .unwrap_or_else(|| fitting::stock_item(&p.part_id));
        item.archetype.clone_from(&p.part_id);
        item.health = world.get::<PartHealth>(*pe).map_or(1.0, |h| {
            if h.max > 0.0 {
                (h.current / h.max).clamp(0.0, 1.0)
            } else {
                1.0
            }
        });
        l.fitted.insert(anchor.clone(), item);
    }
    Some(l)
}

/// Writes vehicle `v` back to its garage record (its [`GarageId`]), after
/// swaps at the garage pad or a run. Does nothing for a vehicle that is
/// not a garage vehicle.
pub fn sync_to_garage(world: &mut World, v: usize) {
    let Some(entity) = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.get(v))
        .map(|e| e.entity)
    else {
        return;
    };
    let Some(GarageId(id)) = world.get::<GarageId>(entity).copied() else {
        return;
    };
    let Some(l) = loadout_from_world(world, v) else {
        return;
    };
    // The cell's charge (FATE-97): kept per vehicle; activities start full.
    let charge = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.get(v))
        .and_then(|e| e.drivetrain.as_ref())
        .map(|(def, st)| st.charge_frac(def));
    if let Some(mut g) = world.get_resource_mut::<Garage>()
        && let Some(rec) = g.vehicles.iter_mut().find(|r| r.id == id)
    {
        rec.loadout = l;
        if let Some(c) = charge {
            rec.charge = c;
        }
    }
}

/// Sets vehicle `v`'s cell to `frac` of its capacity (FATE-97: a garage
/// vehicle resumed in the open world keeps its charge; activities start
/// full).
pub fn set_charge(world: &mut World, v: usize, frac: f32) {
    let Some(mut vs) = world.get_resource_mut::<Vehicles>() else {
        return;
    };
    if let Some((def, st)) = vs.0.get_mut(v).and_then(|e| e.drivetrain.as_mut()) {
        st.charge_kwh = def.battery.capacity_kwh * frac.clamp(0.0, 1.0);
    }
}

/// Puts `selected` in place of vehicle `v`, where it stands (FATE-98: the
/// garage pad shows the focused garage vehicle; a run starts in the picked
/// one). The outgoing vehicle is written back to its garage record first.
/// Returns the new entity.
pub fn swap_in(world: &mut World, v: usize, selected: Selected) -> Result<Entity, CraftError> {
    sync_to_garage(world, v);
    let rules = GarageRules::builtin();
    let loadout = match selected {
        Selected::Owned(id) => world
            .get_resource::<Garage>()
            .and_then(|g| g.get(id))
            .map(|r| r.loadout.clone())
            .ok_or_else(|| CraftError::Unknown(format!("garage vehicle {id}")))?,
        Selected::Loaner => rules
            .loaner
            .loadout(library())
            .map_err(CraftError::Unknown)?,
    };
    let base =
        content::vehicle(&loadout.vehicle).map_err(|e| CraftError::Unknown(e.to_string()))?;
    let def = loadout.def(&base);
    let (e, _) = rebuild(world, v, &def, None)?;
    world
        .entity_mut(e)
        .insert(Fitted(loadout.fitted.clone()))
        .remove::<(GarageId, Finish)>();
    match selected {
        Selected::Owned(id) => {
            world.entity_mut(e).insert(GarageId(id));
        }
        Selected::Loaner => {
            world.entity_mut(e).insert(rules.loaner.look);
        }
    }
    apply_condition(world, v, &loadout);
    debug_assert_one_live_each(world);
    Ok(e)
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
