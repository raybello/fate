//! Semi and trailer tests (FATE-109), for `crates/game/tests/rig.rs`.
//!
//! | Scene | What it does |
//! | --- | --- |
//! | `test.rig.crash` | Full throttle, held to 70 km/h, into a concrete wall |
//! | `test.rig.brake` | 60 km/h, into a gentle curve, then a firm, balanced stop |
//! | `test.rig.jackknife` | The same curve, full brake, the trailer's brakes off |
//!
//! The hitch test is `fleet.semi_trailer` itself.

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Quat, Tick, Vec3};
use fate_sim::vehicle::Surface;
use fate_sim::{Isometry, PhysicsWorld};

use super::Scenario;
use super::pickup_tests::fixed_box;
use crate::content;
use crate::physics::{self, Physics, PhysicsStep};
use crate::tow::{self, Couplings};
use crate::vehicle::{self, DriverInput, Vehicles};

/// Distance from the start to the crash wall's face, m.
pub const RIG_WALL_AT: f32 = 450.0;
/// Speed the rig is held to before the crash, m/s (70 km/h).
pub const RIG_SPEED: f32 = 70.0 / 3.6;
/// Speed before the stops, m/s (60 km/h).
pub const RIG_STOP_SPEED: f32 = 60.0 / 3.6;
/// Tick the braking scenes brake at (25 s: the rig is at speed).
pub const RIG_BRAKE_AT: u32 = 1500;
/// Brake command for the balanced stop: firm, but the tractor's and the
/// trailer's wheels keep turning.
pub const RIG_BRAKE: f32 = 0.4;
/// Steering held from a second before the stop.
pub const RIG_CURVE_STEER: f32 = 0.12;

/// Which rig test.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RigTestKind {
    /// Into a wall at 50 km/h.
    Crash,
    /// A balanced stop from 60 km/h in a curve.
    Brake,
    /// A full stop in the curve with the trailer's brakes off: the trailer
    /// pushes the braking tractor (the classic jackknife).
    Jackknife,
}

/// What the tests read, one entry per tick.
#[derive(Resource, Clone, Debug, Default)]
pub struct RigProbe {
    /// Articulation, rad.
    pub articulation: Vec<f32>,
    /// The coupling still holds.
    pub coupled: Vec<bool>,
    /// Worst joint error of either vehicle, m.
    pub joint_error: Vec<f32>,
    /// Tractor speed, m/s.
    pub speed: Vec<f32>,
    /// Distance between the hitch and the kingpin, m (0 once uncoupled).
    pub hitch_gap: Vec<f32>,
    /// The coupling's linear solver impulse, N·s (what breaks it).
    pub hitch_impulse: Vec<f32>,
}

/// The running test, for the governor.
#[derive(Resource, Copy, Clone, Debug)]
struct Kind(RigTestKind);

fn govern(
    tick: Res<Tick>,
    kind: Res<Kind>,
    p: Res<Physics>,
    v: Res<Vehicles>,
    mut q: Query<&mut vehicle::VehicleController>,
) {
    let Some(e) = v.0.first() else { return };
    let speed = p.world.body_state(e.assembly.root).lin_vel.length();
    // The stops release the governor when they brake; the crash keeps it.
    if let Ok(mut c) = q.get_mut(e.entity)
        && (kind.0 == RigTestKind::Crash || tick.0 < RIG_BRAKE_AT)
    {
        // The jackknife enters at 70 km/h too (FATE-121): at 60 the locked
        // tandem stopped the rig before the trailer could fold it.
        let target = if matches!(kind.0, RigTestKind::Crash | RigTestKind::Jackknife) {
            RIG_SPEED
        } else {
            RIG_STOP_SPEED
        };
        c.throttle = c
            .throttle
            .min(((target + 0.3 - speed) * 0.5).clamp(0.0, 1.0));
    }
}

