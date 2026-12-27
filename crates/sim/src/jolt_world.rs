//! [`PhysicsWorld`] backend over Jolt Physics 5.7 (`jolt` feature, off by default).
//!
//! Built on `joltphysics-rs` (safe bindings that compile Jolt from vendored source),
//! with Jolt's cross-platform-deterministic mode and no worker threads.
//!
//! How the engine-agnostic model maps onto Jolt:
//!
//! - **Bodies and colliders:** Jolt gives each body one shape, fixed at creation, while
//!   the trait adds colliders one at a time. Bodies are created lazily, in handle
//!   order, the first time anything needs them (a joint, a step, a query, a state
//!   read). Several colliders become one static compound shape. Friction and
//!   restitution are per body in Jolt, so the body takes them from its first
//!   collider.
//! - **Collision groups:** each distinct [`CollisionGroups`] value gets its own Jolt
//!   object layer, in order of first use, and the layer pair table allows exactly
//!   the pairs whose groups interact. Jolt fixes that table when the world is
//!   created, so a group that first appears afterwards makes the world rebuild
//!   itself through [`snapshot`](PhysicsWorld::snapshot) and
//!   [`restore`](PhysicsWorld::restore).
//! - **Joints:** each joint is placed with body-local frames from the anchors.
//!   Fixed, Hinge, Slider, Point and Distance map directly. A spring is a Distance
//!   joint with min = max = rest and a soft limit. Velocity motors drive the hinge
//!   or slider axis.
//! - **Substeps and breaking:** `StepConfig::substeps` is Jolt's collision-step count.
//!   Breakable joints are checked once per tick, after the update, against the linear
//!   impulse of the last collision step (FATE-14).
//! - **Snapshots:** Jolt can only restore state into a world with the same bodies and
//!   constraints. A snapshot therefore holds the log of structural operations plus
//!   Jolt's saved state, and `restore` replays the log into a fresh Jolt world before
//!   restoring the state.
//! - **Contact events:** not reported. Jolt's contact listener has no post-solve
//!   impulse, so `contact_event_impulse` is ignored.

#![allow(unsafe_code)] // FFI: Jolt's state recorder, which the safe bindings keep in memory only.

use std::ffi::c_void;

use glam::{Quat, Vec3};
use jolt::sys;
use jolt::{
    Activation, BodyId, BodySettings, CompoundPart, Inertia, Joint, JointAxis, JointFrame, JointId,
    Motion, MotionQuality, Motor, MotorMode, ObjectLayer, Spring, World, WorldSettings,
};
use serde::{Deserialize, Serialize};

use crate::hash::StateHasher;
use crate::types::*;
use crate::world::PhysicsWorld;

type JShape = jolt::Shape;

fn a3(v: Vec3) -> [f32; 3] {
    v.to_array()
}
fn a4(q: Quat) -> [f32; 4] {
    q.to_array()
}
fn v3(a: [f32; 3]) -> Vec3 {
    Vec3::from_array(a)
}
fn q4(a: [f32; 4]) -> Quat {
    Quat::from_array(a)
}

/// A structural change, replayed by `restore` to rebuild an identical Jolt world.
#[derive(Clone, Debug, Serialize, Deserialize)]
enum Op {
    AddBody(BodyDesc),
    AddCollider(u32, ColliderDesc),
    AddJoint(JointDesc),
    RemoveBody(u32),
    RemoveJoint(u32),
    SetMotor(u32, f32, f32),
    SetSpring(u32, f32, f32, f32),
    RemoveCollider(u32),
    SetMass(u32, f32),
    /// Pending bodies were created at this point.
    Flush,
}

#[derive(Clone, Debug)]
struct BodySlot {
    desc: BodyDesc,
    colliders: Vec<u32>,
    joints: Vec<u32>,
    id: Option<BodyId>,
    /// Colliders were added after the Jolt body was created.
    reshape: bool,
}

#[derive(Clone, Debug)]
struct JointSlot {
    desc: JointDesc,
    id: Option<JointId>,
    motor_axis: bool,
}

/// Jolt solver settings, for the benchmark's tuning experiments.
#[derive(Copy, Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct JoltOptions {
    /// Velocity iterations per collision step (Jolt's default: 10).
    pub velocity_steps: u32,
    /// Position iterations per collision step (Jolt's default: 2).
    pub position_steps: u32,
}

impl Default for JoltOptions {
    fn default() -> Self {
        Self {
            velocity_steps: 10,
            position_steps: 2,
        }
    }
}

