//! The world for a player who comes in during play (FATE-57, FATE-62): what
//! the server captures and how the client's own scene takes it.
//!
//! A client builds the scene as it was at the start, but vehicles have come
//! and gone since: respawns, husks cleared away, parts broken off. So the
//! capture lists the vehicles there are now, by [`NetId`], with who drives
//! each and which physics bodies and joints it has. The client removes the
//! vehicles that are gone, builds the ones it lacks, takes the server's
//! physics world, and points every vehicle at its bodies in it.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use fate_core::Tick;
use fate_sim::{BodyHandle, Isometry, JointHandle, PhysicsWorld};
use fate_world::colliders::SavedColliders;
use serde::{Deserialize, Serialize};

use crate::physics::{Physics, SimBody};
use crate::replicate::{NetId, NetIds};
use crate::terrain::Terrain;
use crate::vehicle::{DriverInput, VehicleEntry, Vehicles};
use crate::weapons::Team;

#[derive(Serialize, Deserialize)]
struct WorldCapture {
    tick: u32,
    physics: Vec<u8>,
    /// In the order of [`Vehicles`].
    vehicles: Vec<VehicleCapture>,
    /// [`Terrain::focus`].
    focus: Vec<(u32, bool)>,
    terrain_edits: Vec<(u32, fate_world::edit::Edit)>,
    /// Which of `physics`'s bodies are the terrain's colliders.
    terrain_colliders: Option<SavedColliders>,
}

/// One vehicle: who it is, and its handles into the captured physics world.
#[derive(Serialize, Deserialize)]
struct VehicleCapture {
    id: u32,
    def_id: String,
    slot: Option<usize>,
    team: Option<u8>,
    root: u32,
    parts: Vec<PartCapture>,
    joints: Vec<JointCapture>,
    /// Each wheel's body and spin joint.
    wheels: Vec<(u32, u32)>,
}

#[derive(Serialize, Deserialize)]
struct PartCapture {
    attached: bool,
    /// Health, 0 to 1.
    health: f32,
    body: u32,
    joint: Option<u32>,
}

#[derive(Serialize, Deserialize)]
struct JointCapture {
    joint: u32,
    a: u32,
    b: u32,
    alive: bool,
}

/// What [`load_world`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LoadedWorld {
    /// The tick the world is at.
    pub tick: u32,
    /// Every vehicle there is, by the server's id.
    pub vehicles: Vec<(NetId, Entity)>,
}

fn bincode_cfg() -> impl bincode::config::Config {
    bincode::config::standard()
}

fn capture_vehicle(world: &World, id: NetId, v: &VehicleEntry) -> VehicleCapture {
    let a = &v.assembly;
    VehicleCapture {
        id: id.0,
        def_id: a.id.clone(),
        slot: world.get::<DriverInput>(v.entity).map(|d| d.0),
        team: world.get::<Team>(v.entity).map(|t| t.0),
        root: a.root.0,
        parts: a
            .parts
            .iter()
            .map(|p| PartCapture {
                attached: p.attached,
                health: if p.max_health > 0.0 {
                    p.health / p.max_health
                } else {
                    0.0
                },
                body: p.body.0,
                joint: p.joint.map(|j| j.0),
            })
            .collect(),
        joints: a
            .joints
            .iter()
            .map(|j| JointCapture {
                joint: j.joint.0,
                a: j.a.0,
                b: j.b.0,
                alive: j.alive,
            })
            .collect(),
        wheels: a.wheels.iter().map(|w| (w.body.0, w.joint.0)).collect(),
    }
}

/// Captures `world` for a client joining a match under way. Vehicles go by
/// their [`NetIds`] ids, or by their order in a world that has none.
pub fn capture_world(world: &World) -> Vec<u8> {
    let ids = world.get_resource::<NetIds>();
    let vehicles = world.get_resource::<Vehicles>();
    let terrain = world.get_resource::<Terrain>();
    let c = WorldCapture {
        tick: world.get_resource::<Tick>().map_or(0, |t| t.0),
        physics: world
            .get_resource::<Physics>()
            .map(|p| p.world.snapshot())
            .unwrap_or_default(),
        vehicles: vehicles
            .into_iter()
            .flat_map(|vs| vs.0.iter().enumerate())
            .filter_map(|(i, v)| {
                let id = match ids {
                    Some(ids) => ids.id(v.entity)?,
                    None => NetId(i as u32),
                };
                Some(capture_vehicle(world, id, v))
            })
            .collect(),
        focus: terrain
            .map(|t| t.focus.iter().map(|(b, w)| (b.0, *w)).collect())
            .unwrap_or_default(),
        terrain_edits: terrain.map(|t| t.log.clone()).unwrap_or_default(),
        terrain_colliders: terrain.map(|t| t.colliders.save()),
    };
    bincode::serde::encode_to_vec(&c, bincode_cfg()).expect("a world capture serialises")
}

