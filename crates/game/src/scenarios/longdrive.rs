//! `test.longdrive`: a car drives 20 km in a straight line (spec 06a §10,
//! FATE-19), to test large-world precision.
//!
//! The road is a strip of fixed 512 m tiles, 40 m wide, laid along −Z from the
//! origin to 22 km out, each stepped 3 cm below the last (see [`TILE_STEP`]). Tile centres are whole chunks, so origin shifts keep them
//! exactly aligned, and no tile's own local coordinates get large.
//!
//! The car is a rigid rig: a 700 kg frame and four 25 kg ball wheels (r 0.4 m) on
//! motorised hinges, without suspension or panels. The full 25-body pickup has
//! centimetres of solver drift of its own at speed (FATE-13), which would hide the
//! millimetre effects this test looks for. It accelerates to 30 m/s (108 km/h),
//! and a guidance rig (a lateral force and a yaw torque on the frame) keeps it on
//! the centre line. With the floating origin on (the
//! default), the world re-centres every 1,024 m; [`LongDrive::floating_origin`]
//! turns it off for the comparison run.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Tick, Vec3};
use fate_sim::bench::RigidJoint;
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, JointDesc,
    JointHandle, JointKind, Motor, PhysicsWorld, Shape, groups,
};

use super::Scenario;
use crate::origin::{self, Focus};
use crate::physics::{self, Physics};

/// Road tile length, m (a whole number of chunks).
pub const TILE_LEN: f32 = 512.0;
/// Number of road tiles: 22.5 km of road.
pub const TILES: u32 = 44;
/// Each tile's top is this much lower than the previous one's, m. At speed a
/// rolling ball wheel runs up to ~2 cm below the surface in Rapier, enough to catch
/// the vertical face of the next tile at a flush seam (an internal-edge collision)
/// and launch the car. Stepping each tile down by more than that removes the face;
/// over 44 tiles the road descends 1.3 m.
pub const TILE_STEP: f32 = 0.03;
/// Cruise speed at full throttle, m/s.
pub const TOP_SPEED: f32 = 30.0;
/// Drive torque per wheel, N·m.
const DRIVE_TORQUE: f32 = 300.0;

/// Wheel radius, m.
pub const WHEEL_R: f32 = 0.40;

/// The car's handles, for the drive system and for measurements.
#[derive(Resource, Clone, Debug)]
pub struct LongDriveCar {
    /// The frame.
    pub frame: BodyHandle,
    /// Wheels: front-left, front-right, rear-left, rear-right.
    pub wheels: [BodyHandle; 4],
    /// Wheel hinges, same order.
    pub wheel_joints: [JointHandle; 4],
    /// The hinges, for the joint-error probe.
    pub rigid: Vec<RigidJoint>,
}

fn build_car(w: &mut impl PhysicsWorld) -> LongDriveCar {
    let frame_pos = Vec3::new(0.0, 0.85, 0.0);
    let frame = w.add_body(&BodyDesc {
        pos: frame_pos,
        mass: Some(700.0),
        ..Default::default()
    });
    let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(0.9, 0.25, 2.6)));
    c.groups = CollisionGroups::new(groups::VEHICLE, groups::ALL & !groups::VEHICLE);
    w.add_collider(frame, &c);
    let mut wheels = [BodyHandle(0); 4];
    let mut joints = [JointHandle(0); 4];
    let mut rigid = Vec::new();
    for (k, (x, z)) in [(-1.1f32, -1.6f32), (1.1, -1.6), (-1.1, 1.6), (1.1, 1.6)]
        .into_iter()
        .enumerate()
    {
        let at = Vec3::new(x, WHEEL_R, z);
        let wheel = w.add_body(&BodyDesc {
            pos: at,
            mass: Some(25.0),
            ..Default::default()
        });
        // Ball wheels: one contact point that rolls exactly, so the probe sees
        // precision effects rather than cylinder-contact noise.
        let mut c = ColliderDesc::new(Shape::Ball(WHEEL_R));
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::VEHICLE, groups::ALL & !groups::VEHICLE);
        w.add_collider(wheel, &c);
        let mut j = JointDesc::new(
            frame,
            wheel,
            Isometry::from_pos(at - frame_pos),
            Isometry::IDENTITY,
            JointKind::Revolute {
                axis: Vec3::X,
                limits: None,
            },
        );
        j.motor = Some(Motor {
            target_vel: 0.0,
            max_force: 0.0,
        });
        joints[k] = w.add_joint(&j);
        wheels[k] = wheel;
        rigid.push(RigidJoint {
            joint: joints[k],
            a: frame,
            b: wheel,
            anchor_a: at - frame_pos,
            anchor_b: Vec3::ZERO,
        });
    }
    LongDriveCar {
        frame,
        wheels,
        wheel_joints: joints,
        rigid,
    }
}

