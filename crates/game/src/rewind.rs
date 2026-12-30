//! Rewinding a simulation exactly, for client prediction (FATE-57, spec 07b
//! §4, ADR 0013): the physics world's full snapshot (bodies, joints,
//! multibody coordinates, contacts and solver caches) plus every vehicle's
//! per-tick state outside physics (tyres, drivetrain, suspension, torque).
//!
//! A [`RewindState`] taken at tick S and loaded later puts the world back at
//! S, so stepping the same inputs again gives the same state, bit for bit.
//! It only reads and writes; nothing here runs in a normal tick, and it is
//! not in the state hash.

use bevy_ecs::prelude::*;
use fate_core::{Tick, Vec3};
use fate_sim::PhysicsWorld;
use fate_sim::drivetrain::{Drivetrain, DrivetrainTelemetry};

use crate::physics::Physics;
use crate::sim_host::SimHost;
use crate::vehicle::{SuspensionTelemetry, Vehicles, WheelTire};

/// One vehicle's state outside physics that changes from tick to tick.
#[derive(Clone, Debug)]
struct VehicleDyn {
    entity: Entity,
    tires: Vec<WheelTire>,
    drivetrain: Option<Drivetrain>,
    drive_telemetry: DrivetrainTelemetry,
    wheel_torque: Vec<f32>,
    boost_left: u32,
    prev_vel: Vec3,
    susp: Vec<SuspensionTelemetry>,
    anti_roll_rate: Vec<(usize, usize, f32)>,
    ride_compression: Vec<f32>,
    steer_geometry: (f32, f32),
    lod_tier: u8,
}

/// A world's state at one tick, to go back to.
#[derive(Clone, Debug)]
pub struct RewindState {
    /// Completed ticks.
    pub tick: Tick,
    physics: Vec<u8>,
    vehicles: Vec<VehicleDyn>,
}

impl RewindState {
    /// Bytes held (the physics snapshot dominates).
    pub fn bytes(&self) -> usize {
        self.physics.len()
            + self
                .vehicles
                .iter()
                .map(|v| 64 + 48 * v.tires.len())
                .sum::<usize>()
    }
}

/// Freezes every vehicle other than `own` on a networked client (ADR 0013):
/// removes their physics joints, disables their part bodies, and marks them
/// LOD tier 3 so only `own` is simulated locally. Nearby vehicles have their
/// chassis body re-enabled while within contact range via
/// [`set_vehicle_proxy_enabled`].
pub fn freeze_remote_vehicles(world: &mut World, own: Entity) {
    let (joints, bodies): (Vec<_>, Vec<_>) = {
        let Some(mut vs) = world.get_resource_mut::<Vehicles>() else {
            return;
        };
        let mut joints = Vec::new();
        let mut bodies = Vec::new();
        for v in vs.0.iter_mut() {
            if v.entity == own {
                v.lod_tier = 0;
                continue;
            }
            v.lod_tier = 3;
            for j in &v.assembly.joints {
                if j.alive {
                    joints.push(j.joint);
                }
            }
            for pt in &v.assembly.parts {
                bodies.push(pt.body);
            }
        }
        (joints, bodies)
    };
    let Some(mut p) = world.get_resource_mut::<Physics>() else {
        return;
    };
    for j in joints {
        if p.world.joint_exists(j) {
            p.world.remove_joint(j);
        }
    }
    for b in bodies {
        if p.world.body_exists(b) {
            p.world.set_body_enabled(b, false);
        }
    }
}

/// Enables or disables a remote vehicle's chassis body as a contact stand-in
/// when it enters or leaves the own vehicle's contact radius.
pub fn set_vehicle_proxy_enabled(world: &mut World, e: Entity, enabled: bool) {
    let root = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.iter().find(|v| v.entity == e))
        .map(|v| v.assembly.root);
    let Some(root) = root else { return };
    if let Some(mut p) = world.get_resource_mut::<Physics>()
        && p.world.body_exists(root)
    {
        p.world.set_body_enabled(root, enabled);
    }
}

/// The state of `world` now.
pub fn save(world: &World) -> RewindState {
    let physics = world
        .get_resource::<Physics>()
        .map(|p| p.world.snapshot())
        .unwrap_or_default();
    let client_only = world
        .get_resource::<crate::damage::ServerAuthority>()
        .is_some();
    let vehicles = world
        .get_resource::<Vehicles>()
        .map(|vs| {
            vs.0.iter()
                .filter(|v| !client_only || v.full_sim())
                .map(|v| VehicleDyn {
                    entity: v.entity,
                    tires: v.tires.clone(),
                    drivetrain: v.drivetrain.as_ref().map(|(_, d)| d.clone()),
                    drive_telemetry: v.drive_telemetry,
                    wheel_torque: v.wheel_torque.clone(),
                    boost_left: v.boost_left,
                    prev_vel: v.prev_vel,
                    susp: v.susp.clone(),
                    anti_roll_rate: v.anti_roll_rate.clone(),
                    ride_compression: v.ride_compression.clone(),
                    steer_geometry: v.steer_geometry,
                    lod_tier: v.lod_tier,
                })
                .collect()
        })
        .unwrap_or_default();
    RewindState {
        tick: world.get_resource::<Tick>().copied().unwrap_or_default(),
        physics,
        vehicles,
    }
}

