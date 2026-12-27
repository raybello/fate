//! Minimal ECS glue between `fate_core::App` and `fate_sim`, shared by the
//! headless runner and the clients. The real `sim::ecs` layer (FATE-22) will
//! replace it.
//!
//! Bodies that something should see get an entity with [`SimBody`],
//! [`BodyShapes`], [`Transform`] and [`PrevTransform`] (see [`track`]). After
//! each physics step the pose is copied into [`Transform`]; core copies the
//! previous one into [`PrevTransform`] at the start of the tick, so the
//! renderer can interpolate. None of this feeds back into the physics state,
//! so the state hash is unchanged by tracking.

use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate, PrevTransform, Transform};
use fate_sim::{
    BodyHandle, BodyKind, Isometry, PhysicsEvent, PhysicsWorld, RapierWorld, Shape, StepConfig,
};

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

/// The physics body an entity mirrors.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct SimBody(pub BodyHandle);

/// What a tracked body looks like: its collider shapes, each with its offset
/// from the body origin, plus whether it is fixed scenery. Renderers turn
/// these into meshes.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct BodyShapes {
    /// Collider shapes with their body-local offsets.
    pub shapes: Vec<(Shape, Isometry)>,
    /// The body kind, so a client can colour scenery differently.
    pub kind: BodyKind,
}

/// Debug colours (linear RGB) for a tracked body's render shapes, same order
/// as [`BodyShapes::shapes`], until art arrives: prefab pieces, the
/// forklift, mission crates. Clients without it use their default colours.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Tint(pub Vec<[f32; 3]>);

/// Copies each tracked body's pose into its [`Transform`], after the step.
/// A body removed this tick whose entity change is still a deferred command
/// (a cargo weld, FATE-32) is skipped.
fn sync_transforms(p: Res<Physics>, mut q: Query<(&SimBody, &mut Transform)>) {
    for (b, mut t) in &mut q {
        if !p.world.body_exists(b.0) {
            continue;
        }
        let s = p.world.body_state(b.0);
        t.pos = s.pos;
        t.rot = s.rot;
    }
}

/// Spawns an entity mirroring `body`, posed at its current state, with both
/// transforms equal so the first frame does not interpolate from the origin.
pub fn track(
    app: &mut App,
    body: BodyHandle,
    kind: BodyKind,
    shapes: Vec<(Shape, Isometry)>,
) -> Entity {
    track_in(&mut app.world, body, kind, shapes)
}

/// [`track`] on a bare world (exclusive systems).
pub fn track_in(
    world: &mut World,
    body: BodyHandle,
    kind: BodyKind,
    shapes: Vec<(Shape, Isometry)>,
) -> Entity {
    let s = world.resource::<Physics>().world.body_state(body);
    let t = Transform {
        pos: s.pos,
        rot: s.rot,
    };
    world
        .spawn((
            SimBody(body),
            BodyShapes { shapes, kind },
            t,
            PrevTransform(t),
        ))
        .id()
}

/// Inserts a fresh physics world and schedules its step.
pub fn install(app: &mut App) {
    app.world.insert_resource(Physics {
        world: RapierWorld::new(),
        cfg: StepConfig::default(),
        events: Vec::new(),
    });
    app.fixed.add_systems(
        (
            physics_step.in_set(PhysicsStep),
            sync_transforms.after(PhysicsStep),
        )
            .in_set(FixedUpdate),
    );
}

/// The state hash of the physics world in `app`, or 0 if there is none.
pub fn state_hash(app: &App) -> u64 {
    app.world
        .get_resource::<Physics>()
        .map_or(0, |p| p.world.state_hash())
}