/// Loads a [`capture_world`] into a client's world, built from the same
/// scene. See the module docs.
pub fn load_world(world: &mut World, bytes: &[u8]) -> Result<LoadedWorld, String> {
    let (c, _): (WorldCapture, usize) =
        bincode::serde::decode_from_slice(bytes, bincode_cfg()).map_err(|e| e.to_string())?;
    let scenery = scenery(world);
    let entities = take_vehicles(world, &c.vehicles)?;
    // Parts first, so that each vehicle's structure is the server's.
    for (e, v) in entities.iter().zip(&c.vehicles) {
        for (i, p) in v.parts.iter().enumerate() {
            crate::damage::set_part_state(world, *e, i, p.health, p.attached);
        }
    }
    if let Some(mut t) = world.get_resource_mut::<Terrain>() {
        for (_, e) in &c.terrain_edits {
            t.pending.push(*e);
        }
    }
    if let Some(mut p) = world.get_resource_mut::<Physics>() {
        p.world.restore(&c.physics);
    }
    crate::rewind::restore_colliders(world, c.terrain_colliders.as_ref());
    for (e, v) in entities.iter().zip(&c.vehicles) {
        point_at_bodies(world, *e, v);
    }
    settle_bodies(world, &scenery);
    if let Some(mut t) = world.get_resource_mut::<Terrain>() {
        t.focus = c.focus.iter().map(|(b, w)| (BodyHandle(*b), *w)).collect();
    }
    if let Some(mut held) = world.get_resource_mut::<crate::terrain::Held>() {
        held.bodies.clear();
    }
    world.insert_resource(Tick(c.tick));
    let ids = c.vehicles.iter().map(|v| NetId(v.id));
    Ok(LoadedWorld {
        tick: c.tick,
        vehicles: ids.zip(entities).collect(),
    })
}

/// The bodies of the scene's loose things that are not vehicles: they have
/// the same handles on the server.
fn scenery(world: &World) -> BTreeSet<BodyHandle> {
    let Some(p) = world.get_resource::<Physics>() else {
        return BTreeSet::new();
    };
    let vehicles: BTreeSet<BodyHandle> = world
        .get_resource::<Vehicles>()
        .into_iter()
        .flat_map(|vs| &vs.0)
        .flat_map(|v| v.assembly.parts.iter().map(|p| p.body))
        .collect();
    let mut dynamic = p.world.dynamic_bodies();
    dynamic.retain(|b| !vehicles.contains(b));
    dynamic.into_iter().collect()
}

