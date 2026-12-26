//! The 4x4 pickup acceptance scenarios from spec 06b §2 (FATE-23). Each one
//! drives the art pickup (`vehicle.pickup_4x4_art`) through the
//! [`VehicleController`](crate::vehicle::VehicleController), and
//! [`PickupProbe`] records what the tests in `tests/pickup.rs` check.
//!
//! | Id | What happens |
//! | --- | --- |
//! | `test.pickup.straight` | Full throttle, wheel straight, 40 s on flat ground |
//! | `test.pickup.slalom` | About 50 km/h through a gate every 30 m, steering left and right |
//! | `test.pickup.jump` | Dropped from 2 m, no input |
//! | `test.pickup.crash` | Into a concrete wall at 80 km/h |

use bevy_ecs::prelude::*;
use fate_core::{App, InputFrame, Tick, Vec3};
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape, groups,
};

use super::Scenario;
use crate::content;
use crate::physics::{self, Physics, PhysicsStep};
use crate::vehicle::{self, DriverInput, Vehicles};

/// The vehicle every pickup test drives.
pub const PICKUP: &str = "vehicle.pickup_4x4_art";
/// 100 km/h in m/s.
pub const KMH_100: f32 = 100.0 / 3.6;
/// 80 km/h in m/s.
pub const KMH_80: f32 = 80.0 / 3.6;
/// Distance from the start to the crash wall's face, m.
pub const WALL_AT: f32 = 200.0;

/// Which §2 test.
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
}

/// Per-tick record of the pickup, for the tests.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct PickupProbe {
    /// Frame position each tick.
    pub pos: Vec<Vec3>,
    /// Frame velocity each tick.
    pub vel: Vec<Vec3>,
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
    probe.joint_error.push(a.joint_error(&p.world));
    probe
        .attached
        .push(a.parts.iter().filter(|pt| pt.attached).count() as u32);
}

fn fixed_box(app: &mut App, half: Vec3, pos: Vec3) {
    let shape = Shape::Cuboid(half);
    let body = {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(shape.clone());
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    let _ = physics::track(
        app,
        body,
        BodyKind::Fixed,
        vec![(shape, Isometry::IDENTITY)],
    );
}

/// A §2 pickup test. See the module docs.
pub struct PickupTest(pub PickupTestKind);

impl PickupTest {
    fn spawn(&self, app: &mut App) {
        let lib = content::library().expect("embedded part data");
        let def = content::vehicle(PICKUP).expect("embedded vehicle");
        let lift = if self.0 == PickupTestKind::Jump {
            2.0
        } else {
            0.02
        };
        let e = vehicle::spawn_vehicle(
            app,
            &def,
            &lib,
            Isometry::from_pos(Vec3::new(0.0, lift, 0.0)),
        )
        .expect("assemble");
        app.world.entity_mut(e).insert(DriverInput(0));
    }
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

impl Scenario for PickupTest {
    fn id(&self) -> &'static str {
        match self.0 {
            PickupTestKind::Straight => "test.pickup.straight",
            PickupTestKind::Slalom => "test.pickup.slalom",
            PickupTestKind::Jump => "test.pickup.jump",
            PickupTestKind::Crash => "test.pickup.crash",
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
        }
    }
    fn default_ticks(&self) -> u32 {
        match self.0 {
            PickupTestKind::Straight => 2400,
            PickupTestKind::Slalom => 1800,
            PickupTestKind::Jump => 300,
            PickupTestKind::Crash => 1200,
        }
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        vehicle::install(app);
        // 1.4 km of flat road ahead (−Z), 200 m wide.
        fixed_box(
            app,
            Vec3::new(100.0, 0.5, 700.0),
            Vec3::new(0.0, -0.5, -650.0),
        );
        if self.0 == PickupTestKind::Crash {
            fixed_box(
                app,
                Vec3::new(30.0, 1.5, 0.5),
                Vec3::new(0.0, 1.5, -WALL_AT - 0.5 - 2.4),
            );
        }
        self.spawn(app);
        app.world.init_resource::<PickupProbe>();
        app.fixed
            .add_systems(record.after(PhysicsStep).in_set(fate_core::FixedUpdate));
    }
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let f = match self.0 {
            PickupTestKind::Straight => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
                ..Default::default()
            },
            PickupTestKind::Slalom => InputFrame {
                // 0.45 throttle holds about 15 m/s (54 km/h) on the temporary drive.
                throttle: if t >= 30 { InputFrame::axis(0.45) } else { 0 },
                // Gates every 30 m at 15 m/s: one left-right cycle per 4 s, after
                // 6 s. Cosine phase (start at a peak) keeps the mean heading zero.
                steer: if t >= 360 {
                    InputFrame::axis(0.7 * triangle(t - 360 + 60, 240))
                } else {
                    0
                },
                ..Default::default()
            },
            // Throttle 0.59 caps the temporary drive at 85 km/h (0.59 × 40 m/s),
            // so the truck meets the wall at just over 80 km/h.
            PickupTestKind::Crash => InputFrame {
                throttle: if t >= 30 { InputFrame::axis(0.59) } else { 0 },
                ..Default::default()
            },
            PickupTestKind::Jump => InputFrame::default(),
        };
        vec![f]
    }
}
