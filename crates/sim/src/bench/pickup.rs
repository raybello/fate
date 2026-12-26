//! The primitive 25-body 4x4 pickup from spec 06a §4.
//!
//! Frame-local layout (metres, forward −Z, right +X, Y up, frame centre at origin):
//!
//! - Frame: cuboid half-extents 0.9 × 0.25 × 2.6, 700 kg, root.
//! - Panels (25 kg, fixed, break 6,000 N·s): hood, roof, 2 doors, 2 front fenders.
//! - Internals (fixed, break 15,000 N·s): engine 220, transmission 80, battery 25, core chip 5.
//! - Trailing arms (15 kg): revolute about X to the frame, ±0.35 rad.
//! - Hubs (ball r 0.12, 12 kg, inertia ×4): front revolute about Y (steering, ±0.6 rad), rear fixed.
//! - Wheels (cylinder r 0.40, half width 0.14, 25 kg): revolute about X with a velocity motor.
//! - Springs: arm to frame, k 45,000 N/m, c 4,500 N·s/m, rest 0.45 m.
//! - Bed (90 kg, five-collider tub) and weapon mount (30 kg): fixed, break 10,000 N·s.

use glam::{Quat, Vec3};

use crate::types::*;
use crate::world::PhysicsWorld;

/// Wheel radius, m.
pub const WHEEL_R: f32 = 0.40;
/// Wheel half width, m.
pub const WHEEL_HALF_W: f32 = 0.14;
/// Height of the frame centre above flat ground at rest, m.
pub const RIDE_HEIGHT: f32 = 0.65;
/// Front and rear axle Z, frame-local.
pub const AXLE_Z: [f32; 2] = [-1.7, 1.7];
/// Wheel centre X (±), frame-local.
pub const WHEEL_X: f32 = 1.15;
/// Wheel centre Y, frame-local.
pub const AXLE_Y: f32 = WHEEL_R - RIDE_HEIGHT;
/// Frame-local top of the bed floor, m (cargo sits on it).
pub const BED_FLOOR_TOP: f32 = 0.39;

/// Tunables that the benchmark's tuning experiments vary.
#[derive(Copy, Clone, PartialEq, Debug)]
pub struct PickupParams {
    /// Use reduced-coordinate joints for the arm → hub → wheel chain.
    pub multibody_suspension: bool,
    /// Hub inertia multiplier (06a: 4).
    pub hub_inertia_scale: f32,
    /// Spring stiffness, N/m.
    pub spring_k: f32,
    /// Spring damping, N·s/m.
    pub spring_c: f32,
    /// Spring rest length, m.
    pub spring_rest: f32,
    /// Panel break impulse, N·s.
    pub panel_break: f32,
    /// Engine, transmission, battery, chip break impulse, N·s.
    pub internal_break: f32,
    /// Bed and weapon mount break impulse, N·s.
    pub bed_break: f32,
    /// Tyre friction coefficient.
    pub wheel_friction: f32,
    /// Diagnostic only: ball wheels instead of the spec's cylinders, to measure
    /// what cylinder-vs-terrain contacts cost. Not part of `bench.vehicles30`.
    pub ball_wheels: bool,
}

impl Default for PickupParams {
    fn default() -> Self {
        Self {
            multibody_suspension: false,
            hub_inertia_scale: 4.0,
            spring_k: 45_000.0,
            spring_c: 4_500.0,
            spring_rest: 0.45,
            panel_break: 6_000.0,
            internal_break: 15_000.0,
            bed_break: 10_000.0,
            wheel_friction: 1.0,
            ball_wheels: false,
        }
    }
}

/// A joint the stability probe measures for drift: its anchors should coincide.
#[derive(Copy, Clone, Debug)]
pub struct RigidJoint {
    /// Joint handle.
    pub joint: JointHandle,
    /// Body A.
    pub a: BodyHandle,
    /// Body B.
    pub b: BodyHandle,
    /// Anchor in A's frame.
    pub anchor_a: Vec3,
    /// Anchor in B's frame.
    pub anchor_b: Vec3,
}