/// The Jolt implementation of [`PhysicsWorld`].
pub struct JoltWorld {
    opts: JoltOptions,
    world: Option<World>,
    bodies: Vec<Option<BodySlot>>,
    colliders: Vec<Option<(u32, ColliderDesc)>>,
    joints: Vec<Option<JointSlot>>,
    /// Distinct collision groups, in first-use order; the index is the object layer.
    layers: Vec<CollisionGroups>,
    /// Layer count the current Jolt world was created with.
    built_layers: usize,
    log: Vec<Op>,
    /// Gravity of the last step, re-applied after a rebuild.
    gravity: Vec3,
}

impl Default for JoltWorld {
    fn default() -> Self {
        Self::new()
    }
}

/// Principal inertia of a primitive about its centre, for `inertia_scale`.
fn primitive_inertia(shape: &Shape, m: f32) -> Option<Vec3> {
    Some(match shape {
        Shape::Ball(r) => Vec3::splat(0.4 * m * r * r),
        Shape::Cuboid(h) => {
            let (x, y, z) = (4.0 * h.x * h.x, 4.0 * h.y * h.y, 4.0 * h.z * h.z);
            Vec3::new(y + z, x + z, x + y) * (m / 12.0)
        }
        Shape::Cylinder { half_h, r } => {
            let h = 2.0 * half_h;
            let side = m * (3.0 * r * r + h * h) / 12.0;
            Vec3::new(side, 0.5 * m * r * r, side)
        }
        Shape::Capsule { half_h, r } => {
            // Approximated as a cylinder of the full length.
            let h = 2.0 * (half_h + r);
            let side = m * (3.0 * r * r + h * h) / 12.0;
            Vec3::new(side, 0.5 * m * r * r, side)
        }
        _ => return None,
    })
}

fn groups_interact(a: CollisionGroups, b: CollisionGroups) -> bool {
    a.memberships & b.filter != 0 && b.memberships & a.filter != 0
}

impl JoltWorld {
    /// An empty world with Jolt's default solver settings.
    pub fn new() -> Self {
        Self::with_options(JoltOptions::default())
    }

    /// An empty world with explicit solver settings.
    pub fn with_options(opts: JoltOptions) -> Self {
        Self {
            opts,
            world: None,
            bodies: Vec::new(),
            colliders: Vec::new(),
            joints: Vec::new(),
            layers: Vec::new(),
            built_layers: 0,
            log: Vec::new(),
            gravity: Vec3::new(0.0, -9.81, 0.0),
        }
    }

    fn slot(&self, h: BodyHandle) -> &BodySlot {
        self.bodies
            .get(h.0 as usize)
            .and_then(Option::as_ref)
            .unwrap_or_else(|| panic!("dead or unknown body {h:?}"))
    }

    fn layer(&mut self, g: CollisionGroups) -> ObjectLayer {
        if let Some(i) = self.layers.iter().position(|l| *l == g) {
            return i as ObjectLayer;
        }
        assert!(
            self.layers.len() < 64,
            "JoltWorld supports at most 64 distinct collision groups"
        );
        self.layers.push(g);
        (self.layers.len() - 1) as ObjectLayer
    }

    fn new_jolt_world(&self) -> World {
        let n = self.layers.len().max(1);
        let mut pairs = Vec::new();
        for i in 0..self.layers.len() {
            for j in i..self.layers.len() {
                if groups_interact(self.layers[i], self.layers[j]) {
                    pairs.push((i as ObjectLayer, j as ObjectLayer));
                }
            }
        }
        // Static geometry (anything in TERRAIN) gets its own broad-phase tree.
        let bp = (0..n)
            .map(|i| match self.layers.get(i) {
                Some(g) if g.memberships & groups::TERRAIN != 0 => 0u8,
                _ => 1u8,
            })
            .collect();
        let settings = WorldSettings {
            max_bodies: 65_536,
            max_body_pairs: 65_536,
            max_contact_constraints: 65_536,
            broad_phase_layers: bp,
            collision_pairs: pairs,
            ..WorldSettings::default()
        };
        let mut w = World::with_settings(settings).expect("create Jolt world");
        w.set_gravity(a3(self.gravity)).expect("gravity");
        // SAFETY: the settings belong to this live system and nothing steps it now; the
        // bindings change them the same way.
        unsafe {
            let ps = sys::PhysicsSystem_GetPhysicsSettings(w.as_raw()).cast_mut();
            sys::PhysicsSettings_set_mNumVelocitySteps(ps, self.opts.velocity_steps);
            sys::PhysicsSettings_set_mNumPositionSteps(ps, self.opts.position_steps);
        }
        w
    }

    /// The live Jolt world, creating it (or rebuilding it for new layers) as needed.
    fn ensure_world(&mut self) {
        if self.world.is_none() {
            self.world = Some(self.new_jolt_world());
            self.built_layers = self.layers.len();
        } else if self.layers.len() > self.built_layers {
            // A new collision group appeared: rebuild with a wider layer table.
            let snap = self.snapshot();
            self.restore(&snap);
        }
    }

