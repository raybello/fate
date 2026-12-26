//! ECS glue for assembled vehicles (FATE-22): one entity per vehicle and one
//! per part, plus breakage handling.
//!
//! [`spawn_vehicle`] assembles a [`VehicleDef`] into the [`Physics`] world and
//! spawns:
//!
//! - a vehicle entity with [`Vehicle`];
//! - an entity per part with [`PartOf`], [`PartHealth`], [`PartSlot`] and the
//!   [`physics::track`] components (`SimBody`, `BodyShapes`, `Transform`).
//!
//! When a breakable joint breaks, [`detach_broken_parts`] turns the part into
//! debris (spec 06b §10) and repoints its entity at the debris body.

use bevy_ecs::prelude::*;
use fate_core::App;
use fate_sim::vehicle::{self, PartLibrary, VehicleAssembly, VehicleDef, VehicleError};
use fate_sim::{BodyKind, Isometry, PhysicsEvent};

use crate::physics::{self, BodyShapes, Physics, PhysicsStep, SimBody};

/// A vehicle entity. Its assembly lives in [`Vehicles`].
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct Vehicle {
    /// Vehicle definition id.
    pub id: String,
}

/// The vehicle a part entity belongs to (cleared when it breaks off).
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct PartOf(pub Entity);

/// A part's hit points.
#[derive(Component, Copy, Clone, Debug, PartialEq)]
pub struct PartHealth {
    /// Current health.
    pub current: f32,
    /// Maximum health.
    pub max: f32,
}

/// Which part of the assembly an entity is: index into
/// [`VehicleAssembly::parts`] and the part id.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct PartSlot {
    /// Index into the assembly's parts.
    pub index: usize,
    /// Part id.
    pub part_id: String,
}

/// A part entity that broke off.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct DebrisOf(pub Entity);

/// Every assembled vehicle, with the entity of each part.
#[derive(Resource, Default)]
pub struct Vehicles(pub Vec<VehicleEntry>);

/// One vehicle in [`Vehicles`].
pub struct VehicleEntry {
    /// The vehicle entity.
    pub entity: Entity,
    /// Its assembly.
    pub assembly: VehicleAssembly,
    /// The entity of each part, same order as the assembly.
    pub parts: Vec<Entity>,
}

/// Assembles `def` at `at` into the app's physics world and spawns its entities.
pub fn spawn_vehicle(
    app: &mut App,
    def: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<Entity, VehicleError> {
    let assembly = {
        let mut p = app.world.resource_mut::<Physics>();
        vehicle::assemble(&mut p.world, def, lib, at)?
    };
    let v = app.world.spawn(Vehicle { id: def.id.clone() }).id();
    let mut parts = Vec::with_capacity(assembly.parts.len());
    for (i, part) in assembly.parts.iter().enumerate() {
        let e = physics::track(app, part.body, BodyKind::Dynamic, part.shapes.clone());
        app.world.entity_mut(e).insert((
            PartOf(v),
            PartHealth {
                current: part.health,
                max: part.max_health,
            },
            PartSlot {
                index: i,
                part_id: part.part_id.clone(),
            },
        ));
        parts.push(e);
    }
    app.world.init_resource::<Vehicles>();
    app.world.resource_mut::<Vehicles>().0.push(VehicleEntry {
        entity: v,
        assembly,
        parts,
    });
    Ok(v)
}

/// After the physics step: every part whose joint broke becomes debris.
pub fn detach_broken_parts(
    mut commands: Commands,
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    mut q: Query<(&mut SimBody, &mut BodyShapes)>,
) {
    let Some(mut vehicles) = vehicles else {
        return;
    };
    let broken: Vec<_> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::JointBroken { joint, .. } => Some(*joint),
            _ => None,
        })
        .collect();
    for joint in broken {
        for entry in vehicles.0.iter_mut() {
            let Some(idx) = entry
                .assembly
                .parts
                .iter()
                .position(|pt| pt.attached && pt.joint == Some(joint))
            else {
                continue;
            };
            let Ok(d) = vehicle::detach(&mut p.world, &mut entry.assembly, idx) else {
                continue;
            };
            for (i, body) in std::iter::once((d.part, d.body)).chain(d.carried) {
                let e = entry.parts[i];
                if let Ok((mut sb, mut shapes)) = q.get_mut(e) {
                    sb.0 = body;
                    shapes.shapes = entry.assembly.parts[i].shapes.clone();
                }
                commands
                    .entity(e)
                    .remove::<PartOf>()
                    .insert(DebrisOf(entry.entity));
            }
        }
    }
}

/// Schedules [`detach_broken_parts`] after the physics step. Call after
/// [`physics::install`].
pub fn install(app: &mut App) {
    app.world.init_resource::<Vehicles>();
    app.fixed.add_systems(
        detach_broken_parts
            .after(PhysicsStep)
            .in_set(fate_core::FixedUpdate),
    );
}