/// Handles of one assembled pickup.
#[derive(Clone, Debug)]
pub struct Pickup {
    /// The root body.
    pub frame: BodyHandle,
    /// Bed body (cargo straps attach here).
    pub bed: BodyHandle,
    /// Wheels: front-left, front-right, rear-left, rear-right.
    pub wheels: [BodyHandle; 4],
    /// Wheel spin joints, same order.
    pub wheel_joints: [JointHandle; 4],
    /// Front steering joints (left, right).
    pub steer_joints: [JointHandle; 2],
    /// Arm and hub bodies for the steering angle: (arm, hub) left and right.
    pub steer_bodies: [(BodyHandle, BodyHandle); 2],
    /// All 25 bodies, in creation order.
    pub bodies: Vec<BodyHandle>,
    /// All joints, in creation order.
    pub joints: Vec<JointHandle>,
    /// Joints whose anchors must coincide (everything except springs).
    pub rigid: Vec<RigidJoint>,
}

/// Collision groups for the pickup's parts.
fn chassis_groups() -> CollisionGroups {
    CollisionGroups::new(
        groups::VEHICLE,
        groups::TERRAIN | groups::VEHICLE | groups::CARGO | groups::DEBRIS | groups::PROJECTILE,
    )
}
fn hidden_groups() -> CollisionGroups {
    // Internals, arms and hubs sit inside the frame or the wheels: no contacts.
    CollisionGroups::new(groups::VEHICLE, 0)
}
fn wheel_groups() -> CollisionGroups {
    CollisionGroups::new(
        groups::VEHICLE,
        groups::TERRAIN | groups::CARGO | groups::DEBRIS,
    )
}

struct Builder<'a, W: PhysicsWorld> {
    w: &'a mut W,
    origin: Vec3,
    rot: Quat,
    vel: Vec3,
    out: Pickup,
    pos: Vec<(BodyHandle, Vec3)>,
}

impl<W: PhysicsWorld> Builder<'_, W> {
    fn body(&mut self, local: Vec3, mass: f32, inertia_scale: f32) -> BodyHandle {
        let h = self.w.add_body(&BodyDesc {
            pos: self.origin + self.rot * local,
            rot: self.rot,
            lin_vel: self.vel,
            mass: Some(mass),
            inertia_scale,
            ..Default::default()
        });
        self.out.bodies.push(h);
        self.pos.push((h, local));
        h
    }

    fn local(&self, h: BodyHandle) -> Vec3 {
        self.pos.iter().find(|(b, _)| *b == h).expect("body").1
    }

    fn cuboid(&mut self, b: BodyHandle, half: Vec3, offset: Vec3, groups: CollisionGroups) {
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.offset = offset;
        c.groups = groups;
        self.w.add_collider(b, &c);
    }

    /// A joint at the frame-local point `p`.
    fn joint(
        &mut self,
        a: BodyHandle,
        b: BodyHandle,
        p: Vec3,
        kind: JointKind,
        brk: Option<f32>,
        multibody: bool,
    ) -> JointHandle {
        let anchor_a = p - self.local(a);
        let anchor_b = p - self.local(b);
        let mut d = JointDesc::new(
            a,
            b,
            Isometry::from_pos(anchor_a),
            Isometry::from_pos(anchor_b),
            kind,
        );
        d.break_impulse = brk;
        d.multibody = multibody;
        let j = self.w.add_joint(&d);
        self.out.joints.push(j);
        if !matches!(kind, JointKind::Spring { .. } | JointKind::Distance { .. }) {
            self.out.rigid.push(RigidJoint {
                joint: j,
                a,
                b,
                anchor_a,
                anchor_b,
            });
        }
        j
    }
}