    fn collider_shape(d: &ColliderDesc) -> JShape {
        let s = match &d.shape {
            Shape::Ball(r) => JShape::sphere(*r),
            Shape::Cuboid(h) => {
                // Jolt's default convex radius (5 cm) must fit inside the box.
                let r = jolt::DEFAULT_CONVEX_RADIUS.min(h.min_element() * 0.5);
                JShape::cuboid_with_convex_radius(a3(*h), r)
            }
            Shape::Capsule { half_h, r } => JShape::capsule(*half_h, *r),
            Shape::Cylinder { half_h, r } => {
                let cr = jolt::DEFAULT_CONVEX_RADIUS.min(half_h.min(*r) * 0.5);
                JShape::cylinder_with_convex_radius(*half_h, *r, cr)
            }
            Shape::ConvexHull(p) => {
                let pts: Vec<[f32; 3]> = p.iter().map(|v| v.to_array()).collect();
                JShape::convex_hull(&pts)
            }
            Shape::TriMesh { verts, idx } => {
                let pts: Vec<[f32; 3]> = verts.iter().map(|v| v.to_array()).collect();
                JShape::mesh(&pts, idx)
            }
            Shape::HeightField {
                rows,
                cols,
                heights,
                scale,
            } => {
                assert_eq!(rows, cols, "Jolt height fields are square");
                let n = *rows;
                let step = Vec3::new(scale.x / (n - 1) as f32, scale.y, scale.z / (n - 1) as f32);
                let offset = Vec3::new(-scale.x * 0.5, 0.0, -scale.z * 0.5);
                JShape::height_field(heights, n, a3(offset), a3(step))
            }
        };
        s.expect("valid Jolt shape")
    }

    fn body_shape(&self, slot: &BodySlot) -> JShape {
        let shapes: Vec<(JShape, Vec3, Quat)> = slot
            .colliders
            .iter()
            .map(|&c| {
                let d = &self.colliders[c as usize].as_ref().expect("collider").1;
                (Self::collider_shape(d), d.offset, d.rot)
            })
            .collect();
        if shapes.is_empty() {
            // A body with no colliders yet: a tiny sphere that collides with nothing.
            return JShape::sphere(0.01).expect("sphere");
        }
        let parts: Vec<CompoundPart<'_>> = shapes
            .iter()
            .map(|(s, o, r)| CompoundPart::new(s, a3(*o), a4(*r)))
            .collect();
        JShape::compound(&parts).expect("compound shape")
    }

    fn body_settings(&mut self, idx: u32) -> BodySettings {
        let slot = self.bodies[idx as usize].clone().expect("live body");
        let d = &slot.desc;
        let motion = match d.kind {
            BodyKind::Dynamic => Motion::Dynamic,
            BodyKind::Fixed => Motion::Static,
            BodyKind::Kinematic => Motion::Kinematic,
        };
        let first = slot.colliders.first().map(|&c| {
            self.colliders[c as usize]
                .as_ref()
                .expect("collider")
                .1
                .clone()
        });
        let groups = first
            .as_ref()
            .map_or(CollisionGroups::new(0, 0), |c| c.groups);
        let mut s = BodySettings::new(a3(d.pos), motion);
        s.rotation = a4(d.rot);
        s.layer = self.layer(groups);
        s.user_data = idx as u64;
        s.linear_velocity = a3(d.lin_vel);
        s.angular_velocity = a3(d.ang_vel);
        s.motion_quality = if d.ccd {
            MotionQuality::LinearCast
        } else {
            MotionQuality::Discrete
        };
        if let Some(c) = &first {
            s.friction = c.friction;
            s.restitution = c.restitution;
            s.sensor = c.sensor;
        }
        // Jolt's defaults clamp speeds (500 m/s, 0.25·60π rad/s) and damp slightly; the
        // trait has neither.
        s.linear_damping = 0.0;
        s.angular_damping = 0.0;
        s.max_linear_velocity = 1.0e4;
        s.max_angular_velocity = 1.0e4;
        if d.kind == BodyKind::Dynamic {
            s.mass = d.mass;
            if let (Some(m), []) = (d.mass, slot.colliders.as_slice()) {
                // No collider to spread the mass over: the shared value, not
                // the placeholder sphere's, which is 2,500 times smaller and
                // made the suspension chain diverge (FATE-114).
                let scale = if d.inertia_scale > 0.0 {
                    d.inertia_scale
                } else {
                    1.0
                };
                let i = colliderless_inertia(m) * scale;
                s.inertia = Some(Inertia::new(a3(Vec3::splat(i)), a4(Quat::IDENTITY)));
            } else if d.inertia_scale != 1.0
                && let (Some(m), [c]) = (d.mass, slot.colliders.as_slice())
            {
                let cd = &self.colliders[*c as usize].as_ref().expect("collider").1;
                if cd.offset == Vec3::ZERO
                    && let Some(i) = primitive_inertia(&cd.shape, m)
                {
                    s.inertia = Some(Inertia::new(a3(i * d.inertia_scale), a4(cd.rot)));
                }
            }
        }
        s
    }

