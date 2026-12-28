//! Scenario registry, shared by `fate-sim-run` and the clients.
//!
//! A scenario builds a world into an [`App`] and scripts its inputs. Scenario
//! code must stay bit-deterministic across platforms: draw randomness only
//! from `fate_core::rng`, and avoid transcendental functions (`sin`, `cos`,
//! `sqrt` of computed values), whose results can differ between libms. Use
//! exact constants for rotations instead.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedPreUpdate, InputFrame, Tick};

mod assembly;
mod box_rig;
mod camp;
mod cargo_tests;
mod craft_fit;
mod crane;
mod dig_drive;
mod drop;
mod excavator;
mod first_host;
mod fleet30;
mod fleet_show;
mod garage_pad;
mod hollow;
mod loaner_show;
mod longdrive;
mod pickup;
mod pickup_tests;
mod possess;
mod props_show;
mod rig_tests;
mod scavenge;
mod vehicles30;
mod weapons;

pub use assembly::{AssemblyProbe, SETTLE_TICK, SmokePickupArt, TestAssembly};
pub use box_rig::BoxRigTest;
pub use camp::Camp;
pub use cargo_tests::{CargoProbe, CargoTest, CargoTestKind, load_plan, offroad_height};
pub use craft_fit::{CraftFit, CraftProbe, WHEELS, starting_inventory, street_pickup};
pub use crane::{CRANE, CraneProbe, TestCrane, build_crane};
pub use dig_drive::{DigDrive, DigProbe};
pub use drop::SmokeDrop;
pub use excavator::{
    EXCAVATOR_CHANNEL, EXCAVATOR_CHANNEL_DEPTH, EXCAVATOR_CHANNEL_DONE, EXCAVATOR_GROUND,
    ExcavatorProbe, ExcavatorTest, ExcavatorTestKind,
};
pub use first_host::{AUTOPLAY_TICKS, Autopilot, AutopilotSlot, FirstHost, M1Autoplay};
pub use fleet_show::{FLEET_SHOW, FleetShow, RigShow};
pub use fleet30::{BenchFleet30, FLEET30};
pub use garage_pad::{BAY_AT, GaragePad, SHELF_AT};
pub use hollow::{
    CHASE_AT, HollowProbe, HollowTest, HollowTestKind, NEST_AT, RESPAWN_NEST_AT, RESPAWN_S,
    STRIKE_TICK,
};
pub use loaner_show::{LOANER_SHOW_X, LoanerShow};
pub use longdrive::{LongDrive, LongDriveCar, LongDriveProbe};
pub use pickup::SmokePickup1;
pub use pickup_tests::{
    BRAKE_TICK, COURSE_END, HUMP, HUMP_AT, KERB, KMH_80, KMH_100, MUD_HILL_TOP, PICKUP, POTHOLE,
    POTHOLES, PickupProbe, PickupTest, PickupTestKind, SpeedGovernor, TURN_SPEED, WALL_AT,
    WASHBOARD, WheelSample, course_height, fixed_box,
};
pub use possess::{FORKLIFT_AT, PossessProbe, TestPossess, TestPossessForklift};
pub use props_show::{PROP_AT, PropsShow};
pub use rig_tests::{
    RIG_BRAKE, RIG_BRAKE_AT, RIG_CURVE_STEER, RIG_SPEED, RIG_STOP_SPEED, RIG_WALL_AT, RigProbe,
    RigTest, RigTestKind,
};
pub use scavenge::{ScavengeProbe, TestScavenge, WRECK_AT};
pub use vehicles30::BenchVehicles30;
pub use weapons::{FIRE_FROM, MG_PART, MgProbe, TARGET_AT, TestWeaponsMg, armed_pickup};

/// A runnable scenario.
pub trait Scenario: Send + Sync {
    /// Stable id, for example `smoke.drop`. Recorded in replays.
    fn id(&self) -> &'static str;
    /// One line for `--list`.
    fn description(&self) -> &'static str;
    /// Ticks run when `--ticks` is not given.
    fn default_ticks(&self) -> u32;
    /// Players per input frame.
    fn players(&self) -> u8 {
        1
    }
    /// Builds the world for `seed` into `app`.
    fn build(&mut self, app: &mut App, seed: u64);
    /// Scripted inputs for `tick`, one per player. Only used when not
    /// playing back a replay.
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame>;
}

type Factory = fn() -> Box<dyn Scenario>;

