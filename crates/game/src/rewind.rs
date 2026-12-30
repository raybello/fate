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
use crate::vehicle::{ControlState, SuspensionTelemetry, Vehicles, WheelTire};

/// One vehicle's state outside physics that changes from tick to tick.
#[derive(Clone, Debug)]
struct VehicleDyn {
    entity: Entity,
    control: Option<ControlState>,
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
    self_right: crate::self_right::SelfRight,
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

/// The state of `world` now.
pub fn save(world: &World) -> RewindState {
    let physics = world
        .get_resource::<Physics>()
        .map(|p| p.world.snapshot())
        .unwrap_or_default();
    let vehicles = world
        .get_resource::<Vehicles>()
        .map(|vs| {
            vs.0.iter()
                .map(|v| VehicleDyn {
                    entity: v.entity,
                    control: world.get::<ControlState>(v.entity).copied(),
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
                    self_right: v.self_right,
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
            v.self_right = d.self_right;
        }
    }
    for d in &s.vehicles {
        if let Some(saved) = d.control
            && let Some(mut control) = world.get_mut::<ControlState>(d.entity)
        {
            *control = saved;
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