    /// Creates every pending body, in handle order, and applies pending reshapes.
    fn flush(&mut self) {
        let pending = self
            .bodies
            .iter()
            .any(|b| b.as_ref().is_some_and(|b| b.id.is_none() || b.reshape));
        if !pending {
            self.ensure_world();
            return;
        }
        // Make sure every group in use has a layer before the world exists.
        for i in 0..self.bodies.len() {
            if let Some(Some(b)) = self.bodies.get(i)
                && let Some(&c) = b.colliders.first()
            {
                let g = self.colliders[c as usize]
                    .as_ref()
                    .expect("collider")
                    .1
                    .groups;
                self.layer(g);
            } else if self.bodies[i].is_some() {
                self.layer(CollisionGroups::new(0, 0));
            }
        }
        self.ensure_world();
        self.log.push(Op::Flush);
        for i in 0..self.bodies.len() {
            let Some(slot) = self.bodies[i].clone() else {
                continue;
            };
            if slot.id.is_some() && !slot.reshape {
                continue;
            }
            let shape = self.body_shape(&slot);
            if let Some(id) = &slot.id {
                let w = self.world.as_mut().expect("world");
                w.set_shape(id, &shape, Activation::Activate)
                    .expect("set_shape");
                if let Some(m) = slot.desc.mass
                    && slot.desc.kind == BodyKind::Dynamic
                {
                    w.set_mass(id, m).expect("set_mass");
                }
            } else {
                let settings = self.body_settings(i as u32);
                let id = self
                    .world
                    .as_ref()
                    .expect("world")
                    .add_body(&shape, settings)
                    .expect("add Jolt body");
                self.bodies[i].as_mut().expect("body").id = Some(id);
            }
            self.bodies[i].as_mut().expect("body").reshape = false;
        }
    }

    fn id(&self, h: BodyHandle) -> &BodyId {
        self.slot(h).id.as_ref().expect("flushed body")
    }

    fn w(&self) -> &World {
        self.world.as_ref().expect("world")
    }

    fn wm(&mut self) -> &mut World {
        self.world.as_mut().expect("world")
    }

    fn create_joint(&mut self, idx: u32) {
        let slot = self.joints[idx as usize].clone().expect("joint");
        let d = &slot.desc;
        let (a, b) = (self.id(d.a).clone(), self.id(d.b).clone());
        // Jolt's joint axis is X of the frame, as in Rapier: rotate the frames to put
        // X on the requested axis.
        let along = |axis: Vec3| Quat::from_rotation_arc(Vec3::X, axis.normalize_or(Vec3::X));
        let axis_rot = match d.kind {
            JointKind::Revolute { axis, .. } | JointKind::Prismatic { axis, .. } => along(axis),
            _ => Quat::IDENTITY,
        };
        let frames = [
            JointFrame::new(a3(d.anchor_a.pos), a4(d.anchor_a.rot * axis_rot)),
            JointFrame::new(a3(d.anchor_b.pos), a4(d.anchor_b.rot * axis_rot)),
        ];
        let pi = std::f32::consts::PI;
        let joint = match d.kind {
            JointKind::Fixed => Joint::Fixed,
            JointKind::Spherical => Joint::Point { anchor: [0.0; 3] },
            JointKind::Revolute { limits, .. } => {
                let (lo, hi) = limits.unwrap_or((-pi, pi));
                Joint::Hinge {
                    anchor: [0.0; 3],
                    axis: [1.0, 0.0, 0.0],
                    min_angle: lo,
                    max_angle: hi,
                }
            }
            JointKind::Prismatic { limits, .. } => {
                let (lo, hi) = limits.unwrap_or((-1.0e6, 1.0e6));
                Joint::Slider {
                    axis: [1.0, 0.0, 0.0],
                    min: lo,
                    max: hi,
                }
            }
            JointKind::Spring { rest, .. } => Joint::Distance {
                first: [0.0; 3],
                second: [0.0; 3],
                min: rest,
                max: rest,
            },
            JointKind::Distance { min, max } => Joint::Distance {
                first: [0.0; 3],
                second: [0.0; 3],
                min,
                max,
            },
        };
        let w = self.wm();
        let id = w
            .add_joint_with_frames(&a, Some(&b), frames, joint)
            .expect("add Jolt joint");
        if let JointKind::Spring {
            stiffness, damping, ..
        } = d.kind
        {
            w.set_joint_limit_spring(
                &id,
                JointAxis::Main,
                Spring::Stiffness { stiffness, damping },
            )
            .expect("spring");
        }
        if let Some(m) = d.motor {
            Self::apply_motor(w, &id, m.target_vel, m.max_force);
        }
        self.joints[idx as usize].as_mut().expect("joint").id = Some(id);
    }