/// Every registered scenario: id, description and factory.
pub fn registry() -> Vec<(&'static str, &'static str, Factory)> {
    let all: [Factory; 65] = [
        || Box::new(SmokeDrop),
        || Box::new(SmokePickup1::default()),
        || Box::new(BenchVehicles30::default()),
        || Box::new(BenchFleet30),
        || Box::new(FleetShow(0)),
        || Box::new(FleetShow(1)),
        || Box::new(FleetShow(2)),
        || Box::new(FleetShow(3)),
        || Box::new(FleetShow(4)),
        || Box::new(FleetShow(5)),
        || Box::new(FleetShow(6)),
        || Box::new(FleetShow(7)),
        || Box::new(FleetShow(8)),
        || Box::new(FleetShow(9)),
        || Box::new(RigShow),
        || Box::new(PropsShow),
        || Box::new(BoxRigTest(RigTestKind::Crash)),
        || Box::new(BoxRigTest(RigTestKind::Brake)),
        || Box::new(RigTest(RigTestKind::Crash)),
        || Box::new(RigTest(RigTestKind::Brake)),
        || Box::new(RigTest(RigTestKind::Jackknife)),
        || Box::new(LongDrive::default()),
        || Box::new(TestAssembly),
        || Box::new(SmokePickupArt),
        || Box::new(PickupTest(PickupTestKind::Straight)),
        || Box::new(PickupTest(PickupTestKind::Slalom)),
        || Box::new(PickupTest(PickupTestKind::Jump)),
        || Box::new(PickupTest(PickupTestKind::Crash)),
        || Box::new(PickupTest(PickupTestKind::Drop30)),
        || Box::new(DigDrive),
        || Box::new(ExcavatorTest::new(ExcavatorTestKind::Dig)),
        || Box::new(ExcavatorTest::new(ExcavatorTestKind::Swing)),
        || Box::new(PickupTest(PickupTestKind::Skidpad)),
        || Box::new(PickupTest(PickupTestKind::Braking)),
        || Box::new(PickupTest(PickupTestKind::MudHillMud)),
        || Box::new(PickupTest(PickupTestKind::MudHillStreet)),
        || Box::new(PickupTest(PickupTestKind::Parked)),
        || Box::new(PickupTest(PickupTestKind::Accel)),
        || Box::new(PickupTest(PickupTestKind::TurnCircle)),
        || Box::new(PickupTest(PickupTestKind::Bumps30)),
        || Box::new(PickupTest(PickupTestKind::Bumps60)),
        || Box::new(PickupTest(PickupTestKind::Bumps90)),
        || Box::new(CargoTest(CargoTestKind::Offroad)),
        || Box::new(CargoTest(CargoTestKind::Brake)),
        || Box::new(CargoTest(CargoTestKind::Turn)),
        || Box::new(CargoTest(CargoTestKind::Bump)),
        || Box::new(CargoTest(CargoTestKind::Tilt)),
        || Box::new(CargoTest(CargoTestKind::Stow)),
        || Box::new(TestScavenge),
        || Box::new(CraftFit),
        || Box::new(TestPossess),
        || Box::new(TestPossessForklift),
        || Box::new(FirstHost::default()),
        || Box::new(M1Autoplay::default()),
        || Box::new(TestCrane),
        || Box::new(LoanerShow),
        || Box::new(GaragePad(false)),
        || Box::new(GaragePad(true)),
        || Box::new(Camp::default()),
        || Box::new(HollowTest(HollowTestKind::Chase50)),
        || Box::new(HollowTest(HollowTestKind::Chase90)),
        || Box::new(HollowTest(HollowTestKind::Nest)),
        || Box::new(HollowTest(HollowTestKind::Respawn)),
        || Box::new(HollowTest(HollowTestKind::Bench24)),
        || Box::new(TestWeaponsMg),
    ];
    all.iter()
        .map(|f| {
            let s = f();
            (s.id(), s.description(), *f)
        })
        .collect()
}

/// A new scenario by id.
pub fn make(id: &str) -> Option<Box<dyn Scenario>> {
    registry()
        .into_iter()
        .find(|(sid, _, _)| *sid == id)
        .map(|(_, _, f)| f())
}

/// The scenario whose script drives a live app (see [`run_scripted`]).
#[derive(Resource)]
pub struct Script(pub Box<dyn Scenario>);

fn scripted_inputs(tick: Res<Tick>, mut script: ResMut<Script>, mut inputs: ResMut<CurrentInputs>) {
    inputs.0 = script.0.inputs(*tick);
}

/// Builds `scenario` into `app` and feeds its scripted inputs every tick from
/// `FixedPreUpdate`, for clients that step through [`App::run_frame`]. The
/// headless runner sets [`CurrentInputs`] itself and does not use this.
pub fn run_scripted(app: &mut App, mut scenario: Box<dyn Scenario>, seed: u64) {
    scenario.build(app, seed);
    app.world.init_resource::<CurrentInputs>();
    app.world.insert_resource(Script(scenario));
    app.fixed
        .add_systems(scripted_inputs.in_set(FixedPreUpdate));
}

/// A uniform `f32` in `[lo, hi)` from 24 random bits. Exact on every platform.
pub(crate) fn uniform(bits: u64, lo: f32, hi: f32) -> f32 {
    let unit = (bits >> 40) as f32 / (1u32 << 24) as f32;
    lo + (hi - lo) * unit
}