/// Makes the vehicles those of the capture, in its order: the scene's own
/// that are still there, and fresh ones for respawns. Which entity is which
/// scene vehicle comes from this world's [`NetIds`], numbered as the
/// server's were at the start.
fn take_vehicles(world: &mut World, want: &[VehicleCapture]) -> Result<Vec<Entity>, String> {
    if !world.contains_resource::<NetIds>() {
        NetIds::update(world);
    }
    let here: Vec<Entity> = world
        .get_resource::<Vehicles>()
        .map(|vs| vs.0.iter().map(|v| v.entity).collect())
        .unwrap_or_default();
    let known: BTreeMap<u32, Entity> = world
        .resource::<NetIds>()
        .iter()
        .filter(|(_, e, _)| here.contains(e))
        .map(|(id, e, _)| (id.0, e))
        .collect();
    let keep: BTreeSet<Entity> = want
        .iter()
        .filter_map(|v| known.get(&v.id).copied())
        .collect();
    for e in here {
        if !keep.contains(&e) {
            crate::vehicle::despawn_vehicle(world, e);
        }
    }
    let mut out = Vec::with_capacity(want.len());
    for v in want {
        let e = match known.get(&v.id) {
            Some(e) => *e,
            None => {
                let def = crate::activity::respawn_vehicle(world)
                    .filter(|d| d.id == v.def_id)
                    .ok_or_else(|| format!("vehicle {} is an unknown {}", v.id, v.def_id))?;
                let lib = crate::garage::library();
                // Its place comes with its bodies.
                crate::vehicle::spawn_vehicle_in(world, &def, lib, Isometry::IDENTITY)
                    .map_err(|e| e.to_string())?
            }
        };
        crate::activity::seat(world, e, v.slot, v.team.map(Team));
        out.push(e);
    }
    if let Some(mut vs) = world.get_resource_mut::<Vehicles>() {
        vs.0.sort_by_key(|v| out.iter().position(|e| *e == v.entity));
        for (v, c) in vs.0.iter().zip(want) {
            let a = &v.assembly;
            let same = a.parts.len() == c.parts.len()
                && a.joints.len() == c.joints.len()
                && a.wheels.len() == c.wheels.len();
            if !same {
                return Err(format!("vehicle {} ({}) is built otherwise", c.id, a.id));
            }
        }
    }
    Ok(out)
}

/// Points the vehicle `e` and its part entities at their bodies in the
/// server's physics world.
fn point_at_bodies(world: &mut World, e: Entity, c: &VehicleCapture) {
    let Some(mut vs) = world.get_resource_mut::<Vehicles>() else {
        return;
    };
    let Some(v) = vs.0.iter_mut().find(|v| v.entity == e) else {
        return;
    };
    let a = &mut v.assembly;
    a.root = BodyHandle(c.root);
    for (p, c) in a.parts.iter_mut().zip(&c.parts) {
        p.body = BodyHandle(c.body);
        p.joint = c.joint.map(JointHandle);
        p.attached = c.attached;
    }
    for (j, c) in a.joints.iter_mut().zip(&c.joints) {
        j.joint = JointHandle(c.joint);
        (j.a, j.b) = (BodyHandle(c.a), BodyHandle(c.b));
        (j.desc.a, j.desc.b) = (j.a, j.b);
        j.alive = c.alive;
    }
    for (w, (body, joint)) in a.wheels.iter_mut().zip(&c.wheels) {
        w.body = BodyHandle(*body);
        w.joint = JointHandle(*joint);
    }
    let parts: Vec<(Entity, BodyHandle)> = v
        .parts
        .iter()
        .copied()
        .zip(a.parts.iter().map(|p| p.body))
        .collect();
    for (pe, b) in parts {
        if let Some(mut sb) = world.get_mut::<SimBody>(pe) {
            sb.0 = b;
        }
    }
}

/// Entities whose body is gone on the server go here too (debris cleared
/// away), and so do bodies this world has no entity for: soil clumps, which
/// it throws again as it replays the edits, and salvage, which it does not
/// simulate.
fn settle_bodies(world: &mut World, scenery: &BTreeSet<BodyHandle>) {
    let attached: BTreeSet<Entity> = world
        .get_resource::<Vehicles>()
        .into_iter()
        .flat_map(|vs| &vs.0)
        .flat_map(|v| v.parts.iter().zip(&v.assembly.parts))
        .filter(|(_, p)| p.attached)
        .map(|(e, _)| *e)
        .collect();
    let bodies: Vec<(Entity, BodyHandle)> = world
        .query::<(Entity, &SimBody)>()
        .iter(world)
        .map(|(e, b)| (e, b.0))
        .collect();
    let Some(mut p) = world.get_resource_mut::<Physics>() else {
        return;
    };
    let owned: BTreeSet<BodyHandle> = bodies.iter().map(|(_, b)| *b).collect();
    for b in p.world.dynamic_bodies() {
        if !owned.contains(&b) && !scenery.contains(&b) {
            p.world.remove_body(b);
        }
    }
    let gone: Vec<Entity> = bodies
        .into_iter()
        .filter(|(e, b)| !p.world.body_exists(*b) && !attached.contains(e))
        .map(|(e, _)| e)
        .collect();
    for e in gone {
        world.despawn(e);
    }
}
