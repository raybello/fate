//! `smoke.pickup1`: one primitive pickup (a 700 kg frame and four motorised
//! wheels) driving on flat ground under scripted, seeded inputs. Steering is
//! skid-steer by wheel speed until FATE-24 adds the real drivetrain.

use std::f32::consts::FRAC_1_SQRT_2;

use bevy_ecs::prelude::*;
use fate_core::rng::{self, Rng};
use fate_core::{App, CurrentInputs, FixedUpdate, InputFrame, Quat, Tick, Vec3};
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, Isometry, JointDesc, JointHandle, JointKind, Motor,
    PhysicsWorld, Shape,
};

use super::{Scenario, uniform};
use crate::physics::{self, Physics};

/// Wheel radius in metres.
const WHEEL_R: f32 = 0.40;
/// Wheel surface speed at full throttle, m/s (54 km/h).
const MAX_SPEED: f32 = 15.0;
/// Drive torque per wheel, N·m.
const DRIVE_TORQUE: f32 = 400.0;
/// Brake torque per wheel at full brake, N·m.
const BRAKE_TORQUE: f32 = 1500.0;

/// The four wheel joints: front-left, front-right, rear-left, rear-right.
#[derive(Resource)]
struct Wheels([JointHandle; 4]);

/// Sets wheel motors from player 0's input. Forward is −Z, so forward wheel
/// spin is negative about +X. Steering right slows the right-hand wheels.
fn drive(inputs: Res<CurrentInputs>, wheels: Res<Wheels>, mut p: ResMut<Physics>) {
    let i = inputs.0.first().copied().unwrap_or_default();
    let (throttle, steer, brake) = (i.throttle_f32(), i.steer_f32(), i.brake_f32());
    for (k, j) in wheels.0.iter().enumerate() {
        let right = k % 2 == 1;
        let side = if right { 1.0 - steer } else { 1.0 + steer };
        if brake > 0.0 {
            p.world.set_motor(*j, 0.0, BRAKE_TORQUE * brake);
        } else {
            let omega = -throttle * side * MAX_SPEED / WHEEL_R;
            p.world.set_motor(*j, omega, DRIVE_TORQUE);
        }
    }
}

/// See the module docs.
#[derive(Default)]
pub struct SmokePickup1 {
    seed: u64,
}

impl Scenario for SmokePickup1 {
    fn id(&self) -> &'static str {
        "smoke.pickup1"
    }
    fn view(&self) -> super::SceneView {
        super::SceneView::chase()
    }
    fn description(&self) -> &'static str {
        "one primitive 4-wheel pickup driving on flat ground, scripted inputs"
    }
    fn default_ticks(&self) -> u32 {
        1200
    }
    fn build(&mut self, app: &mut App, seed: u64) {
        self.seed = seed;
        physics::install(app);
        let mut seen = Vec::new();
        let wheels = {
            let mut p = app.world.resource_mut::<Physics>();
            let w = &mut p.world;
            let ground = w.add_body(&BodyDesc {
                kind: BodyKind::Fixed,
                pos: Vec3::new(0.0, -0.5, 0.0),
                ..Default::default()
            });
            let mut g = ColliderDesc::new(Shape::Cuboid(Vec3::new(400.0, 0.5, 400.0)));
            g.friction = 1.0;
            w.add_collider(ground, &g);
            seen.push((ground, BodyKind::Fixed, vec![(g.shape, Isometry::IDENTITY)]));

            let frame_pos = Vec3::new(0.0, 0.85, 0.0);
            let frame = w.add_body(&BodyDesc {
                pos: frame_pos,
                mass: Some(700.0),
                ..Default::default()
            });
            let chassis = Shape::Cuboid(Vec3::new(0.9, 0.25, 2.6));
            w.add_collider(frame, &ColliderDesc::new(chassis.clone()));
            seen.push((
                frame,
                BodyKind::Dynamic,
                vec![(chassis, Isometry::IDENTITY)],
            ));

            // Cylinders are Y-aligned; turn them 90° about Z so they spin on X.
            let on_x = Quat::from_xyzw(0.0, 0.0, FRAC_1_SQRT_2, FRAC_1_SQRT_2);
            let mut joints = [JointHandle(0); 4];
            for (k, (x, z)) in [(-1.1, -1.6), (1.1, -1.6), (-1.1, 1.6), (1.1, 1.6)]
                .into_iter()
                .enumerate()
            {
                let at = Vec3::new(x, WHEEL_R, z);
                let wheel = w.add_body(&BodyDesc {
                    pos: at,
                    mass: Some(25.0),
                    user: 1 + k as u64,
                    ..Default::default()
                });
                let mut c = ColliderDesc::new(Shape::Cylinder {
                    half_h: 0.14,
                    r: WHEEL_R,
                });
                c.rot = on_x;
                c.friction = 1.0;
                w.add_collider(wheel, &c);
                seen.push((
                    wheel,
                    BodyKind::Dynamic,
                    vec![(
                        c.shape,
                        Isometry {
                            pos: Vec3::ZERO,
                            rot: on_x,
                        },
                    )],
                ));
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
            }
            joints
        };
        for (b, kind, shapes) in seen {
            let _ = physics::track(app, b, kind, shapes);
        }
        app.world.insert_resource(Wheels(wheels));
        app.world.init_resource::<CurrentInputs>();
        app.fixed
            .add_systems(drive.in_set(FixedUpdate).in_set(crate::physics::PreStep::Script));
    }

    /// Throttle 0.6–1.0 and a new steering value every 2 s, plus a 0.5 s hard
    /// brake every 10 s, all from the seeded `SCENARIO` stream.
    fn inputs(&mut self, tick: Tick) -> Vec<InputFrame> {
        let t = tick.0;
        let segment = u64::from(t / 120);
        let mut r = rng::stream(self.seed ^ (segment << 32), rng::SCENARIO);
        let throttle = uniform(r.next_u64(), 0.6, 1.0);
        let steer = uniform(r.next_u64(), -0.6, 0.6);
        let braking = t % 600 >= 570;
        vec![InputFrame {
            throttle: if braking {
                0
            } else {
                InputFrame::axis(throttle)
            },
            steer: InputFrame::axis(steer),
            brake: if braking { 255 } else { 0 },
            ..Default::default()
        }]
    }
}

/// This module's scenarios, for the registry (`scenarios::registry`, which
/// the build script assembles from every module that has this function).
pub(super) fn scenarios() -> Vec<super::Factory> {
    vec![
        || Box::new(SmokePickup1::default()),
    ]
}
