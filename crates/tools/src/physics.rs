//! Minimal ECS glue between `fate_core::App` and `fate_sim` for the headless
//! runner. The real `sim::ecs` layer (FATE-22) will replace it.

use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate};
use fate_sim::{PhysicsEvent, PhysicsWorld, RapierWorld, StepConfig};

/// The physics world plus its step settings, as an ECS resource.
#[derive(Resource)]
pub struct Physics {
    /// The engine world.
    pub world: RapierWorld,
    /// 60 Hz, 4 substeps, standard gravity.
    pub cfg: StepConfig,
    /// Events from the last step.
    pub events: Vec<PhysicsEvent>,
}

/// The physics step, inside `FixedUpdate`. Game systems that drive physics
/// (motors, forces) run `.before(PhysicsStep)`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PhysicsStep;

fn physics_step(mut p: ResMut<Physics>) {
    let Physics { world, cfg, events } = &mut *p;
    events.clear();
    world.step(cfg, events);
}

/// Inserts a fresh physics world and schedules its step.
pub fn install(app: &mut App) {
    app.world.insert_resource(Physics {
        world: RapierWorld::new(),
        cfg: StepConfig::default(),
        events: Vec::new(),
    });
    app.fixed
        .add_systems(physics_step.in_set(PhysicsStep).in_set(FixedUpdate));
}

/// The state hash of the physics world in `app`, or 0 if there is none.
pub fn state_hash(app: &App) -> u64 {
    app.world
        .get_resource::<Physics>()
        .map_or(0, |p| p.world.state_hash())
}
