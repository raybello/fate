//! Conduit's abilities in play (FATE-51 part 2). Each drives the art pickup
//! with a Conduit alien; [`AbilityProbe`] records what `tests/abilities.rs`
//! checks.
//!
//! | Id | What happens |
//! | --- | --- |
//! | `test.abilities.storm_host` | 4 Skitters 15 m ahead; the meter is full and the pickup casts Storm Host at 0.5 s, then tries again (refused: active) (golden) |
//! | `test.abilities.emp` | A parked pickup and 3 Skitters 30 m ahead; the EMP bursts there at 0.5 s and again at 1.5 s (refused: cooldown) |
//! | `test.abilities.dash` | Driving at 10 m/s, the pickup dashes right three times (the third refused: no charge) |
//! | `test.abilities.limp` | The cell is empty: every ability is refused (Limp) |
//! | `bench.abilities30` | 30 pickups, every alien casting Storm Host, the EMP and the dash among 24 drones that do not die (the 0.1 ms budget; `examples/ability_bench` times the systems alone) |

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::{PICKUP, fixed_box};
use crate::ability_systems::{self, Alien, Aliens, BUTTON_PULSE, BUTTON_SUPER, BUTTON_SURGE};
use crate::ai::{self, Drone, HollowFile};
use crate::content;
use crate::physics::{self, Physics, PhysicsStep};
use crate::vehicle::{self, DriverInput, EngineStall, Vehicles};

/// Where the Storm Host test's Skitters start: 15 m ahead.
pub const STORM_AT: Vec3 = Vec3::new(0.0, 0.0, -15.0);
/// Where the EMP test's other pickup and Skitters wait: 30 m ahead, where
/// the burst lands (`throw_m`).
pub const EMP_AT: Vec3 = Vec3::new(0.0, 0.0, -30.0);
/// The tick each test first presses its button.
pub const CAST_TICK: u32 = 30;

/// Which test.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum AbilityTestKind {
    /// `test.abilities.storm_host`.
    StormHost,
    /// `test.abilities.emp`.
    Emp,
    /// `test.abilities.dash`.
    Dash,
    /// `test.abilities.limp`.
    Limp,
    /// `bench.abilities30`.
    Bench30,
}

/// Players in `bench.abilities30`.
pub const BENCH_PLAYERS: usize = 30;

/// What the tests read.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct AbilityProbe {
    /// Drones alive each tick.
    pub alive: Vec<u32>,
    /// The pickup's velocity each tick.
    pub vel: Vec<Vec3>,
    /// The pickup's cell charge each tick, kWh.
    pub charge: Vec<f32>,
    /// Ticks the other pickup's engine was stalled.
    pub stalled_ticks: u32,
    /// Most drones disabled at once.
    pub max_disabled: u32,
}

/// The test's target speed (dash only).
#[derive(Resource, Copy, Clone, Debug)]
struct Kind(AbilityTestKind);

fn govern(
    kind: Res<Kind>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(entry) = v.0.first() else { return };
    let speed = p.world.body_state(entry.assembly.root).lin_vel.length();
    if let Ok(mut c) = q.get_mut(entry.entity) {
        if kind.0 == AbilityTestKind::Dash {
            c.throttle = c.throttle.min(((10.0 - speed) * 0.5).clamp(0.0, 1.0));
        } else {
            c.throttle = 0.0;
            c.brake = 1.0;
        }
    }
}

fn record(
    tick: Res<Tick>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    drones: Query<&Drone>,
    stalls: Query<&EngineStall>,
    mut probe: ResMut<AbilityProbe>,
) {
    probe.alive.push(drones.iter().count() as u32);
    let disabled = drones.iter().filter(|d| d.disabled_until > tick.0).count() as u32;
    probe.max_disabled = probe.max_disabled.max(disabled);
    if let Some(entry) = v.0.first() {
        probe
            .vel
            .push(p.world.body_state(entry.assembly.root).lin_vel);
        probe
            .charge
            .push(ability_systems::cell_of(entry).map_or(0.0, |c| c.charge_kwh));
    }
    if let Some(other) = v.0.get(1)
        && stalls.get(other.entity).is_ok_and(|s| tick.0 < s.until_tick)
    {
        probe.stalled_ticks += 1;
    }
}