/// Builds one pickup with its frame centre at `origin`, rotated by `rot`, all
/// bodies moving at `vel` (wheels spinning to match). Uses only the trait.
pub fn build_pickup<W: PhysicsWorld>(
    w: &mut W,
    origin: Vec3,
    rot: Quat,
    vel: Vec3,
    p: &PickupParams,
) -> Pickup {
    let placeholder = BodyHandle(u32::MAX);
    let mut b = Builder {
        w,
        origin,
        rot,
        vel,
        out: Pickup {
            frame: placeholder,
            bed: placeholder,
            wheels: [placeholder; 4],
            wheel_joints: [JointHandle(u32::MAX); 4],
            steer_joints: [JointHandle(u32::MAX); 2],
            steer_bodies: [(placeholder, placeholder); 2],
            bodies: Vec::with_capacity(25),
            joints: Vec::with_capacity(30),
            rigid: Vec::with_capacity(26),
        },
        pos: Vec::with_capacity(25),
    };

    // Frame.
    let frame = b.body(Vec3::ZERO, 700.0, 1.0);
    b.cuboid(
        frame,
        Vec3::new(0.9, 0.25, 2.6),
        Vec3::ZERO,
        chassis_groups(),
    );
    b.out.frame = frame;

    // Panels: (centre, half-extents).
    let panels = [
        (Vec3::new(0.0, 0.35, -2.0), Vec3::new(0.85, 0.08, 0.55)), // hood
        (Vec3::new(0.0, 1.25, -0.75), Vec3::new(0.8, 0.05, 0.45)), // roof
        (Vec3::new(-0.88, 0.75, -0.75), Vec3::new(0.03, 0.4, 0.45)), // left door
        (Vec3::new(0.88, 0.75, -0.75), Vec3::new(0.03, 0.4, 0.45)), // right door
        (Vec3::new(-WHEEL_X, 0.4, -1.7), Vec3::new(0.18, 0.03, 0.45)), // left fender
        (Vec3::new(WHEEL_X, 0.4, -1.7), Vec3::new(0.18, 0.03, 0.45)), // right fender
    ];
    for (c, half) in panels {
        let h = b.body(c, 25.0, 1.0);
        b.cuboid(h, half, Vec3::ZERO, chassis_groups());
        b.joint(frame, h, c, JointKind::Fixed, Some(p.panel_break), false);
    }

    // Internals.
    let internals = [
        (Vec3::new(0.0, 0.0, -2.0), Vec3::new(0.4, 0.2, 0.4), 220.0), // engine
        (Vec3::new(0.0, 0.0, -1.2), Vec3::new(0.2, 0.15, 0.35), 80.0), // transmission
        (Vec3::new(0.0, 0.0, 0.0), Vec3::new(0.3, 0.1, 0.2), 25.0),   // battery
        (Vec3::new(0.0, 0.0, 0.5), Vec3::new(0.1, 0.03, 0.1), 5.0),   // core chip
    ];
    for (c, half, m) in internals {
        let h = b.body(c, m, 1.0);
        b.cuboid(h, half, Vec3::ZERO, hidden_groups());
        b.joint(frame, h, c, JointKind::Fixed, Some(p.internal_break), false);
    }

    // Suspension corners: FL, FR, RL, RR.
    let mb = p.multibody_suspension;
    let corners = [
        (-1.0f32, AXLE_Z[0]),
        (1.0, AXLE_Z[0]),
        (-1.0, AXLE_Z[1]),
        (1.0, AXLE_Z[1]),
    ];
    for (i, (side, z)) in corners.into_iter().enumerate() {
        let front = i < 2;
        // Trailing arm: pivot 0.5 m toward the frame centre from the axle.
        let towards_centre = -z.signum();
        let arm_x = side * 0.97;
        let pivot = Vec3::new(arm_x, AXLE_Y, z + towards_centre * 0.5);
        let hub_p = Vec3::new(arm_x, AXLE_Y, z);
        let arm = b.body((pivot + hub_p) * 0.5, 15.0, 1.0);
        b.cuboid(
            arm,
            Vec3::new(0.05, 0.05, 0.25),
            Vec3::ZERO,
            hidden_groups(),
        );
        b.joint(
            frame,
            arm,
            pivot,
            JointKind::Revolute {
                axis: Vec3::X,
                limits: Some((-0.35, 0.35)),
            },
            None,
            mb,
        );
        // Hub.
        let hub = b.body(hub_p, 12.0, p.hub_inertia_scale);
        let mut c = ColliderDesc::new(Shape::Ball(0.12));
        c.groups = hidden_groups();
        b.w.add_collider(hub, &c);
        if front {
            let j = b.joint(
                arm,
                hub,
                hub_p,
                JointKind::Revolute {
                    axis: Vec3::Y,
                    limits: Some((-0.6, 0.6)),
                },
                None,
                mb,
            );
            b.out.steer_joints[i] = j;
            b.out.steer_bodies[i] = (arm, hub);
        } else {
            b.joint(arm, hub, hub_p, JointKind::Fixed, None, mb);
        }
        // Wheel, spinning about X to match the initial velocity.
        let wheel_p = Vec3::new(side * WHEEL_X, AXLE_Y, z);
        let wheel = b.body(wheel_p, 25.0, 1.0);
        let mut c = if p.ball_wheels {
            ColliderDesc::new(Shape::Ball(WHEEL_R))
        } else {
            let mut c = ColliderDesc::new(Shape::Cylinder {
                half_h: WHEEL_HALF_W,
                r: WHEEL_R,
            });
            c.rot = Quat::from_rotation_z(std::f32::consts::FRAC_PI_2);
            c
        };
        c.friction = p.wheel_friction;
        c.groups = wheel_groups();
        b.w.add_collider(wheel, &c);
        let fwd_speed = -(rot.inverse() * vel).z;
        if fwd_speed != 0.0 {
            let mut s = b.w.body_state(wheel);
            s.ang_vel = rot * Vec3::new(-fwd_speed / WHEEL_R, 0.0, 0.0);
            b.w.set_body_state(wheel, &s);
        }
        let wj = b.joint(
            hub,
            wheel,
            wheel_p,
            JointKind::Revolute {
                axis: Vec3::X,
                limits: None,
            },
            None,
            mb,
        );
        b.out.wheels[i] = wheel;
        b.out.wheel_joints[i] = wj;
        // Spring from the arm's hub end to the frame above it.
        let mut d = JointDesc::new(
            frame,
            arm,
            Isometry::from_pos(hub_p + Vec3::Y * p.spring_rest),
            Isometry::from_pos(hub_p - b.local(arm)),
            JointKind::Spring {
                rest: p.spring_rest,
                stiffness: p.spring_k,
                damping: p.spring_c,
            },
        );
        d.multibody = false;
        let j = b.w.add_joint(&d);
        b.out.joints.push(j);
    }

    // Bed: floor plus two sides, front wall and tailgate.
    let bed_c = Vec3::new(0.0, 0.33, 1.3);
    let bed = b.body(bed_c, 90.0, 1.0);
    let g = chassis_groups();
    b.cuboid(bed, Vec3::new(0.88, 0.06, 1.25), Vec3::ZERO, g);
    b.cuboid(
        bed,
        Vec3::new(0.04, 0.25, 1.25),
        Vec3::new(-0.84, 0.31, 0.0),
        g,
    );
    b.cuboid(
        bed,
        Vec3::new(0.04, 0.25, 1.25),
        Vec3::new(0.84, 0.31, 0.0),
        g,
    );
    b.cuboid(
        bed,
        Vec3::new(0.8, 0.25, 0.04),
        Vec3::new(0.0, 0.31, -1.21),
        g,
    );
    b.cuboid(
        bed,
        Vec3::new(0.8, 0.25, 0.04),
        Vec3::new(0.0, 0.31, 1.21),
        g,
    );
    b.joint(
        frame,
        bed,
        bed_c,
        JointKind::Fixed,
        Some(p.bed_break),
        false,
    );
    b.out.bed = bed;

    // Weapon mount above the roof.
    let mount_c = Vec3::new(0.0, 1.47, -0.75);
    let mount = b.body(mount_c, 30.0, 1.0);
    b.cuboid(mount, Vec3::splat(0.15), Vec3::ZERO, chassis_groups());
    b.joint(
        frame,
        mount,
        mount_c,
        JointKind::Fixed,
        Some(p.bed_break),
        false,
    );

    debug_assert_eq!(b.out.bodies.len(), 25);
    b.out
}
