//! The 4x4 pickup acceptance scenarios: spec 06b §2 (FATE-23) and the tyre
//! tests of §4 (FATE-25). Each one drives the art pickup
//! (`vehicle.pickup_4x4_art`) through the
//! [`VehicleController`](crate::vehicle::VehicleController), and
//! [`PickupProbe`] records what the tests in `tests/pickup.rs` and
//! `tests/tires.rs` check.
//!
//! | Id | What happens |
//! | --- | --- |
//! | `test.pickup.straight` | Full throttle, wheel straight, 40 s on flat ground |
//! | `test.pickup.slalom` | About 50 km/h through a gate every 30 m, steering left and right |
//! | `test.pickup.jump` | Dropped from 2 m, no input |
//! | `test.pickup.crash` | Into a concrete wall at 80 km/h |
//! | `test.tire.skidpad` | Street tyres, fixed steering, speed rising slowly on asphalt |
//! | `test.tire.braking` | Street tyres, full brake from above 100 km/h on asphalt |
//! | `test.tire.mud_hill_mud` | Mud tyres up a 25° mud slope |
//! | `test.tire.mud_hill_street` | Street tyres up the same slope |
//! | `test.tire.parked` | Brakes on, parked on a 20° asphalt slope for 62 s |
//! | `test.pickup.accel` | Stock drivetrain, full throttle on a 3 km road (FATE-24) |
//!
//! Since the drivetrain (FATE-24), throttle no longer caps speed, so the
//! slalom, crash and skidpad hold their target speed with a [`SpeedGovernor`]:
//! a scenario system that lowers the driver's throttle above the target.

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape,
    groups,
};

use super::Scenario;
use crate::content;
use crate::physics::{self, Physics, PhysicsStep};
use crate::vehicle::{self, DriverInput, GroundSurfaces, Vehicles};

/// The vehicle every pickup test drives.
pub const PICKUP: &str = "vehicle.pickup_4x4_art";
/// 100 km/h in m/s.
pub const KMH_100: f32 = 100.0 / 3.6;
/// 80 km/h in m/s.
pub const KMH_80: f32 = 80.0 / 3.6;
/// Distance from the start to the crash wall's face, m.
pub const WALL_AT: f32 = 200.0;
/// Tick at which `test.tire.braking` brakes.
pub const BRAKE_TICK: u32 = 840;
/// Height of the top of the mud hill above the flat ground, m.
pub const MUD_HILL_TOP: f32 = 21.1;

/// Rotation about X by 25° (up the mud hill toward −Z), exact constants.
const TILT_25: Quat = Quat::from_xyzw(0.216_439_6, 0.0, 0.0, 0.976_296);
/// Rotation about X by 20°, exact constants.
const TILT_20: Quat = Quat::from_xyzw(0.173_648_18, 0.0, 0.0, 0.984_807_7);

/// Skidpad steering input.
const STEER: f32 = 0.5;

/// Which test.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum PickupTestKind {
    /// `test.pickup.straight`.
    Straight,
    /// `test.pickup.slalom`.
    Slalom,
    /// `test.pickup.jump`.
    Jump,
    /// `test.pickup.crash`.
    Crash,
    /// `test.tire.skidpad`.
    Skidpad,
    /// `test.tire.braking`.
    Braking,
    /// `test.tire.mud_hill_mud`.
    MudHillMud,
    /// `test.tire.mud_hill_street`.
    MudHillStreet,
    /// `test.tire.parked`.
    Parked,
    /// `test.pickup.accel`.
    Accel,
}

/// A scenario's target speed: the throttle is cut back above it.
#[derive(Resource, Copy, Clone, Debug)]
pub struct SpeedGovernor(pub PickupTestKind);