/// An ability test. See the module docs.
pub struct AbilityTest(pub AbilityTestKind);

impl Scenario for AbilityTest {
    fn id(&self) -> &'static str {
        match self.0 {
            AbilityTestKind::StormHost => "test.abilities.storm_host",
            AbilityTestKind::Emp => "test.abilities.emp",
            AbilityTestKind::Dash => "test.abilities.dash",
            AbilityTestKind::Limp => "test.abilities.limp",
            AbilityTestKind::Bench30 => "bench.abilities30",
        }
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
    fn description(&self) -> &'static str {
        match self.0 {
            AbilityTestKind::StormHost => "Conduit's Storm Host kills 4 grouped Skitters (FATE-51)",
            AbilityTestKind::Emp => "Conduit's EMP stalls a pickup and disables 3 Skitters (FATE-51)",
            AbilityTestKind::Dash => "Conduit's Magnetic dash: two charges, then the cooldown (FATE-51)",
            AbilityTestKind::Limp => "an empty power cell refuses every ability (FATE-51)",
            AbilityTestKind::Bench30 => {
                "30 players' abilities among 24 drones: the ability systems' budget (FATE-51)"
            }
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            AbilityTestKind::StormHost => 600,
            AbilityTestKind::Emp => 360,
            AbilityTestKind::Dash => 300,
            AbilityTestKind::Limp => 120,
            AbilityTestKind::Bench30 => 600,
        }
    }
    fn players(&self) -> u8 {
        if self.0 == AbilityTestKind::Bench30 {
            BENCH_PLAYERS as u8
        } else {
            1
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        if self.0 == AbilityTestKind::Bench30 {
            build_bench(app, seed, true);
            return;
        }
        physics::install(app);
        vehicle::install(app);
        crate::damage::install(app);
        crate::weapons::install(app);
        ai::install(app);
        ability_systems::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(200.0, 0.5, 400.0),
            Vec3::new(0.0, -0.5, -300.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(PICKUP).expect("embedded vehicle");
        let e = vehicle::spawn_vehicle(
            app,
            &def,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
        )
        .expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(0));
        let mut alien = Alien::conduit();
        let skitter = app
            .world
            .resource::<HollowFile>()
            .kind_index("hollow.skitter")
            .expect("skitter");
        match self.0 {
            AbilityTestKind::StormHost => {
                // A full meter: the Super is ready.
                if let Some(l) = alien.lineage() {
                    alien.state.meter = l.def().storm_host.meter_max;
                }
                ai::spawn_group(&mut app.world, skitter, 4, STORM_AT, 3.0, seed);
            }
            AbilityTestKind::Emp => {
                vehicle::spawn_vehicle(
                    app,
                    &def,
                    &lib,
                    Isometry::from_pos(EMP_AT + Vec3::new(4.0, 0.02, 0.0)),
                )
                .expect("assemble the other pickup");
                ai::spawn_group(&mut app.world, skitter, 3, EMP_AT, 3.0, seed);
            }
            AbilityTestKind::Limp => {
                let mut v = app.world.resource_mut::<Vehicles>();
                if let Some(entry) = v.0.first_mut() {
                    ability_systems::set_charge(entry, 0.0);
                }
            }
            // Built by `build_bench`, above.
            AbilityTestKind::Dash | AbilityTestKind::Bench30 => {}
        }
        app.world.resource_mut::<Aliens>().0.insert(0, alien);
        app.world.insert_resource(Kind(self.0));
        app.world.init_resource::<AbilityProbe>();
        app.fixed.add_systems(
            (
                govern
                    .after(vehicle::read_driver_input)
                    .before(vehicle::apply_vehicle_controls),
                record.after(PhysicsStep).after(ai::HollowStep),
            )
                .in_set(fate_core::FixedUpdate),
        );
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        if self.0 == AbilityTestKind::Bench30 {
            return bench_inputs(t);
        }
        // A press is the button down for one tick.
        let at = |n: u32| t == n;
        let buttons = match self.0 {
            AbilityTestKind::StormHost if at(CAST_TICK) || at(CAST_TICK + 60) => BUTTON_SUPER,
            AbilityTestKind::Emp if at(CAST_TICK) || at(CAST_TICK + 60) => BUTTON_PULSE,
            AbilityTestKind::Dash if at(120) || at(150) || at(180) => BUTTON_SURGE,
            AbilityTestKind::Limp if at(CAST_TICK) => BUTTON_PULSE,
            AbilityTestKind::Limp if at(CAST_TICK + 2) => BUTTON_SURGE,
            AbilityTestKind::Limp if at(CAST_TICK + 4) => BUTTON_SUPER,
            _ => 0,
        };
        let dash = self.0 == AbilityTestKind::Dash;
        vec![InputFrame {
            throttle: if dash { 127 } else { 0 },
            // The dash goes toward the steering: a touch right.
            steer: if dash && t >= 110 { InputFrame::axis(0.2) } else { 0 },
            brake: if dash { 0 } else { 255 },
            buttons: buttons | if dash { 0 } else { vehicle::BUTTON_HANDBRAKE },
            ..Default::default()
        }]
    }
}