    fn apply_motor(w: &mut World, id: &JointId, target: f32, max: f32) {
        w.set_joint_motor(id, JointAxis::Main, MotorMode::Velocity, Motor::new(max))
            .expect("motor");
        w.set_joint_target(id, jolt::JointTarget::Velocity(target))
            .expect("motor target");
    }

    fn remove_joint_inner(&mut self, idx: u32) {
        let Some(slot) = self.joints[idx as usize].take() else {
            return;
        };
        for b in [slot.desc.a.0, slot.desc.b.0] {
            if let Some(Some(bs)) = self.bodies.get_mut(b as usize) {
                bs.joints.retain(|&j| j != idx);
            }
        }
        if let (Some(id), Some(w)) = (slot.id, self.world.as_mut()) {
            w.remove_joint(&id);
        }
    }

    fn read_state(&self, h: BodyHandle) -> BodyState {
        let w = self.w();
        let id = self.id(h);
        let (p, r) = w.pose(id);
        BodyState {
            pos: v3(p),
            rot: q4(r),
            lin_vel: v3(w.linear_velocity(id)),
            ang_vel: v3(w.angular_velocity(id)),
            sleeping: !w.is_active(id),
        }
    }

    fn skip_mask(&self, f: &QueryFilter) -> u64 {
        let mut mask = 0u64;
        for (i, g) in self.layers.iter().enumerate() {
            let pass = g.memberships & f.groups.filter != 0 && f.groups.memberships & g.filter != 0;
            let sensor_skip = f.exclude_sensors && g.memberships & groups::SENSOR != 0;
            if !pass || sensor_skip {
                mask |= 1 << i;
            }
        }
        mask
    }

    fn hit_ids(&self, body: &BodyId, sub_shape: u32) -> (ColliderHandle, BodyHandle) {
        let idx = self.w().user_data(body) as u32;
        let slot = self.bodies[idx as usize].as_ref().expect("hit body");
        let part = self.w().part(body, sub_shape).unwrap_or(0) as usize;
        let c = slot.colliders.get(part).copied().unwrap_or(0);
        (ColliderHandle(c), BodyHandle(idx))
    }
}

/// Jolt state bytes through the raw recorder API.
mod recorder {
    use super::*;

    #[derive(Default)]
    pub(super) struct Buffer {
        pub bytes: Vec<u8>,
        pos: usize,
        failed: bool,
    }

    unsafe extern "C" fn read(data: *mut c_void, out: *mut c_void, count: u64) {
        // SAFETY: Jolt passes our buffer and room for `count` bytes.
        unsafe {
            let b = &mut *data.cast::<Buffer>();
            let n = count as usize;
            if b.pos + n <= b.bytes.len() {
                std::ptr::copy_nonoverlapping(b.bytes.as_ptr().add(b.pos), out.cast::<u8>(), n);
                b.pos += n;
            } else {
                b.failed = true;
            }
        }
    }
    unsafe extern "C" fn write(data: *mut c_void, bytes: *const c_void, count: u64) {
        // SAFETY: Jolt passes our buffer and `count` readable bytes.
        unsafe {
            if count > 0 {
                let s = std::slice::from_raw_parts(bytes.cast::<u8>(), count as usize);
                (*data.cast::<Buffer>()).bytes.extend_from_slice(s);
            }
        }
    }
    unsafe extern "C" fn failed(data: *mut c_void) -> bool {
        // SAFETY: Jolt passes our buffer.
        unsafe { (*data.cast::<Buffer>()).failed }
    }

    pub(super) fn save(w: &World) -> Vec<u8> {
        let mut b = Buffer::default();
        // SAFETY: the recorder only lives inside this block and the buffer outlives it.
        // `SaveState` only reads the physics system.
        unsafe {
            let rec = sys::StateRecorder_from_callbacks(
                std::ptr::from_mut(&mut b).cast(),
                &sys::StateRecorderCallbacks {
                    ReadBytes: read,
                    IsEOF: failed,
                    IsFailed: failed,
                    WriteBytes: write,
                },
            );
            sys::PhysicsSystem_SaveState(
                w.as_raw(),
                rec.as_ptr(),
                sys::EStateRecorderState::All,
                std::ptr::null(),
            );
        }
        b.bytes
    }