pub(crate) fn record(world: &mut World) {
    let Some(c) = world
        .get_resource::<Couplings>()
        .and_then(|c| c.0.first().cloned())
    else {
        return;
    };
    let art = tow::articulation(world, &c).unwrap_or(0.0);
    let (coupled, err, speed, gap, imp) = {
        let p = world.resource::<Physics>();
        let v = world.resource::<Vehicles>();
        let err =
            v.0.iter()
                .map(|e| e.assembly.joint_error(&p.world))
                .fold(0.0_f32, f32::max);
        let speed = p.world.body_state(v.0[0].assembly.root).lin_vel.length();
        let coupled = p.world.joint_exists(c.joint);
        let gap = if coupled {
            let (i, local, _) = v.0[0].hitch.clone().expect("hitch");
            let a = p.world.body_state(v.0[0].assembly.parts[i].body);
            let b = p.world.body_state(v.0[1].assembly.root);
            let k = v.0[1].kingpin.expect("kingpin");
            (a.pos + a.rot * local.pos).distance(b.pos + b.rot * k.pos)
        } else {
            0.0
        };
        (coupled, err, speed, gap, p.world.joint_impulse(c.joint))
    };
    let mut r = world.resource_mut::<RigProbe>();
    r.articulation.push(art);
    r.coupled.push(coupled);
    r.joint_error.push(err);
    r.speed.push(speed);
    r.hitch_gap.push(gap);
    r.hitch_impulse.push(imp);
}

/// A rig test. See the module docs.
pub struct RigTest(pub RigTestKind);

impl Scenario for RigTest {
    fn id(&self) -> &'static str {
        match self.0 {
            RigTestKind::Crash => "test.rig.crash",
            RigTestKind::Brake => "test.rig.brake",
            RigTestKind::Jackknife => "test.rig.jackknife",
        }
    }
    fn description(&self) -> &'static str {
        match self.0 {
            RigTestKind::Crash => {
                "semi and trailer into a wall at 70 km/h: the hitch breaks (FATE-109)"
            }
            RigTestKind::Brake => {
                "semi and trailer: a balanced stop from 60 km/h in a curve (FATE-109)"
            }
            RigTestKind::Jackknife => {
                "the same curve at 70 km/h, the tractor's handbrake on and the trailer unbraked: it jackknifes (FATE-121)"
            }
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            RigTestKind::Crash => 3600,
            _ => RIG_BRAKE_AT + 900,
        }
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        let _ = fixed_box(
            app,
            Vec3::new(60.0, 0.5, 600.0),
            Vec3::new(0.0, -0.5, -500.0),
            Quat::IDENTITY,
            Surface::Asphalt,
        );
        if self.0 == RigTestKind::Crash {
            let _ = fixed_box(
                app,
                Vec3::new(30.0, 2.0, 0.5),
                Vec3::new(0.0, 2.0, -RIG_WALL_AT - 0.5 - 4.0),
                Quat::IDENTITY,
                Surface::Asphalt,
            );
        }
        let lib = content::library().expect("embedded part data");
        let semi = content::vehicle("vehicle.semi_tractor").expect("semi");
        let mut trailer = content::vehicle("vehicle.trailer").expect("trailer");
        if self.0 == RigTestKind::Jackknife
            && let Some(c) = trailer.controller.as_mut()
        {
            c.brakes.brake_torque_nm = 0.0;
        }
        let (t, _) = tow::spawn_rig(
            &mut app.world,
            &semi,
            &trailer,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, 0.05, 0.0)),
        )
        .expect("assemble the rig");
        app.world.entity_mut(t).insert(DriverInput(0));
        app.world.init_resource::<RigProbe>();
        app.world.insert_resource(Kind(self.0));
        app.fixed.add_systems(
            govern
                .after(vehicle::read_driver_input)
                .before(vehicle::apply_vehicle_controls)
                .in_set(fate_core::FixedUpdate),
        );
        app.fixed
            .add_systems(record.after(PhysicsStep).in_set(fate_core::FixedUpdate));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let braking = self.0 != RigTestKind::Crash && t >= RIG_BRAKE_AT;
        vec![InputFrame {
            throttle: if t >= 30 && !braking {
                InputFrame::axis(1.0)
            } else {
                0
            },
            brake: match (braking, self.0) {
                (false, _) => 0,
                // The tractor's handbrake locks its drive axles (the foot
                // brake works like ABS and never locks them, FATE-121).
                (true, RigTestKind::Jackknife) => 0,
                (true, _) => (RIG_BRAKE * 255.0) as u8,
            },
            // Into a curve a second before the stop, held through it.
            buttons: if braking && self.0 == RigTestKind::Jackknife {
                vehicle::BUTTON_HANDBRAKE
            } else {
                0
            },
            steer: if self.0 != RigTestKind::Crash && t + 60 >= RIG_BRAKE_AT {
                InputFrame::axis(RIG_CURVE_STEER)
            } else {
                0
            },
            ..Default::default()
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(RigTest(RigTestKind::Crash)),
        || Box::new(RigTest(RigTestKind::Brake)),
        || Box::new(RigTest(RigTestKind::Jackknife)),
    ]
}
