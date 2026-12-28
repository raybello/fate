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

/// The physics step, inside `FixedUpdate`, between [`PreStep`] and
/// [`PostStep`].
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct PhysicsStep;

/// What runs before the physics step, in this order (FATE-140). A fixed-step
/// system goes in the stage it belongs to; two systems in one stage that
/// share data need an edge between them. The test
/// `the_fixed_step_has_no_ambiguous_systems` names any pair that has none, so
/// adding a system can never reorder others by accident (the single-threaded
/// executor breaks ties by insertion, which moved goldens).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PreStep {
    /// The spark flying to a host (`spark::fly`).
    Spark,
    /// The world before anyone drives: scavenge digs, doors, cargo pick-up.
    World,
    /// Mission input and possession.
    Possess,
    /// LOD tiers, then driver input (`read_driver_input`).
    Input,
    /// What overrides or adds to the input: holds and ability casts.
    Override,
    /// Scenario scripts that steer (governors, autopilots, moving rigs).
    Script,
    /// Vehicle controls, then LOD chassis forces.
    Vehicles,
    /// Machines: possessed machines first (they hand the input on), then
    /// the crane, the excavator and the pumps.
    Machines,
    /// Scenario terrain edits, then terrain collider streaming
    /// (`terrain::TerrainPre`).
    Terrain,
}

/// What runs after the physics step, in this order (FATE-140; see
/// [`PreStep`]).
#[derive(SystemSet, Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PostStep {
    /// Poses into `Transform` (`sync_transforms`).
    Sync,
    /// Terrain after the step (`terrain_post`).
    Terrain,
    /// Cargo beds and loads.
    Cargo,
    /// Impacts: boost, breakage, detached parts.
    Impacts,
    /// Breakable props.
    Props,
    /// Scavenging results (`scavenge::ScavengePost`).
    Scavenge,
    /// Crafting deliveries and stats.
    Meta,
    /// Weapons (`weapons::WeaponsStep`), then ability meters.
    Weapons,
    /// The Hollow (`ai::HollowStep`).
    Hollow,
    /// The mission's post-step (`mission::MissionSet`), which sees this
    /// tick's Hollow results.
    Mission,
    /// LOD frames following their chassis, and sound.
    Follow,
    /// Scenario probes and recorders, which only read.
    Observe,
}

/// Orders the fixed step's stages: [`PreStep`], [`PhysicsStep`], [`PostStep`].
pub fn configure_order(app: &mut App) {
    use PostStep as Post;
    use PreStep as Pre;
    app.fixed.configure_sets(
        (
            (
                Pre::Spark,
                Pre::World,
                Pre::Possess,
                Pre::Input,
                Pre::Override,
                Pre::Script,
                Pre::Vehicles,
                Pre::Machines,
                Pre::Terrain,
            )
                .chain(),
            PhysicsStep,
            (
                Post::Sync,
                Post::Terrain,
                Post::Cargo,
                Post::Impacts,
                Post::Props,
                Post::Scavenge,
                Post::Meta,
                Post::Weapons,
                Post::Hollow,
                Post::Mission,
                Post::Follow,
                Post::Observe,
            )
                .chain(),
        )
            .chain()
            .in_set(FixedUpdate),
    );
}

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
    configure_order(app);
    app.fixed.add_systems(
        (
            physics_step.in_set(PhysicsStep),
            sync_transforms.in_set(PostStep::Sync),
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