    pub(super) fn load(w: &mut World, bytes: &[u8]) -> bool {
        let mut b = Buffer {
            bytes: bytes.to_vec(),
            ..Buffer::default()
        };
        // SAFETY: as in `save`; the world has the same bodies and constraints, in the
        // same order, as the one that saved the bytes.
        unsafe {
            let rec = sys::StateRecorder_from_callbacks(
                std::ptr::from_mut(&mut b).cast(),
                &sys::StateRecorderCallbacks {
                    ReadBytes: read,
                    IsEOF: failed,
                    IsFailed: failed,
                    WriteBytes: write,
                },
            );
            sys::PhysicsSystem_RestoreState(w.as_raw(), rec.as_ptr(), std::ptr::null())
        }
    }
}

#[derive(Serialize, Deserialize)]
struct Snapshot {
    opts: JoltOptions,
    log: Vec<Op>,
    layers: Vec<CollisionGroups>,
    gravity: Vec3,
    state: Option<Vec<u8>>,
}

impl PhysicsWorld for JoltWorld {
    fn add_body(&mut self, d: &BodyDesc) -> BodyHandle {
        let idx = self.bodies.len() as u32;
        self.bodies.push(Some(BodySlot {
            desc: d.clone(),
            colliders: Vec::new(),
            joints: Vec::new(),
            id: None,
            reshape: false,
        }));
        self.log.push(Op::AddBody(d.clone()));
        BodyHandle(idx)
    }

    fn add_collider(&mut self, body: BodyHandle, d: &ColliderDesc) -> ColliderHandle {
        let idx = self.colliders.len() as u32;
        let _ = self.slot(body);
        self.layer(d.groups);
        self.colliders.push(Some((body.0, d.clone())));
        let slot = self.bodies[body.0 as usize].as_mut().expect("live body");
        slot.colliders.push(idx);
        if slot.id.is_some() {
            slot.reshape = true;
        }
        self.log.push(Op::AddCollider(body.0, d.clone()));
        ColliderHandle(idx)
    }

    fn remove_collider(&mut self, c: ColliderHandle) {
        let (body, _) = self.colliders[c.0 as usize]
            .take()
            .unwrap_or_else(|| panic!("dead or unknown collider {c:?}"));
        self.log.push(Op::RemoveCollider(c.0));
        let slot = self.bodies[body as usize].as_mut().expect("live body");
        slot.colliders.retain(|&i| i != c.0);
        if slot.id.is_some() {
            slot.reshape = true;
        }
    }

    fn set_body_mass(&mut self, b: BodyHandle, mass: f32) {
        self.log.push(Op::SetMass(b.0, mass));
        let slot = self.bodies[b.0 as usize]
            .as_mut()
            .unwrap_or_else(|| panic!("dead or unknown body {b:?}"));
        slot.desc.mass = Some(mass);
        if slot.id.is_some() {
            slot.reshape = true;
        }
    }

    fn add_joint(&mut self, d: &JointDesc) -> JointHandle {
        let idx = self.joints.len() as u32;
        let _ = (self.slot(d.a), self.slot(d.b));
        // Flush first, so the log records the flush before the joint (replay order).
        self.flush();
        self.log.push(Op::AddJoint(d.clone()));
        let motor_axis = matches!(
            d.kind,
            JointKind::Revolute { .. } | JointKind::Prismatic { .. }
        );
        self.joints.push(Some(JointSlot {
            desc: d.clone(),
            id: None,
            motor_axis,
        }));
        for b in [d.a, d.b] {
            self.bodies[b.0 as usize]
                .as_mut()
                .expect("body")
                .joints
                .push(idx);
        }
        self.create_joint(idx);
        JointHandle(idx)
    }

    fn remove_body(&mut self, h: BodyHandle) {
        let slot = self.bodies[h.0 as usize]
            .clone()
            .unwrap_or_else(|| panic!("dead or unknown body {h:?}"));
        self.log.push(Op::RemoveBody(h.0));
        for j in slot.joints.clone() {
            self.remove_joint_inner(j);
        }
        for c in &slot.colliders {
            self.colliders[*c as usize] = None;
        }
        if let (Some(id), Some(w)) = (&slot.id, self.world.as_mut()) {
            w.remove(id);
        }
        self.bodies[h.0 as usize] = None;
    }

    fn remove_joint(&mut self, h: JointHandle) {
        assert!(self.joint_exists(h), "dead or unknown joint {h:?}");
        self.log.push(Op::RemoveJoint(h.0));
        self.remove_joint_inner(h.0);
    }

    fn body_exists(&self, h: BodyHandle) -> bool {
        matches!(self.bodies.get(h.0 as usize), Some(Some(_)))
    }

    fn joint_exists(&self, h: JointHandle) -> bool {
        matches!(self.joints.get(h.0 as usize), Some(Some(_)))
    }