impl SpeedGovernor {
    /// Target speed at `tick`, m/s, or `None` for no limit.
    pub fn target(&self, tick: u32) -> Option<f32> {
        match self.0 {
            PickupTestKind::Slalom => Some(15.0),
            PickupTestKind::Crash => Some(KMH_80 + 0.5),
            // Rising from 6 to 30 m/s over 60 s.
            PickupTestKind::Skidpad => Some(6.0 + 24.0 * tick.saturating_sub(30) as f32 / 3570.0),
            _ => None,
        }
    }
}

fn govern(
    tick: Res<Tick>,
    gov: Res<SpeedGovernor>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(target) = gov.target(tick.0) else {
        return;
    };
    let Some(entry) = v.0.first() else { return };
    let speed = p.world.body_state(entry.assembly.root).lin_vel.length();
    if let Ok(mut c) = q.get_mut(entry.entity) {
        c.throttle = c.throttle.min(((target - speed) * 0.5).clamp(0.0, 1.0));
    }
}

/// Per-tick record of the pickup, for the tests.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct PickupProbe {
    /// Frame position each tick.
    pub pos: Vec<Vec3>,
    /// Frame velocity each tick.
    pub vel: Vec<Vec3>,
    /// Frame yaw rate (about its up axis) each tick, rad/s.
    pub yaw_rate: Vec<f32>,
    /// Largest rigid-joint error each tick, m.
    pub joint_error: Vec<f32>,
    /// Parts attached each tick.
    pub attached: Vec<u32>,
}

impl PickupProbe {
    /// Largest joint error over the run, m.
    pub fn max_joint_error(&self) -> f32 {
        self.joint_error.iter().copied().fold(0.0, f32::max)
    }
    /// First tick whose speed reaches `v` m/s.
    pub fn first_tick_at_speed(&self, v: f32) -> Option<usize> {
        self.vel.iter().position(|u| u.length() >= v)
    }
}

fn record(p: Res<Physics>, v: Res<Vehicles>, mut probe: ResMut<PickupProbe>) {
    let Some(entry) = v.0.first() else { return };
    let a = &entry.assembly;
    let s = p.world.body_state(a.root);
    probe.pos.push(s.pos);
    probe.vel.push(s.lin_vel);
    probe.yaw_rate.push((s.rot.inverse() * s.ang_vel).y);
    probe.joint_error.push(a.joint_error(&p.world));
    probe
        .attached
        .push(a.parts.iter().filter(|pt| pt.attached).count() as u32);
}

fn fixed_box(app: &mut App, half: Vec3, pos: Vec3, rot: Quat, surface: Surface) -> BodyHandle {
    let shape = Shape::Cuboid(half);
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos,
            rot,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(shape.clone());
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    app.world
        .resource_mut::<GroundSurfaces>()
        .by_body
        .insert(body, surface);
    let _ = physics::track(
        app,
        body,
        BodyKind::Fixed,
        vec![(shape, Isometry::IDENTITY)],
    );
    body
}

/// Triangle wave in [−1, 1] with period `period` ticks, exact in integers.
fn triangle(t: u32, period: u32) -> f32 {
    let q = period / 4;
    let ph = t % period;
    let v = if ph < q {
        ph as i32
    } else if ph < 3 * q {
        2 * q as i32 - ph as i32
    } else {
        ph as i32 - 4 * q as i32
    };
    v as f32 / q as f32
}

/// A pickup test. See the module docs.
pub struct PickupTest(pub PickupTestKind);