/// Throttle on the wheel motors, plus the guidance rig.
fn drive(
    inputs: Res<CurrentInputs>,
    car: Res<LongDriveCar>,
    origin: Option<Res<fate_core::WorldOrigin>>,
    mut p: ResMut<Physics>,
) {
    let throttle = inputs.0.first().copied().unwrap_or_default().throttle_f32();
    let v = &*car;
    let w = &mut p.world;
    for &j in &v.wheel_joints {
        // Forward is −Z; rolling forward spins the wheel about −X.
        w.set_motor(j, -throttle * TOP_SPEED / WHEEL_R, DRIVE_TORQUE);
    }
    // Guidance rig: a lateral PD force and a yaw PD torque towards the centre line.
    let frame = w.body_state(v.frame);
    let forward = frame.rot * Vec3::NEG_Z;
    // The centre line is absolute x = 0; origin shifts can move it in sim space.
    let origin_x = origin.map_or(0.0, |o| o.0.x as f32 * fate_core::CHUNK_SIZE);
    let x = origin_x + frame.pos.x;
    let lateral = -(400.0 * x + 1500.0 * frame.lin_vel.x);
    w.apply_force_at(v.frame, Vec3::new(lateral, 0.0, 0.0), frame.pos);
    let yaw_torque = -(20_000.0 * forward.x + 4_000.0 * frame.ang_vel.y);
    w.apply_torque(v.frame, Vec3::new(0.0, -yaw_torque, 0.0));
}

/// See the module docs.
#[derive(Clone)]
pub struct LongDrive {
    /// Re-centre the world every 1,024 m (the default) or never.
    pub floating_origin: bool,
}

impl Default for LongDrive {
    fn default() -> Self {
        Self {
            floating_origin: true,
        }
    }
}

impl Scenario for LongDrive {
    fn id(&self) -> &'static str {
        "test.longdrive"
    }
    fn description(&self) -> &'static str {
        "precision test: a car drives 20 km straight at 108 km/h with the floating origin"
    }
    fn default_ticks(&self) -> u32 {
        // 1 s to settle, about 8 s to accelerate, then a little over 20 km at 30 m/s.
        41_800
    }
    fn build(&mut self, app: &mut App, _seed: u64) {
        physics::install(app);
        origin::install(app);
        let car = {
            let mut p = app.world.resource_mut::<Physics>();
            let w = &mut p.world;
            let road = CollisionGroups::new(groups::TERRAIN, groups::ALL);
            for i in 0..TILES {
                let z = TILE_LEN * 0.5 - TILE_LEN * i as f32;
                let tile = w.add_body(&BodyDesc {
                    kind: BodyKind::Fixed,
                    pos: Vec3::new(0.0, -0.5 - TILE_STEP * i as f32, z),
                    ..Default::default()
                });
                let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(20.0, 0.5, TILE_LEN * 0.5)));
                c.groups = road;
                c.friction = 1.0;
                w.add_collider(tile, &c);
            }
            build_car(w)
        };
        if self.floating_origin {
            app.world.insert_resource(Focus(car.frame));
        }
        app.world.insert_resource(car);
        app.world.init_resource::<CurrentInputs>();
        app.fixed
            .add_systems(drive.in_set(FixedUpdate).in_set(crate::physics::PreStep::Script));
    }
    /// Idle for the first second while the suspension settles, then full throttle.
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        vec![InputFrame {
            throttle: if tick.0 < 60 { 0 } else { 127 },
            ..Default::default()
        }]
    }
}