/// Puts `world` back to `s`. Vehicles spawned since keep their state;
/// those gone since are not brought back.
pub fn load(world: &mut World, s: &RewindState) {
    load_physics(world, s);
    if let Some(mut vs) = world.get_resource_mut::<Vehicles>() {
        for d in &s.vehicles {
            let Some(v) = vs.0.iter_mut().find(|v| v.entity == d.entity) else {
                continue;
            };
            v.tires.clone_from(&d.tires);
            if let (Some((_, dt)), Some(saved)) = (v.drivetrain.as_mut(), d.drivetrain.as_ref()) {
                dt.clone_from(saved);
            }
            v.drive_telemetry = d.drive_telemetry;
            v.wheel_torque.clone_from(&d.wheel_torque);
            v.boost_left = d.boost_left;
            v.prev_vel = d.prev_vel;
            v.susp.clone_from(&d.susp);
            v.anti_roll_rate.clone_from(&d.anti_roll_rate);
            v.ride_compression.clone_from(&d.ride_compression);
            v.steer_geometry = d.steer_geometry;
            v.lod_tier = d.lod_tier;
        }
    }
    world.insert_resource(s.tick);
}

fn load_physics(world: &mut World, s: &RewindState) {
    if let Some(mut p) = world.get_resource_mut::<Physics>() {
        p.world.restore(&s.physics);
    }
    world.insert_resource(s.tick);
}

impl SimHost {
    /// The state now, to [`SimHost::load_rewind`] later.
    pub fn save_rewind(&self) -> RewindState {
        save(&self.app.world)
    }

    /// Goes back to a saved state.
    pub fn load_rewind(&mut self, s: &RewindState) {
        load(&mut self.app.world, s);
    }
}

/// The world as a late joiner needs it (FATE-57): the tick, the physics
/// world, every vehicle's parts (attached, health share) in spawn order, and
/// the terrain's edit log.
#[derive(serde::Serialize, serde::Deserialize)]
struct WorldCapture {
    tick: u32,
    physics: Vec<u8>,
    parts: Vec<Vec<(bool, f32)>>,
    terrain_edits: Vec<(u32, fate_world::edit::Edit)>,
}

fn bincode_cfg() -> impl bincode::config::Config {
    bincode::config::standard()
}

/// Captures `world` for a client joining a match under way.
pub fn capture_world(world: &World) -> Vec<u8> {
    let c = WorldCapture {
        tick: world.get_resource::<Tick>().map_or(0, |t| t.0),
        physics: world
            .get_resource::<Physics>()
            .map(|p| p.world.snapshot())
            .unwrap_or_default(),
        parts: world
            .get_resource::<Vehicles>()
            .map(|vs| {
                vs.0.iter()
                    .map(|v| {
                        v.assembly
                            .parts
                            .iter()
                            .map(|p| {
                                (
                                    p.attached,
                                    if p.max_health > 0.0 {
                                        p.health / p.max_health
                                    } else {
                                        0.0
                                    },
                                )
                            })
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default(),
        terrain_edits: world
            .get_resource::<crate::terrain::Terrain>()
            .map(|t| t.log.clone())
            .unwrap_or_default(),
    };
    bincode::serde::encode_to_vec(&c, bincode_cfg()).expect("a world capture serialises")
}

/// Loads a [`capture_world`] into a client's world, built from the same
/// scene: parts first (so the vehicles' structure matches the server's),
/// then the terrain edits, then the physics world and the tick. Returns the
/// tick it is at.
pub fn load_world(world: &mut World, bytes: &[u8]) -> Result<u32, String> {
    let (c, _): (WorldCapture, usize) =
        bincode::serde::decode_from_slice(bytes, bincode_cfg()).map_err(|e| e.to_string())?;
    let vehicles: Vec<Entity> = world
        .get_resource::<Vehicles>()
        .map(|vs| vs.0.iter().map(|v| v.entity).collect())
        .unwrap_or_default();
    for (e, parts) in vehicles.iter().zip(&c.parts) {
        for (i, &(attached, health)) in parts.iter().enumerate() {
            crate::damage::set_part_state(world, *e, i, health, attached);
        }
    }
    if let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
        for (_, e) in &c.terrain_edits {
            t.pending.push(*e);
        }
    }
    if let Some(mut p) = world.get_resource_mut::<Physics>() {
        p.world.restore(&c.physics);
    }
    world.insert_resource(Tick(c.tick));
    Ok(c.tick)
}
