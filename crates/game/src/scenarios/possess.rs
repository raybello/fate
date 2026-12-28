//! Possession scenarios (FATE-36, spec 06b §16).
//!
//! **`test.possess`**: the player's pickup at the origin, an abandoned one
//! 9.4 m ahead and to the right. Hold Possess from tick 30; at tick 90 the
//! alien jumps, then drives the new pickup 50 m and more while the old one
//! stays parked.
//!
//! **`test.possess.forklift`**: the forklift waits 6 m behind the parked
//! pickup with a crate on its forks.
//!
//! | Ticks | Input |
//! | --- | --- |
//! | 30–94 | hold Possess (the forklift is the only target) |
//! | 100–273 | Lift: forks up to 1.5 m |
//! | 280–401 | drive 2 m forward: the crate is over the bed |
//! | 410–499 | Lower: the crate settles on the bed floor |
//! | 510–629 | reverse out |
//! | 700–764 | hold Possess: back to the pickup (starts the 30 s cooldown) |
//! | 900–964 | hold Possess on the forklift: refused, cooling down |
//! | 2600–2664 | hold Possess on the forklift: allowed again |

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};

use super::pickup_tests::fixed_box;
use super::{PICKUP, Scenario};
use crate::content;
use crate::physics::{self, Physics};
use crate::possess::{
    self, BUTTON_POSSESS, BUTTON_VERB_A, BUTTON_VERB_B, PossessionEvent, PossessionEvents,
};
use crate::vehicle::{self, BUTTON_HANDBRAKE, DriverInput, Vehicles};

/// What a possession run recorded.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct PossessProbe {
    /// Every possession event, with its tick.
    pub events: Vec<(u32, PossessionEvent)>,
    /// Frame positions of the first and second pickup, each tick.
    pub frames: Vec<[Vec3; 2]>,
    /// The crate's position each tick (forklift scene).
    pub crate_pos: Vec<Vec3>,
    /// The crate's speed each tick.
    pub crate_speed: Vec<f32>,
}

#[derive(Resource)]
struct Bodies {
    frames: Vec<BodyHandle>,
    crate_body: Option<BodyHandle>,
}

fn probe(
    tick: Res<Tick>,
    ev: Res<PossessionEvents>,
    b: Res<Bodies>,
    p: Res<Physics>,
    mut probe: ResMut<PossessProbe>,
) {
    for e in &ev.events {
        probe.events.push((tick.0, e.clone()));
    }
    let f = |i: usize| {
        b.frames
            .get(i)
            .map_or(Vec3::ZERO, |h| p.world.body_state(*h).pos)
    };
    probe.frames.push([f(0), f(1)]);
    if let Some(c) = b.crate_body {
        let s = p.world.body_state(c);
        probe.crate_pos.push(s.pos);
        probe.crate_speed.push(s.lin_vel.length());
    }
}