impl PickupTest {
    /// The tyre fitted for this test, if it is not the stock one.
    fn tire(&self) -> Option<&'static str> {
        match self.0 {
            PickupTestKind::Skidpad | PickupTestKind::Braking | PickupTestKind::MudHillStreet => {
                Some("tire.street")
            }
            PickupTestKind::MudHillMud => Some("tire.mud"),
            _ => None,
        }
    }

    fn spawn(&self, app: &mut App, lib: Option<fate_sim::vehicle::PartLibrary>) {
        let lib = lib.unwrap_or_else(|| content::library().expect("embedded part data"));
        let mut def = content::vehicle(PICKUP).expect("embedded vehicle");
        if let Some(t) = self.tire() {
            for m in def
                .mounts
                .iter_mut()
                .filter(|m| m.part.starts_with("tire."))
            {
                m.part = t.into();
            }
        }
        let at = match self.0 {
            PickupTestKind::Jump => Isometry::from_pos(Vec3::new(0.0, 2.0, 0.0)),
            // On the 20° slope: its top surface passes through the origin.
            PickupTestKind::Parked => Isometry {
                pos: TILT_20 * Vec3::new(0.0, 0.02, 0.0),
                rot: TILT_20,
            },
            _ => Isometry::from_pos(Vec3::new(0.0, 0.02, 0.0)),
        };
        let e = vehicle::spawn_vehicle(app, &def, &lib, at).expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(0));
    }
    /// Builds the scenario with `lib` instead of the embedded parts, so
    /// tests can sweep tuning (FATE-106). `None` uses the embedded parts.
    pub fn build_with_library(
        &mut self,
        app: &mut App,
        _seed: u64,
        lib: Option<fate_sim::vehicle::PartLibrary>,
    ) {
        physics::install(app);
        vehicle::install(app);
        let flat = Vec3::new(100.0, 0.5, 700.0);
        match self.0 {
            PickupTestKind::Parked => {
                // A 20° asphalt slope whose top surface passes through the origin.
                let _ = fixed_box(
                    app,
                    Vec3::new(20.0, 0.5, 40.0),
                    TILT_20 * Vec3::new(0.0, -0.5, 0.0),
                    TILT_20,
                    Surface::Asphalt,
                );
            }
            PickupTestKind::MudHillMud | PickupTestKind::MudHillStreet => {
                let _ = fixed_box(
                    app,
                    flat,
                    Vec3::new(0.0, -0.5, -650.0),
                    Quat::IDENTITY,
                    Surface::Mud,
                );
                // A 25° mud hill starting 10 m ahead, 50 m long, 21 m high.
                let _ = fixed_box(
                    app,
                    Vec3::new(8.0, 0.5, 25.0),
                    Vec3::new(0.0, 10.112, -32.869),
                    TILT_25,
                    Surface::Mud,
                );
            }
            PickupTestKind::Accel => {
                // 3 km of road for the top-speed run.
                let _ = fixed_box(
                    app,
                    Vec3::new(100.0, 0.5, 1600.0),
                    Vec3::new(0.0, -0.5, -1550.0),
                    Quat::IDENTITY,
                    Surface::Asphalt,
                );
            }
            _ => {
                let _ = fixed_box(
                    app,
                    flat,
                    Vec3::new(0.0, -0.5, -650.0),
                    Quat::IDENTITY,
                    Surface::Asphalt,
                );
            }
        }
        if self.0 == PickupTestKind::Crash {
            let _ = fixed_box(
                app,
                Vec3::new(30.0, 1.5, 0.5),
                Vec3::new(0.0, 1.5, -WALL_AT - 0.5 - 2.4),
                Quat::IDENTITY,
                Surface::Asphalt,
            );
        }
        self.spawn(app, lib);
        app.world.insert_resource(SpeedGovernor(self.0));
        app.fixed.add_systems(
            govern
                .after(vehicle::read_driver_input)
                .before(vehicle::apply_vehicle_controls)
                .in_set(fate_core::FixedUpdate),
        );
        app.world.init_resource::<PickupProbe>();
        app.fixed
            .add_systems(record.after(PhysicsStep).in_set(fate_core::FixedUpdate));
    }
}