/// `bench.abilities30`: 30 parked pickups 15 m apart, each driven by its own
/// player with a full Super meter, and 24 Skitters among them that do not
/// die. With `schedule_abilities` false the ability systems are left out of
/// the tick, so `examples/ability_bench` can run and time them alone.
pub fn build_bench(app: &mut App, seed: u64, schedule_abilities: bool) {
    physics::install(app);
    vehicle::install(app);
    crate::damage::install(app);
    crate::weapons::install(app);
    ai::install(app);
    if schedule_abilities {
        ability_systems::install(app);
    } else {
        ability_systems::init_resources(app);
    }
    let _ = fixed_box(
        app,
        Vec3::new(200.0, 0.5, 200.0),
        Vec3::new(0.0, -0.5, 0.0),
        Quat::IDENTITY,
        Surface::Asphalt,
    );
    let lib = content::library().expect("embedded part data");
    let def = content::vehicle(PICKUP).expect("embedded vehicle");
    for i in 0..BENCH_PLAYERS {
        let at = Vec3::new(
            (i % 6) as f32 * 15.0 - 37.5,
            0.02,
            (i / 6) as f32 * 15.0 - 30.0,
        );
        let e = vehicle::spawn_vehicle(app, &def, &lib, Isometry::from_pos(at))
            .expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(i));
        let mut alien = Alien::conduit();
        if let Some(l) = alien.lineage() {
            alien.state.meter = l.def().storm_host.meter_max;
        }
        app.world.resource_mut::<Aliens>().0.insert(i, alien);
    }
    // Skitters that do not die, so every strike has targets all run long.
    {
        let mut f = app.world.resource_mut::<HollowFile>();
        for k in &mut f.kinds {
            k.hp = 1.0e9;
        }
    }
    let skitter = app
        .world
        .resource::<HollowFile>()
        .kind_index("hollow.skitter")
        .expect("skitter");
    ai::spawn_group(&mut app.world, skitter, 24, Vec3::ZERO, 40.0, seed);
}

/// `bench.abilities30`'s inputs: every player casts Storm Host at tick 10,
/// the EMP at 20 and a dash at 30 and 300, brakes on otherwise.
pub fn bench_inputs(t: u32) -> Vec<InputFrame> {
    let buttons = match t {
        10 => BUTTON_SUPER,
        20 => BUTTON_PULSE,
        30 | 300 => BUTTON_SURGE,
        _ => 0,
    };
    vec![
        InputFrame {
            brake: 255,
            buttons: buttons | vehicle::BUTTON_HANDBRAKE,
            ..Default::default()
        };
        BENCH_PLAYERS
    ]
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(AbilityTest(AbilityTestKind::StormHost)),
        || Box::new(AbilityTest(AbilityTestKind::Emp)),
        || Box::new(AbilityTest(AbilityTestKind::Dash)),
        || Box::new(AbilityTest(AbilityTestKind::Limp)),
        || Box::new(AbilityTest(AbilityTestKind::Bench30)),
    ]
}