fn ground(app: &mut App) {
    let _ = fixed_box(
        app,
        Vec3::new(60.0, 0.5, 130.0),
        Vec3::new(0.0, -0.5, -100.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
}

fn pickup_at(app: &mut App, pos: Vec3) -> (Entity, BodyHandle) {
    let def = content::vehicle(PICKUP).expect("embedded vehicle");
    let e = vehicle::spawn_vehicle(app, &def, crate::garage::library(), Isometry::from_pos(pos))
        .expect("assemble the pickup");
    let root = app
        .world
        .resource::<Vehicles>()
        .0
        .iter()
        .find(|v| v.entity == e)
        .map(|v| v.assembly.root)
        .expect("spawned");
    possess::make_possessable_vehicle(app, e);
    (e, root)
}

fn finish(app: &mut App, frames: Vec<BodyHandle>, crate_body: Option<BodyHandle>) {
    app.world.insert_resource(Bodies { frames, crate_body });
    app.world.init_resource::<PossessProbe>();
    app.world.init_resource::<CurrentInputs>();
    app.world.resource_mut::<PossessionEvents>().keep = false;
    app.fixed
        .add_systems(probe.in_set(crate::physics::PostStep::Observe).in_set(FixedUpdate));
}

fn frame(buttons: u32, throttle: f32) -> InputFrame {
    InputFrame {
        throttle: InputFrame::axis(throttle),
        brake: if throttle == 0.0 { 255 } else { 0 },
        buttons: buttons | if throttle == 0.0 { BUTTON_HANDBRAKE } else { 0 },
        ..Default::default()
    }
}

/// `test.possess`.
#[derive(Default)]
pub struct TestPossess;

impl Scenario for TestPossess {
    fn id(&self) -> &'static str {
        "test.possess"
    }
    fn models(&self) -> Option<super::SceneModels> {
        Some(super::SceneModels {
            vehicles: vec![PICKUP],
            ..Default::default()
        })
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
    fn description(&self) -> &'static str {
        "possess an abandoned pickup, drive it 50 m; the old one stays parked (FATE-36)"
    }
    fn default_ticks(&self) -> u32 {
        1200
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        ground(app);
        let (home, a) = pickup_at(app, Vec3::new(0.0, 0.02, 0.0));
        app.world.entity_mut(home).insert(DriverInput(0));
        let (_, b) = pickup_at(app, Vec3::new(5.0, 0.02, -8.0));
        possess::install(app, home);
        // A playtest scene: damage on, and a wreck respawns at the start (FATE-31).
        crate::damage::install(app);
        let id = app
            .world
            .get::<crate::vehicle::Vehicle>(home)
            .map(|v| v.id.clone())
            .unwrap_or_default();
        app.world.insert_resource(crate::damage::WreckRespawn {
            camp: fate_sim::Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
            vehicle: id,
            mode: crate::damage::WreckMode::Free,
        });
        finish(app, vec![a, b], None);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        vec![match t {
            30..95 => frame(BUTTON_POSSESS, 0.0),
            120..1200 => frame(0, 0.5),
            _ => frame(0, 0.0),
        }]
    }
}

/// `test.possess.forklift`.
#[derive(Default)]
pub struct TestPossessForklift;

/// Where the forklift starts (on the ground, facing −Z).
pub const FORKLIFT_AT: Vec3 = Vec3::new(0.0, 0.0, 6.0);

impl Scenario for TestPossessForklift {
    fn id(&self) -> &'static str {
        "test.possess.forklift"
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
    fn description(&self) -> &'static str {
        "possess the forklift, lift a crate onto the pickup's bed, and hit the cooldown (FATE-36)"
    }
    fn default_ticks(&self) -> u32 {
        2700
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        ground(app);
        let (home, a) = pickup_at(app, Vec3::new(0.0, 0.02, 0.0));
        app.world.entity_mut(home).insert(DriverInput(0));
        possess::install(app, home);
        let _ = possess::spawn_forklift(app, FORKLIFT_AT, 0.0);
        let fork_top = possess::forklift::FORK_RANGE.0 + possess::forklift::FORK_HALF[1];
        let (crate_body, _) = possess::spawn_crate(
            app,
            FORKLIFT_AT + Vec3::new(0.0, fork_top + 0.305, -possess::forklift::FORK_AHEAD),
            Vec3::splat(0.3),
            40.0,
        );
        finish(app, vec![a], Some(crate_body));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        vec![match t {
            30..95 | 700..765 | 900..965 | 2600..2665 => frame(BUTTON_POSSESS, 0.0),
            100..274 => frame(BUTTON_VERB_A, 0.0),
            280..402 => frame(0, 0.4),
            410..500 => frame(BUTTON_VERB_B, 0.0),
            510..630 => frame(0, -0.4),
            _ => frame(0, 0.0),
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(TestPossess),
        || Box::new(TestPossessForklift),
    ]
}
