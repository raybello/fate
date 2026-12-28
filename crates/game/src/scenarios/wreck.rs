//! `test.wreck.wall` (FATE-46, spec 07a §5): a garage pickup hits a wall at
//! 120 km/h, again and again, until it is wrecked for good.
//!
//! | Tick | Step |
//! | --- | --- |
//! | 0, then every 3 s until it is wrecked | the pickup is set 40 m from the wall at 120 km/h, full throttle |
//! | the wreck | the garage records it with each part's damage; the player gets the scrap loaner 5 s later |
//!
//! Wrecks are [`WreckMode::Permanent`] here. The pickup is a garage vehicle
//! (a stock grant), so `crates/game/tests/wrecks.rs` can break it down and
//! save and load the garage afterwards. [`WreckProbe`] records the laps,
//! the wreck and the loaner.

use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::damage::{self, WreckCause, WreckEvent, WreckMode, WreckRespawn};
use crate::garage::{self, Garage, GarageId, Selected};
use crate::items::Inventory;
use crate::physics::{self, Physics};
use crate::vehicle::{self, DriverInput, Vehicles};

/// The vehicle file.
pub const WRECK_VEHICLE: &str = "vehicle.pickup_4x4_art";
/// Its garage name.
pub const WRECK_NAME: &str = "Old Faithful";
/// Speed at each lap's start, m/s (120 km/h).
pub const WALL_SPEED: f32 = 120.0 / 3.6;
/// Where the wall's face is, z (the pickup drives towards −z).
pub const WALL_Z: f32 = -60.0;
/// A lap every this many ticks (3 s).
pub const LAP_TICKS: u32 = 180;
/// Laps before the scenario gives up.
pub const MAX_LAPS: u32 = 40;

/// What the run measured.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct WreckProbe {
    /// Laps started.
    pub laps: u32,
    /// The wreck: tick and cause.
    pub wrecked: Option<(u32, WreckCause)>,
    /// The wreck's part damage, by anchor.
    pub part_damage: Vec<(String, u16)>,
    /// The pickup's speed 2 s after the wreck with the throttle held, m/s
    /// (it can't be driven).
    pub speed_after: Option<f32>,
    /// The loaner's entity, once given.
    pub loaner: Option<Entity>,
}

/// Puts vehicle 0 back at the lap start: each attached part at its
/// vehicle-space pose from `start`, moving at [`WALL_SPEED`] towards −z.
fn place_for_lap(world: &mut World) {
    let start = Isometry::from_pos(Vec3::new(0.0, 0.6, WALL_Z + 40.0));
    let bodies: Vec<(fate_sim::BodyHandle, Isometry)> = {
        let vs = world.resource::<Vehicles>();
        let Some(e) = vs.0.first() else { return };
        e.assembly
            .parts
            .iter()
            .filter(|p| p.attached)
            .map(|p| (p.body, p.pose_vs))
            .collect()
    };
    let mut p = world.resource_mut::<Physics>();
    for (b, vs) in bodies {
        if !p.world.body_exists(b) {
            continue;
        }
        let mut s = p.world.body_state(b);
        s.pos = start.pos + start.rot * vs.pos;
        s.rot = start.rot * vs.rot;
        s.lin_vel = Vec3::new(0.0, 0.0, -WALL_SPEED);
        s.ang_vel = Vec3::ZERO;
        p.world.set_body_state(b, &s);
    }
}

fn script(world: &mut World) {
    let t = world.resource::<Tick>().0;
    let wrecked = world.resource::<WreckProbe>().wrecked;
    if wrecked.is_none()
        && t.is_multiple_of(LAP_TICKS)
        && world.resource::<WreckProbe>().laps < MAX_LAPS
    {
        place_for_lap(world);
        world.resource_mut::<WreckProbe>().laps += 1;
    }
    if let Some((at, _)) = wrecked
        && t == at + 120
    {
        let speed = world.resource::<Vehicles>().0.first().map(|e| {
            world
                .resource::<Physics>()
                .world
                .body_state(e.assembly.root)
                .lin_vel
                .length()
        });
        world.resource_mut::<WreckProbe>().speed_after = speed;
    }
}

fn probe(
    mut events: MessageReader<WreckEvent>,
    loaners: Query<Entity, (With<DriverInput>, With<garage::Finish>)>,
    mut out: ResMut<WreckProbe>,
) {
    for ev in events.read() {
        if out.wrecked.is_none() {
            out.wrecked = Some((ev.tick, ev.cause));
            out.part_damage = ev.part_damage.clone();
        }
    }
    if out.loaner.is_none() {
        out.loaner = loaners.iter().next();
    }
}

/// See the module docs.
#[derive(Default)]
pub struct TestWreckWall;

impl Scenario for TestWreckWall {
    fn id(&self) -> &'static str {
        "test.wreck.wall"
    }
    fn description(&self) -> &'static str {
        "a garage pickup hits a wall at 120 km/h until it is wrecked for good; the scrap loaner follows (FATE-46)"
    }
    fn default_ticks(&self) -> u32 {
        3600
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        damage::install(app);
        garage::roster::install(app);
        // A long flat run-up and a wall across it.
        let _ = fixed_box(
            app,
            Vec3::new(40.0, 0.5, 120.0),
            Vec3::new(0.0, -0.5, WALL_Z + 60.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let _ = fixed_box(
            app,
            Vec3::new(20.0, 3.0, 1.0),
            Vec3::new(0.0, 3.0, WALL_Z - 1.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        // The pickup is a garage vehicle.
        let rules = garage::GarageRules::builtin();
        let mut g = Garage::default();
        let mut inv = Inventory::default();
        let cx = garage::roster::Context {
            rules,
            lib: garage::library(),
            tier: 0,
        };
        let id = garage::roster::grant_stock(&mut g, &mut inv, cx, WRECK_NAME, WRECK_VEHICLE)
            .expect("grant the pickup");
        let loadout = g.get(id).expect("granted").loadout.clone();
        app.world.insert_resource(g);
        app.world.insert_resource(inv);
        let e = garage::spawn_loadout(
            &mut app.world,
            &loadout,
            Selected::Owned(id),
            Isometry::from_pos(Vec3::new(0.0, 0.6, WALL_Z + 40.0)),
        )
        .expect("spawn the pickup");
        debug_assert!(app.world.get::<GarageId>(e).is_some());
        app.world.entity_mut(e).insert(DriverInput(0));
        // Permanent wrecks: the loaner comes at the camp, off to the side.
        app.world.insert_resource(WreckRespawn {
            camp: Isometry::from_pos(Vec3::new(20.0, 0.6, 40.0)),
            vehicle: WRECK_VEHICLE.into(),
            mode: WreckMode::Permanent,
        });
        app.world.init_resource::<WreckProbe>();
        app.world.init_resource::<CurrentInputs>();
        app.fixed
            .add_systems(script.in_set(crate::physics::PreStep::Script).in_set(FixedUpdate));
        app.fixed.add_systems(
            probe
                .after(damage::DamagePost)
                .in_set(fate_core::FixedPostUpdate),
        );
    }
    fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame {
            throttle: InputFrame::axis(1.0),
            ..Default::default()
        }]
    }
}

pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![|| Box::new(TestWreckWall)]
}