impl Scenario for PickupTest {
    fn id(&self) -> &'static str {
        match self.0 {
            PickupTestKind::Straight => "test.pickup.straight",
            PickupTestKind::Slalom => "test.pickup.slalom",
            PickupTestKind::Jump => "test.pickup.jump",
            PickupTestKind::Crash => "test.pickup.crash",
            PickupTestKind::Skidpad => "test.tire.skidpad",
            PickupTestKind::Braking => "test.tire.braking",
            PickupTestKind::MudHillMud => "test.tire.mud_hill_mud",
            PickupTestKind::MudHillStreet => "test.tire.mud_hill_street",
            PickupTestKind::Parked => "test.tire.parked",
            PickupTestKind::Accel => "test.pickup.accel",
        }
    }
    fn description(&self) -> &'static str {
        match self.0 {
            PickupTestKind::Straight => "art pickup: full throttle, wheel straight, 40 s (06b §2)",
            PickupTestKind::Slalom => {
                "art pickup: slalom at about 50 km/h, a gate every 30 m (06b §2)"
            }
            PickupTestKind::Jump => "art pickup: dropped from 2 m, settles (06b §2)",
            PickupTestKind::Crash => {
                "art pickup: into a wall at 80 km/h, panels break off (06b §2)"
            }
            PickupTestKind::Skidpad => {
                "street tyres: steady circle, speed rising, lateral g (06b §4)"
            }
            PickupTestKind::Braking => {
                "street tyres: full brake from above 100 km/h on asphalt (06b §4)"
            }
            PickupTestKind::MudHillMud => "mud tyres up a 25° mud slope (06b §4)",
            PickupTestKind::MudHillStreet => "street tyres up a 25° mud slope (06b §4)",
            PickupTestKind::Parked => "brakes on, parked on a 20° asphalt slope for 62 s (06b §4)",
            PickupTestKind::Accel => {
                "stock drivetrain: full throttle, 0-100 km/h and top speed (06b §3)"
            }
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            PickupTestKind::Straight => 2400,
            PickupTestKind::Slalom => 1800,
            PickupTestKind::Jump => 300,
            PickupTestKind::Crash => 1200,
            PickupTestKind::Skidpad => 3600,
            PickupTestKind::Braking => 1200,
            PickupTestKind::MudHillMud | PickupTestKind::MudHillStreet => 1500,
            PickupTestKind::Parked => 3720,
            PickupTestKind::Accel => 4200,
        }
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        self.build_with_library(app, seed, None);
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let f = match self.0 {
            PickupTestKind::Straight | PickupTestKind::Accel => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                ..Default::default()
            },
            // A 25° mud climb is a low-range job: centre diff locked, ×2.6 gearing.
            PickupTestKind::MudHillMud | PickupTestKind::MudHillStreet => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                buttons: vehicle::BUTTON_LOW_RANGE,
                ..Default::default()
            },
            PickupTestKind::Slalom => InputFrame {
                // Full throttle; the governor holds 15 m/s (54 km/h).
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                // Gates every 30 m at 15 m/s: one left-right cycle per 4 s, after
                // 6 s. Cosine phase (start at a peak) keeps the mean heading zero.
                steer: if t >= 360 {
                    InputFrame::axis(0.3 * triangle(t - 360 + 60, 240))
                } else {
                    0
                },
                ..Default::default()
            },
            // Full throttle; the governor holds just over 80 km/h to the wall.
            PickupTestKind::Crash => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                ..Default::default()
            },
            // Half the lock to the right (a circle of about 16 m at the limit);
            // the governor's target rises from 6 to 30 m/s over 60 s.
            PickupTestKind::Skidpad => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                steer: InputFrame::axis(STEER),
                ..Default::default()
            },
            PickupTestKind::Braking => {
                if t < BRAKE_TICK {
                    InputFrame {
                        throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                        ..Default::default()
                    }
                } else {
                    InputFrame {
                        brake: 255,
                        ..Default::default()
                    }
                }
            }
            PickupTestKind::Jump => InputFrame::default(),
            PickupTestKind::Parked => InputFrame {
                brake: 255,
                ..Default::default()
            },
        };
        vec![f]
    }
}