    fn set_motor(&mut self, j: JointHandle, target_vel: f32, max_torque: f32) {
        let slot = self.joints[j.0 as usize]
            .clone()
            .unwrap_or_else(|| panic!("dead or unknown joint {j:?}"));
        assert!(slot.motor_axis, "joint {j:?} has no motor axis");
        self.log.push(Op::SetMotor(j.0, target_vel, max_torque));
        let id = slot.id.expect("joint");
        Self::apply_motor(self.wm(), &id, target_vel, max_torque);
    }

    fn set_spring(&mut self, j: JointHandle, rest: f32, stiffness: f32, damping: f32) {
        let slot = self.joints[j.0 as usize]
            .clone()
            .unwrap_or_else(|| panic!("dead or unknown joint {j:?}"));
        assert!(
            matches!(slot.desc.kind, JointKind::Spring { .. }),
            "joint {j:?} is not a spring"
        );
        self.log.push(Op::SetSpring(j.0, rest, stiffness, damping));
        let id = slot.id.expect("joint");
        let w = self.wm();
        w.set_joint_limits(
            &id,
            JointAxis::Main,
            jolt::JointLimits {
                min: rest,
                max: rest,
            },
        )
        .expect("spring rest");
        w.set_joint_limit_spring(
            &id,
            JointAxis::Main,
            Spring::Stiffness { stiffness, damping },
        )
        .expect("spring");
    }

    fn apply_force_at(&mut self, b: BodyHandle, f: Vec3, point: Vec3) {
        self.flush();
        let id = self.id(b).clone();
        self.wm()
            .add_force_at_point(&id, a3(f), a3(point))
            .expect("force");
    }

    fn apply_torque(&mut self, b: BodyHandle, t: Vec3) {
        self.flush();
        let id = self.id(b).clone();
        self.wm().add_torque(&id, a3(t)).expect("torque");
    }

    fn body_state(&self, b: BodyHandle) -> BodyState {
        let slot = self.slot(b);
        if slot.id.is_none() {
            let d = &slot.desc;
            return BodyState {
                pos: d.pos,
                rot: d.rot,
                lin_vel: d.lin_vel,
                ang_vel: d.ang_vel,
                sleeping: false,
            };
        }
        self.read_state(b)
    }

    fn set_body_state(&mut self, b: BodyHandle, s: &BodyState) {
        if self.slot(b).id.is_none() {
            let d = &mut self.bodies[b.0 as usize].as_mut().expect("body").desc;
            d.pos = s.pos;
            d.rot = s.rot;
            d.lin_vel = s.lin_vel;
            d.ang_vel = s.ang_vel;
            return;
        }
        let id = self.id(b).clone();
        let kind = self.slot(b).desc.kind;
        let w = self.wm();
        let act = if s.sleeping {
            Activation::DontActivate
        } else {
            Activation::Activate
        };
        w.set_pose(&id, a3(s.pos), a4(s.rot), act).expect("pose");
        if kind != BodyKind::Fixed {
            w.set_velocities(&id, a3(s.lin_vel), a3(s.ang_vel))
                .expect("velocities");
        }
        if s.sleeping {
            w.deactivate(&id);
        }
    }

    fn shift_origin(&mut self, offset: Vec3) {
        for i in 0..self.bodies.len() {
            let Some(slot) = self.bodies[i].as_mut() else {
                continue;
            };
            if slot.id.is_none() {
                // Not created yet: move its description.
                slot.desc.pos -= offset;
                continue;
            }
            let id = slot.id.clone().expect("created body");
            let w = self.world.as_ref().expect("world");
            let (p, r) = w.pose(&id);
            w.set_pose(&id, a3(v3(p) - offset), r, Activation::DontActivate)
                .expect("shift pose");
        }
    }

    fn step(&mut self, cfg: &StepConfig, events: &mut Vec<PhysicsEvent>) {
        self.flush();
        if self.gravity != cfg.gravity {
            self.gravity = cfg.gravity;
            let g = a3(cfg.gravity);
            self.wm().set_gravity(g).expect("gravity");
        }
        let substeps = cfg.substeps.max(1) as u16;
        self.wm()
            .step_with_substeps(cfg.dt, substeps)
            .expect("Jolt step");
        // Breakable joints: linear impulse of the last collision step, in handle order.
        let mut broken = Vec::new();
        for (i, slot) in self.joints.iter().enumerate() {
            let Some(slot) = slot else { continue };
            let (Some(limit), Some(id)) = (slot.desc.break_impulse, &slot.id) else {
                continue;
            };
            if let Some(imp) = self.w().joint_impulse(id)
                && imp.linear > limit
            {
                broken.push((i as u32, imp.linear));
            }
        }
        for (i, impulse) in broken {
            self.log.push(Op::RemoveJoint(i));
            self.remove_joint_inner(i);
            events.push(PhysicsEvent::JointBroken {
                joint: JointHandle(i),
                impulse,
            });
        }
    }