/// Precision measurements for a `test.longdrive` run, sampled every tick.
#[derive(Clone, Debug, Default)]
pub struct LongDriveProbe {
    /// Ticks sampled at cruise speed.
    pub cruise_ticks: u32,
    /// Largest deviation of a wheel centre's height from its 1 s mean, at cruise, m.
    pub max_wheel_jitter_m: f32,
    /// RMS of that deviation over all wheels and cruise ticks, m.
    pub rms_wheel_jitter_m: f32,
    /// The same, over the last kilometre only, m.
    pub max_wheel_jitter_last_km_m: f32,
    /// Largest anchor separation on a rigid joint, at cruise, m.
    pub max_joint_error_m: f32,
    /// The same, over the last kilometre only, m.
    pub max_joint_error_last_km_m: f32,
    /// Largest rigid-joint anchor separation over the first kilometre at cruise, m.
    pub max_joint_error_first_km_m: f32,
    /// Absolute distance from the start, m.
    pub distance_m: f64,
    /// Largest distance of the frame from the sim origin seen, m.
    pub max_local_distance_m: f32,
    /// Largest lateral offset from the road centre, m.
    pub max_lateral_m: f32,
    /// Cruise ticks left out of the jitter statistics because a tile seam was
    /// crossed less than 2 s earlier.
    pub seam_ticks_skipped: u32,
    sum_sq: f64,
    samples: u64,
    window: [Vec<f32>; 4],
    tile: i64,
    since_seam: u32,
}

impl LongDriveProbe {
    /// Samples the state after a tick. `total_km` is the run's planned length,
    /// to know when the last kilometre starts.
    pub fn sample(&mut self, app: &App, total_m: f64) {
        let car = app.world.resource::<LongDriveCar>();
        let w = &app.world.resource::<Physics>().world;
        let origin = app
            .world
            .get_resource::<fate_core::WorldOrigin>()
            .copied()
            .unwrap_or_default();
        let frame = w.body_state(car.frame);
        let abs = origin.0.as_dvec3() * fate_core::CHUNK_SIZE as f64 + frame.pos.as_dvec3();
        self.distance_m = (abs.x * abs.x + abs.z * abs.z).sqrt();
        self.max_local_distance_m = self.max_local_distance_m.max(frame.pos.length());
        self.max_lateral_m = self.max_lateral_m.max(abs.x.abs() as f32);
        if frame.lin_vel.length() < 0.95 * TOP_SPEED {
            return;
        }
        let last_km = self.distance_m > total_m - 1000.0;
        self.cruise_ticks += 1;
        // Tile under the front wheels (3 m ahead of the frame centre, forward is −Z),
        // from the absolute position. Tile 0 spans z 0..+512, tile k ≥ 1 spans
        // −512k..−512(k−1).
        let ahead = abs.z - 3.0;
        let tile = (-ahead / f64::from(TILE_LEN)).floor() as i64 + 1;
        if tile != self.tile {
            self.tile = tile;
            self.since_seam = 0;
            for win in &mut self.window {
                win.clear();
            }
        }
        self.since_seam += 1;
        let jitter_ok = self.since_seam > 120;
        if !jitter_ok {
            self.seam_ticks_skipped += 1;
        }
        for (k, &wheel) in car.wheels.iter().enumerate() {
            if !jitter_ok {
                break;
            }
            let y = w.body_state(wheel).pos.y;
            let win = &mut self.window[k];
            win.push(y);
            if win.len() > 60 {
                win.remove(0);
            }
            if win.len() == 60 {
                let mean = win.iter().sum::<f32>() / 60.0;
                let dev = (y - mean).abs();
                self.max_wheel_jitter_m = self.max_wheel_jitter_m.max(dev);
                if last_km {
                    self.max_wheel_jitter_last_km_m = self.max_wheel_jitter_last_km_m.max(dev);
                }
                self.sum_sq += f64::from(dev) * f64::from(dev);
                self.samples += 1;
                self.rms_wheel_jitter_m = (self.sum_sq / self.samples as f64).sqrt() as f32;
            }
        }
        for rj in &car.rigid {
            let (a, b) = (w.body_state(rj.a), w.body_state(rj.b));
            let e = (a.pos + a.rot * rj.anchor_a).distance(b.pos + b.rot * rj.anchor_b);
            self.max_joint_error_m = self.max_joint_error_m.max(e);
            if self.distance_m < 1000.0 {
                self.max_joint_error_first_km_m = self.max_joint_error_first_km_m.max(e);
            }
            if last_km {
                self.max_joint_error_last_km_m = self.max_joint_error_last_km_m.max(e);
            }
        }
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(LongDrive::default()),
    ]
}