    fn raycast(&self, origin: Vec3, dir: Vec3, max: f32, filter: QueryFilter) -> Option<RayHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO || self.world.is_none() {
            return None;
        }
        let w = self.w();
        let mut q = w.query().skip_object_layers(self.skip_mask(&filter));
        let excluded;
        if let Some(b) = filter.exclude_body
            && let Some(id) = self.slot(b).id.as_ref()
        {
            excluded = id.clone();
            q = q.exclude(&excluded);
        }
        let hit = q.cast_ray(a3(origin), a3(dir * max))?;
        let (collider, body) = self.hit_ids(&hit.body, hit.sub_shape);
        let toi = hit.fraction * max;
        Some(RayHit {
            collider,
            body,
            toi,
            point: origin + dir * toi,
            normal: hit.normal.map_or(Vec3::ZERO, v3),
        })
    }

    fn shape_cast(
        &self,
        shape: &Shape,
        pos: Vec3,
        rot: Quat,
        dir: Vec3,
        max: f32,
        filter: QueryFilter,
    ) -> Option<ShapeHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO || self.world.is_none() {
            return None;
        }
        let s = Self::collider_shape(&ColliderDesc::new(shape.clone()));
        let w = self.w();
        let mut q = w
            .query()
            .skip_object_layers(self.skip_mask(&filter))
            .rotation(a4(rot));
        let excluded;
        if let Some(b) = filter.exclude_body
            && let Some(id) = self.slot(b).id.as_ref()
        {
            excluded = id.clone();
            q = q.exclude(&excluded);
        }
        let hit = q.cast_shape(&s, a3(pos), a3(dir * max))?;
        let (collider, body) = self.hit_ids(&hit.body, hit.sub_shape);
        let n = v3(hit.penetration_axis).normalize_or_zero();
        Some(ShapeHit {
            collider,
            body,
            toi: hit.fraction * max,
            point: v3(hit.point_on_body),
            normal: -n,
        })
    }

    fn snapshot(&self) -> Vec<u8> {
        let state = self.world.as_ref().map(recorder::save);
        let snap = Snapshot {
            opts: self.opts,
            log: self.log.clone(),
            layers: self.layers.clone(),
            gravity: self.gravity,
            state,
        };
        bincode::serde::encode_to_vec(&snap, bincode::config::standard()).expect("snapshot")
    }

    fn restore(&mut self, bytes: &[u8]) {
        let (snap, _): (Snapshot, usize) =
            bincode::serde::decode_from_slice(bytes, bincode::config::standard())
                .expect("corrupt physics snapshot");
        // Replay the structure into a fresh world with the snapshot's full layer table.
        let mut fresh = JoltWorld::with_options(snap.opts);
        fresh.layers = snap.layers.clone();
        fresh.gravity = snap.gravity;
        for op in &snap.log {
            match op {
                Op::AddBody(d) => {
                    fresh.add_body(d);
                }
                Op::AddCollider(b, d) => {
                    fresh.add_collider(BodyHandle(*b), d);
                }
                Op::AddJoint(d) => {
                    fresh.add_joint(d);
                }
                Op::RemoveBody(b) => fresh.remove_body(BodyHandle(*b)),
                Op::RemoveJoint(j) => {
                    fresh.log.push(Op::RemoveJoint(*j));
                    fresh.remove_joint_inner(*j);
                }
                Op::SetMotor(j, t, m) => fresh.set_motor(JointHandle(*j), *t, *m),
                Op::SetSpring(j, r, k, c) => fresh.set_spring(JointHandle(*j), *r, *k, *c),
                Op::RemoveCollider(c) => fresh.remove_collider(ColliderHandle(*c)),
                Op::SetMass(b, m) => fresh.set_body_mass(BodyHandle(*b), *m),
                Op::Flush => fresh.flush(),
            }
        }
        // The replayed log must match exactly (flushes included) for Jolt's state to apply.
        fresh.log = snap.log.clone();
        if let Some(state) = &snap.state {
            // Bodies still pending at snapshot time stay pending: the saved state
            // only covers bodies Jolt had created.
            if fresh.world.is_none() {
                fresh.world = Some(fresh.new_jolt_world());
                fresh.built_layers = fresh.layers.len();
            }
            let ok = recorder::load(fresh.world.as_mut().expect("world"), state);
            assert!(ok, "Jolt rejected the snapshot state");
        }
        *self = fresh;
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        for (i, slot) in self.bodies.iter().enumerate() {
            if slot.is_some() {
                let b = BodyHandle(i as u32);
                h.body(b, &self.body_state(b));
            }
        }
        h.finish()
    }
}
