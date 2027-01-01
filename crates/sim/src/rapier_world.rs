//! [`PhysicsWorld`] backend over Rapier (`rapier` feature, on by default).
//!
//! Rapier 0.36 runs with `enhanced-determinism`. Each tick is split into
//! `StepConfig::substeps` full pipeline steps of `dt / substeps`, with breakable
//! joints checked after every one (spec 06a §3). [`RapierOptions`] can switch to
//! Rapier's internal solver substeps instead, which is cheaper but checks breaks
//! once per tick; FATE-13 measures both.

use std::sync::Mutex;

use glam::{Quat, Vec3};
use rapier3d::parry::query::ShapeCastOptions;
use rapier3d::parry::utils::Array2;
use rapier3d::pipeline::PhysicsWorld as RWorld;
use rapier3d::prelude as r;
use serde::{Deserialize, Serialize};

use crate::hash::StateHasher;
use crate::types::*;
use crate::world::PhysicsWorld;

// The workspace pins the same glam as rapier's glamx, so engine and wrapper
// share `Vec3` and `Quat` and nothing is converted at the seam.
#[inline]
fn pose(pos: Vec3, rot: Quat) -> r::Pose {
    r::Pose::from_parts(pos, rot)
}

/// Tuning knobs specific to the Rapier backend.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RapierOptions {
    /// Solver iterations inside each substep. Rapier's TGS-soft solver wants 1
    /// when the tick is already split into small substeps.
    pub solver_iterations: usize,
    /// Run one pipeline step per tick and let Rapier substep internally
    /// (`num_solver_iterations = substeps * solver_iterations`). Collision
    /// detection then runs once per tick, and breakable joints are checked once
    /// per tick instead of once per substep.
    pub internal_substeps: bool,
    /// Number of outer pipeline steps per tick (`0` = `cfg.substeps`, or `1`
    /// when `internal_substeps` is true). When `outer < cfg.substeps`, each
    /// outer step runs `(cfg.substeps / outer) * solver_iterations` internal
    /// solver iterations so total substeps per tick stays `cfg.substeps`.
    pub outer_substeps: u32,
    /// Warm-start impulse-joint constraints across substeps.
    pub warmstart_joints: bool,
    /// Number of internal PGS velocity iterations per solver iteration.
    pub pgs_iterations: usize,
    /// Number of internal stabilization iterations per solver iteration.
    pub stabilization_iterations: usize,
}

impl Default for RapierOptions {
    fn default() -> Self {
        Self {
            solver_iterations: 1,
            internal_substeps: false,
            outer_substeps: 2,
            warmstart_joints: true,
            pgs_iterations: 6,
            stabilization_iterations: 3,
        }
    }
}

/// Which rapier joint set holds a joint.
#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
enum JointRef {
    Impulse(r::ImpulseJointHandle),
    Multibody(r::MultibodyJointHandle),
}

/// The joint's motorised axis.
#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
enum MotorAxis {
    Ang,
    Lin,
}

impl MotorAxis {
    fn axis(self) -> r::JointAxis {
        match self {
            MotorAxis::Ang => r::JointAxis::AngX,
            MotorAxis::Lin => r::JointAxis::LinX,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct BodySlot {
    rb: r::RigidBodyHandle,
    mass: Option<f32>,
    inertia_scale: f32,
    /// Centre-of-mass override, body-local (FATE-109).
    #[serde(default)]
    com: Option<Vec3>,
    /// Mass properties accumulated from the colliders' densities.
    base: r::MassProperties,
    colliders: Vec<u32>,
    joints: Vec<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct ColliderSlot {
    co: r::ColliderHandle,
    body: u32,
    contact_event_impulse: Option<f32>,
    /// Density for the body's mass distribution (FATE-32: rebuilt when a
    /// collider is removed).
    #[serde(default)]
    density: f32,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct JointSlot {
    j: JointRef,
    a: u32,
    b: u32,
    break_impulse: Option<f32>,
    /// The break window, s, and the windowed impulse so far, N·s.
    #[serde(default)]
    break_window: Option<f32>,
    #[serde(default)]
    break_sum: f32,
    motor_axis: Option<MotorAxis>,
}

/// Wrapper state that rides along with rapier's in snapshots.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
struct Tables {
    bodies: Vec<Option<BodySlot>>,
    colliders: Vec<Option<ColliderSlot>>,
    joints: Vec<Option<JointSlot>>,
    /// Bodies with user forces to clear after the step, deduplicated, in order of first use.
    forced: Vec<u32>,
    /// Indices of live breakable impulse joints, in handle order.
    breakable: Vec<u32>,
    /// Number of live colliders requesting contact force events.
    contact_event_colliders: u32,
    /// Number of live bodies with CCD enabled.
    ccd_bodies: u32,
    /// Ray springs for the next step (FATE-113).
    #[serde(default)]
    ray_springs: Vec<RaySpring>,
    /// What each did in the last outer substep.
    #[serde(default)]
    ray_out: Vec<RaySpringOut>,
}

#[derive(Serialize)]
struct SnapshotRef<'a> {
    world: &'a RWorld,
    tables: &'a Tables,
    opts: &'a RapierOptions,
}

#[derive(Deserialize)]
struct SnapshotOwned {
    world: RWorld,
    tables: Tables,
    opts: RapierOptions,
}

/// In-memory physics snapshot for local client prediction rewind (FATE-57/63).
///
/// Clones the simulation state and handle tables directly in RAM while sharing
/// immutable collider geometry (`SharedShape` / terrain `TriMesh` BVHs) via
/// `Arc`, avoiding bincode serialisation of terrain meshes on every rewind
/// checkpoint.
#[derive(Clone)]
pub struct RapierRewind {
    gravity: r::Vector,
    integration_parameters: r::IntegrationParameters,
    islands: r::IslandManager,
    broad_phase: r::BroadPhaseBvh,
    narrow_phase: r::NarrowPhase,
    bodies: r::RigidBodySet,
    colliders: r::ColliderSet,
    impulse_joints: r::ImpulseJointSet,
    multibody_joints: r::MultibodyJointSet,
    soft_bodies: r::SoftBodySet,
    tables: Tables,
    opts: RapierOptions,
}

impl std::fmt::Debug for RapierRewind {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("RapierRewind")
            .field("bodies", &self.bodies.len())
            .field("colliders", &self.colliders.len())
            .field("impulse_joints", &self.impulse_joints.len())
            .finish()
    }
}

impl RapierRewind {
    /// Approximate heap bytes owned by this snapshot (excluding shared
    /// `SharedShape` / terrain `TriMesh` buffers held by `Arc`).
    pub fn approx_bytes(&self) -> usize {
        self.bodies.len() * std::mem::size_of::<r::RigidBody>()
            + self.colliders.len() * std::mem::size_of::<r::Collider>()
            + self.impulse_joints.len() * std::mem::size_of::<r::ImpulseJoint>()
            + self.tables.bodies.len() * 64
            + self.tables.colliders.len() * 24
            + self.tables.joints.len() * 48
    }
}

/// Velocity-motor gain. The motor is a stiff velocity constraint clamped by `max_force`.
const MOTOR_DAMPING: f32 = 1.0e4;

/// The Rapier implementation of [`PhysicsWorld`].
pub struct RapierWorld {
    w: RWorld,
    t: Tables,
    opts: RapierOptions,
}

impl Default for RapierWorld {
    fn default() -> Self {
        Self::new()
    }
}

impl RapierWorld {
    /// Captures an in-memory rewind snapshot without serialising collider
    /// geometry (terrain `TriMesh` shapes are shared by `Arc`).
    pub fn rewind_save(&self) -> RapierRewind {
        RapierRewind {
            gravity: self.w.gravity,
            integration_parameters: self.w.integration_parameters,
            islands: self.w.islands.clone(),
            broad_phase: self.w.broad_phase.clone(),
            narrow_phase: self.w.narrow_phase.clone(),
            bodies: self.w.bodies.clone(),
            colliders: self.w.colliders.clone(),
            impulse_joints: self.w.impulse_joints.clone(),
            multibody_joints: self.w.multibody_joints.clone(),
            soft_bodies: self.w.soft_bodies.clone(),
            tables: self.t.clone(),
            opts: self.opts,
        }
    }

    /// Restores a snapshot captured by [`Self::rewind_save`].
    pub fn rewind_restore(&mut self, snap: &RapierRewind) {
        self.w.gravity = snap.gravity;
        self.w.integration_parameters = snap.integration_parameters;
        self.w.islands.clone_from(&snap.islands);
        self.w.broad_phase.clone_from(&snap.broad_phase);
        self.w.narrow_phase.clone_from(&snap.narrow_phase);
        self.w.bodies.clone_from(&snap.bodies);
        self.w.colliders.clone_from(&snap.colliders);
        self.w.impulse_joints.clone_from(&snap.impulse_joints);
        self.w.multibody_joints.clone_from(&snap.multibody_joints);
        self.w.soft_bodies.clone_from(&snap.soft_bodies);
        self.t.clone_from(&snap.tables);
        self.opts = snap.opts;
    }

    /// `add_collider` with the engine shape already built.
    fn add_collider_with(
        &mut self,
        body: BodyHandle,
        d: &ColliderDesc,
        shape: r::SharedShape,
    ) -> ColliderHandle {
        let idx = self.t.colliders.len() as u32;
        let local = pose(d.offset, d.rot);
        let dynamic = self.rb(body).is_dynamic();
        if dynamic && !d.sensor {
            let mp = shape.mass_properties(d.density).transform_by(&local);
            let slot = self.t.bodies[body.0 as usize].as_mut().expect("live body");
            slot.base += mp;
        }
        let mut events = r::ActiveEvents::empty();
        if d.contact_event_impulse.is_some() {
            events |= r::ActiveEvents::CONTACT_FORCE_EVENTS;
            self.t.contact_event_colliders += 1;
        }
        let co = r::ColliderBuilder::new(shape)
            .position(local)
            .friction(d.friction)
            .friction_combine_rule(match d.friction_combine {
                FrictionCombine::Average => r::CoefficientCombineRule::Average,
                FrictionCombine::Min => r::CoefficientCombineRule::Min,
                FrictionCombine::Multiply => r::CoefficientCombineRule::Multiply,
                FrictionCombine::Max => r::CoefficientCombineRule::Max,
            })
            .restitution(d.restitution)
            // Mass comes from `apply_mass`, not from rapier's density.
            .density(0.0)
            .collision_groups(Self::groups(d.groups))
            .sensor(d.sensor)
            .active_events(events)
            .contact_force_event_threshold(0.0)
            .user_data(((body.0 as u128) << 32) | idx as u128)
            .build();
        let rb = self.body(body).rb;
        let co = self.w.insert_collider(co, Some(rb));
        self.t.colliders.push(Some(ColliderSlot {
            co,
            body: body.0,
            contact_event_impulse: d.contact_event_impulse,
            density: d.density,
        }));
        self.t.bodies[body.0 as usize]
            .as_mut()
            .expect("live body")
            .colliders
            .push(idx);
        if dynamic {
            self.apply_mass(body);
        }
        ColliderHandle(idx)
    }

    /// An empty world with default options.
    pub fn new() -> Self {
        Self::with_options(RapierOptions::default())
    }

    /// An empty world with explicit backend options.
    pub fn with_options(opts: RapierOptions) -> Self {
        Self {
            w: RWorld::new(),
            t: Tables::default(),
            opts,
        }
    }

    /// The backend options.
    pub fn options(&self) -> RapierOptions {
        self.opts
    }

    /// Direct access to the rapier world, for benchmarks and debugging only.
    /// Game code must go through [`PhysicsWorld`].
    pub fn raw(&self) -> &RWorld {
        &self.w
    }

    fn body(&self, h: BodyHandle) -> &BodySlot {
        self.t
            .bodies
            .get(h.0 as usize)
            .and_then(Option::as_ref)
            .unwrap_or_else(|| panic!("dead or unknown body {h:?}"))
    }

    fn joint(&self, h: JointHandle) -> &JointSlot {
        self.t
            .joints
            .get(h.0 as usize)
            .and_then(Option::as_ref)
            .unwrap_or_else(|| panic!("dead or unknown joint {h:?}"))
    }

    fn rb(&self, h: BodyHandle) -> &r::RigidBody {
        &self.w.bodies[self.body(h).rb]
    }

    fn rb_mut(&mut self, h: BodyHandle) -> &mut r::RigidBody {
        let rb = self.body(h).rb;
        &mut self.w.bodies[rb]
    }

    /// Recomputes a dynamic body's mass properties from its colliders, the mass
    /// override and the inertia scale.
    fn apply_mass(&mut self, h: BodyHandle) {
        let slot = self.body(h).clone();
        let mut mp = slot.base;
        if let Some(m) = slot.mass {
            if mp.mass() > 0.0 {
                mp.set_mass(m, true);
            } else {
                // No volume to distribute the mass over.
                let i = colliderless_inertia(m);
                mp = r::MassProperties::new(Vec3::ZERO, m, Vec3::splat(i));
            }
        }
        if slot.inertia_scale != 1.0 && slot.inertia_scale > 0.0 {
            mp.inv_principal_inertia /= slot.inertia_scale;
        }
        if let Some(c) = slot.com {
            mp.local_com = c;
        }
        self.w.bodies[slot.rb].set_additional_mass_properties(mp, true);
    }

    pub(crate) fn shared_shape(shape: &Shape) -> r::SharedShape {
        match shape {
            Shape::Ball(radius) => r::SharedShape::ball(*radius),
            Shape::Cuboid(h) => r::SharedShape::cuboid(h.x, h.y, h.z),
            Shape::Capsule { half_h, r } => r::SharedShape::capsule_y(*half_h, *r),
            Shape::Cylinder { half_h, r } => r::SharedShape::cylinder(*half_h, *r),
            Shape::ConvexHull(pts) => {
                r::SharedShape::convex_hull(pts).expect("degenerate convex hull")
            }
            Shape::TriMesh { verts, idx } => {
                r::SharedShape::trimesh(verts.clone(), idx.clone()).expect("invalid trimesh")
            }
            Shape::HeightField {
                rows,
                cols,
                heights,
                scale,
            } => {
                let (rows, cols) = (*rows as usize, *cols as usize);
                assert_eq!(heights.len(), rows * cols, "heightfield size mismatch");
                // Parry stores heights column-major with rows along Z.
                let mut data = Vec::with_capacity(rows * cols);
                for c in 0..cols {
                    for row in 0..rows {
                        data.push(heights[row * cols + c]);
                    }
                }
                // Internal-edge fixing: without it, wheels rolling over the
                // shared edges of flat triangles get small vertical kicks.
                r::SharedShape::heightfield_with_flags(
                    Array2::new(rows, cols, data),
                    *scale,
                    r::HeightFieldFlags::FIX_INTERNAL_EDGES,
                )
            }
        }
    }

    fn groups(g: CollisionGroups) -> r::InteractionGroups {
        r::InteractionGroups::new(
            r::Group::from_bits_retain(g.memberships),
            r::Group::from_bits_retain(g.filter),
            r::InteractionTestMode::And,
        )
    }

    /// Builds the rapier joint description.
    fn generic_joint(d: &JointDesc) -> (r::GenericJoint, Option<MotorAxis>) {
        use r::JointAxesMask as M;
        use r::JointAxis as A;

        // Rapier uses the frame's X axis as the joint axis: rotate each anchor
        // frame so that X lines up with the requested axis.
        let along = |axis: Vec3| -> Quat {
            let axis = axis.normalize_or(Vec3::X);
            Quat::from_rotation_arc(Vec3::X, axis)
        };
        let (locked, axis_rot, motor_axis) = match d.kind {
            JointKind::Fixed => (M::LOCKED_FIXED_AXES, Quat::IDENTITY, None),
            JointKind::Revolute { axis, .. } => {
                (M::LOCKED_REVOLUTE_AXES, along(axis), Some(MotorAxis::Ang))
            }
            JointKind::Prismatic { axis, .. } => {
                (M::LOCKED_PRISMATIC_AXES, along(axis), Some(MotorAxis::Lin))
            }
            JointKind::Spherical => (M::LOCKED_SPHERICAL_AXES, Quat::IDENTITY, None),
            JointKind::Spring { .. } | JointKind::Distance { .. } => {
                (M::empty(), Quat::IDENTITY, None)
            }
        };
        let f1 = pose(d.anchor_a.pos, d.anchor_a.rot * axis_rot);
        let f2 = pose(d.anchor_b.pos, d.anchor_b.rot * axis_rot);
        let mut b = r::GenericJointBuilder::new(locked)
            .local_frame1(f1)
            .local_frame2(f2)
            .contacts_enabled(d.contacts);
        match d.kind {
            JointKind::Revolute {
                limits: Some((lo, hi)),
                ..
            } => b = b.limits(A::AngX, [lo, hi]),
            JointKind::Prismatic {
                limits: Some((lo, hi)),
                ..
            } => b = b.limits(A::LinX, [lo, hi]),
            JointKind::Spring {
                rest,
                stiffness,
                damping,
            } => {
                b = b
                    .coupled_axes(M::LIN_AXES)
                    .motor_position(A::LinX, rest, stiffness, damping)
                    .motor_model(A::LinX, r::MotorModel::ForceBased);
            }
            JointKind::Distance { min, max } => {
                b = b.coupled_axes(M::LIN_AXES).limits(A::LinX, [min, max]);
            }
            _ => {}
        }
        let motor_axis = if d.motor.is_some() { motor_axis } else { None };
        if let (Some(m), Some(ax)) = (d.motor, motor_axis) {
            b = b
                .motor_model(ax.axis(), r::MotorModel::ForceBased)
                .motor_velocity(ax.axis(), m.target_vel, MOTOR_DAMPING)
                .motor_max_force(ax.axis(), m.max_force);
        }
        let motor_axis = motor_axis.or(match d.kind {
            JointKind::Revolute { .. } => Some(MotorAxis::Ang),
            JointKind::Prismatic { .. } => Some(MotorAxis::Lin),
            _ => None,
        });
        (b.build(), motor_axis)
    }

    fn generic_joint_mut(&mut self, j: JointRef) -> Option<&mut r::GenericJoint> {
        match j {
            JointRef::Impulse(h) => self.w.impulse_joints.get_mut(h, true).map(|j| &mut j.data),
            JointRef::Multibody(h) => self
                .w
                .multibody_joints
                .get_mut(h)
                .map(|(mb, link)| &mut mb.link_mut(link).expect("multibody link").joint.data),
        }
    }

    fn remove_joint_inner(&mut self, idx: u32) {
        let Some(slot) = self.t.joints[idx as usize].take() else {
            return;
        };
        for b in [slot.a, slot.b] {
            if let Some(Some(bs)) = self.t.bodies.get_mut(b as usize) {
                bs.joints.retain(|&j| j != idx);
            }
        }
        if slot.break_impulse.is_some() {
            self.t.breakable.retain(|&j| j != idx);
        }
        match slot.j {
            JointRef::Impulse(h) => {
                self.w.impulse_joints.remove(h, true);
            }
            JointRef::Multibody(h) => self.w.remove_multibody_joint(h),
        }
    }

    /// Casts each ray spring and adds its force to its body for one outer
    /// substep (FATE-113); returns what to take back off after it.
    ///
    /// The force goes through the body's centre of mass (the wheel's centre),
    /// so taking it back off later leaves no torque behind as the body moves.
    ///
    /// A spring with an `origin` off the body's (a chassis corner, §20) acts
    /// there: the torque it adds is kept and taken back off exactly.
    fn push_ray_springs(&mut self) -> Vec<(BodyHandle, Vec3, Vec3)> {
        let springs = std::mem::take(&mut self.t.ray_springs);
        let mut pushed = Vec::with_capacity(springs.len());
        self.t.ray_out.clear();
        for s in &springs {
            let mut out = RaySpringOut::default();
            if self.body_exists(s.body) {
                let b = self.body_state(s.body);
                let at = b.pos + b.rot * s.origin;
                if let Some(hit) = self
                    .raycast(at, s.dir, s.length, s.filter)
                    .filter(|h| h.toi > 0.0)
                {
                    let c = (s.length - hit.toi).min(s.max_compression);
                    let point_vel = if s.origin == Vec3::ZERO {
                        b.lin_vel
                    } else {
                        b.lin_vel + b.ang_vel.cross(at - self.rb(s.body).center_of_mass())
                    };
                    let v = -point_vel.dot(hit.normal);
                    let f = (s.stiffness * c + s.damping * v).max(0.0);
                    if f > 0.0 {
                        let force = hit.normal * f;
                        let torque = if s.origin == Vec3::ZERO {
                            Vec3::ZERO
                        } else {
                            (at - self.rb(s.body).center_of_mass()).cross(force)
                        };
                        let rb = self.rb_mut(s.body);
                        rb.add_force(force, true);
                        if torque != Vec3::ZERO {
                            rb.add_torque(torque, true);
                        }
                        pushed.push((s.body, force, torque));
                    }
                    out = RaySpringOut {
                        compression: c,
                        force: f,
                    };
                }
            }
            self.t.ray_out.push(out);
        }
        self.t.ray_springs = springs;
        pushed
    }

    /// Takes the ray springs' forces back off after the substep.
    fn pull_ray_springs(&mut self, pushed: &[(BodyHandle, Vec3, Vec3)]) {
        for &(b, f, t) in pushed {
            if self.body_exists(b) {
                let rb = self.rb_mut(b);
                rb.add_force(-f, true);
                if t != Vec3::ZERO {
                    rb.add_torque(-t, true);
                }
            }
        }
    }

    /// Adds ray springs after those [`PhysicsWorld::set_ray_springs`] set
    /// this tick (§20: a low-tier chassis's corners); returns the index of
    /// the first in [`PhysicsWorld::ray_spring_out`].
    pub fn add_ray_springs(&mut self, springs: &[RaySpring]) -> usize {
        let at = self.t.ray_springs.len();
        self.t.ray_springs.extend_from_slice(springs);
        at
    }

    /// A body's centre of mass, world space: where `BodyState::lin_vel` is
    /// measured, so a point's velocity is `lin_vel + ang_vel × (p − com)`.
    pub fn body_com(&self, b: BodyHandle) -> Vec3 {
        self.rb(b).center_of_mass()
    }

    /// A dynamic body's mass and centre-of-mass overrides (body-local), as
    /// [`Self::set_body_mass_com`] takes them back.
    pub fn body_mass_com(&self, b: BodyHandle) -> (Option<f32>, Option<Vec3>) {
        let s = self.body(b);
        (s.mass, s.com)
    }

    /// Overrides a dynamic body's mass and its centre of mass (body-local;
    /// `None` takes the colliders' own), keeping the shape of its inertia
    /// (§20: a low-tier chassis carries the whole vehicle).
    pub fn set_body_mass_com(&mut self, b: BodyHandle, mass: Option<f32>, com: Option<Vec3>) {
        let slot = self.t.bodies[b.0 as usize]
            .as_mut()
            .unwrap_or_else(|| panic!("dead or unknown body {b:?}"));
        slot.mass = mass;
        slot.com = com;
        if self.rb(b).is_dynamic() {
            self.apply_mass(b);
        }
    }

    /// Whether a body takes part in the simulation (§20 LOD tiers).
    pub fn body_enabled(&self, b: BodyHandle) -> bool {
        self.rb(b).is_enabled()
    }

    /// Takes a body out of the simulation, or puts it back (§20 LOD tiers).
    /// A disabled body keeps its handle, its colliders and its state, but is
    /// not integrated and touches nothing; [`PhysicsWorld::body_state`] and
    /// [`PhysicsWorld::set_body_state`] still work, so readers of a vehicle's
    /// part bodies need no special case.
    pub fn set_body_enabled(&mut self, b: BodyHandle, enabled: bool) {
        self.rb_mut(b).set_enabled(enabled);
    }

    /// The live bodies that forces move, in handle order.
    pub fn dynamic_bodies(&self) -> Vec<BodyHandle> {
        (0..self.t.bodies.len() as u32)
            .map(BodyHandle)
            .filter(|b| self.body_exists(*b) && self.rb(*b).is_dynamic())
            .collect()
    }

    /// Makes a body kinematic (moved only by [`RapierWorld::set_kinematic_pose`]
    /// and [`PhysicsWorld::set_body_state`], pushing what it touches as if it
    /// had infinite mass) or dynamic again. A networked client's stand-in for
    /// another vehicle is kinematic while it drives into the own one
    /// (FATE-57).
    pub fn set_body_kinematic(&mut self, b: BodyHandle, kinematic: bool) {
        let rb = self.rb_mut(b);
        if rb.is_kinematic() == kinematic {
            return;
        }
        let kind = if kinematic {
            r::RigidBodyType::KinematicPositionBased
        } else {
            r::RigidBodyType::Dynamic
        };
        rb.set_body_type(kind, true);
    }

    /// Whether a body is kinematic.
    pub fn is_kinematic(&self, b: BodyHandle) -> bool {
        self.rb(b).is_kinematic()
    }

    /// Puts a body at `now`; a kinematic one is also moved on to `next` by the
    /// next step, so contacts during the step see its real velocity.
    pub fn set_kinematic_pose(&mut self, b: BodyHandle, now: &BodyState, next: &BodyState) {
        let rb = self.rb_mut(b);
        rb.set_position(pose(now.pos, now.rot), true);
        if rb.is_kinematic() {
            rb.set_next_kinematic_position(pose(next.pos, next.rot));
        } else {
            rb.set_linvel(now.lin_vel, true);
            rb.set_angvel(now.ang_vel, true);
        }
    }

    /// The linear solver impulse of a breakable joint (see `check_breaks`).
    fn joint_linear_impulse(&self, i: u32) -> f32 {
        let Some(slot) = self.t.joints.get(i as usize).and_then(|s| s.as_ref()) else {
            return 0.0;
        };
        let JointRef::Impulse(h) = slot.j else {
            return 0.0;
        };
        self.w.impulse_joints.get(h).map_or(0.0, |j| {
            let imp = j.impulses;
            (imp[0] * imp[0] + imp[1] * imp[1] + imp[2] * imp[2]).sqrt()
        })
    }

    /// Removes every breakable impulse joint whose linear impulse this substep
    /// exceeded its threshold, in handle order.
    fn check_breaks(&mut self, events: &mut Vec<PhysicsEvent>) {
        if self.t.breakable.is_empty() {
            return;
        }
        let h_step = self.w.integration_parameters.dt;
        let mut broken = Vec::new();
        for k in 0..self.t.breakable.len() {
            let i = self.t.breakable[k];
            let Some(slot) = self.t.joints[i as usize].as_ref() else {
                continue;
            };
            let (Some(limit), JointRef::Impulse(h)) = (slot.break_impulse, slot.j) else {
                continue;
            };
            let Some(j) = self.w.impulse_joints.get(h) else {
                continue;
            };
            let imp = j.impulses;
            let lin = (imp[0] * imp[0] + imp[1] * imp[1] + imp[2] * imp[2]).sqrt();
            let Some(slot) = self.t.joints[i as usize].as_mut() else {
                continue;
            };
            // One substep's impulse, or the sum over the joint's window.
            let load = match slot.break_window {
                Some(tau) => {
                    slot.break_sum = slot.break_sum * libm::expf(-h_step / tau.max(1e-4)) + lin;
                    slot.break_sum
                }
                None => lin,
            };
            if load > limit {
                broken.push((i, load));
            }
        }
        for (i, impulse) in broken {
            self.remove_joint_inner(i);
            events.push(PhysicsEvent::JointBroken {
                joint: JointHandle(i),
                impulse,
            });
        }
    }

    fn filter_for(&self, f: &QueryFilter) -> r::QueryFilter<'static> {
        let mut q = r::QueryFilter::new().groups(Self::groups(f.groups));
        if f.exclude_sensors {
            q = q.exclude_sensors();
        }
        if f.exclude_fixed {
            q.flags |= rapier3d::pipeline::QueryFilterFlags::EXCLUDE_FIXED;
        }
        if let Some(b) = f.exclude_body {
            q = q.exclude_rigid_body(self.body(b).rb);
        }
        q
    }

    fn collider_ids(&self, co: r::ColliderHandle) -> (ColliderHandle, BodyHandle) {
        let ud = self.w.colliders[co].user_data;
        let c = ud as u32;
        let b = (ud >> 32) as u32;
        (ColliderHandle(c), BodyHandle(b))
    }
}

/// Collects contact force events during a pipeline step.
#[derive(Default)]
struct ContactCollector {
    hits: Mutex<Vec<(u128, u128, f32, Vec3)>>,
}

impl r::EventHandler for ContactCollector {
    fn handle_collision_event(
        &self,
        _bodies: &r::RigidBodySet,
        _colliders: &r::ColliderSet,
        _event: r::CollisionEvent,
        _contact_pair: Option<&r::ContactPair>,
    ) {
    }

    fn handle_contact_force_event(
        &self,
        dt: f32,
        _bodies: &r::RigidBodySet,
        colliders: &r::ColliderSet,
        pair: &r::ContactPair,
        total_force_magnitude: f32,
    ) {
        let (Some(c1), Some(c2)) = (colliders.get(pair.collider1), colliders.get(pair.collider2))
        else {
            return;
        };
        // The contact point carrying the largest impulse, in world space.
        let mut best = (-1.0f32, Vec3::ZERO);
        for m in pair.manifolds() {
            for p in &m.points {
                if p.data.impulse > best.0 {
                    best = (p.data.impulse, c1.position().transform_point(p.local_p1));
                }
            }
        }
        self.hits.lock().expect("contact collector").push((
            c1.user_data,
            c2.user_data,
            total_force_magnitude * dt,
            best.1,
        ));
    }

    fn handle_soft_body_tear_event(
        &self,
        _soft_bodies: &r::SoftBodySet,
        _event: &r::SoftBodyTearEvent,
    ) {
    }
}

impl PhysicsWorld for RapierWorld {
    fn add_body(&mut self, d: &BodyDesc) -> BodyHandle {
        let idx = self.t.bodies.len() as u32;
        let builder = match d.kind {
            BodyKind::Dynamic => r::RigidBodyBuilder::dynamic(),
            BodyKind::Fixed => r::RigidBodyBuilder::fixed(),
            BodyKind::Kinematic => r::RigidBodyBuilder::kinematic_position_based(),
        };
        let rb = builder
            .pose(pose(d.pos, d.rot))
            .linvel(d.lin_vel)
            .angvel(d.ang_vel)
            .ccd_enabled(d.ccd)
            .additional_solver_iterations(d.extra_solver_iterations as usize)
            .user_data(((idx as u128) << 64) | d.user as u128)
            .build();
        let rb = self.w.insert_body(rb);
        self.t.bodies.push(Some(BodySlot {
            rb,
            mass: d.mass,
            inertia_scale: d.inertia_scale,
            com: d.com,
            base: r::MassProperties::default(),
            colliders: Vec::new(),
            joints: Vec::new(),
        }));
        if d.ccd {
            self.t.ccd_bodies += 1;
        }
        let h = BodyHandle(idx);
        if d.kind == BodyKind::Dynamic && d.mass.is_some() {
            self.apply_mass(h);
        }
        h
    }

    fn add_collider(&mut self, body: BodyHandle, d: &ColliderDesc) -> ColliderHandle {
        let shape = Self::shared_shape(&d.shape);
        self.add_collider_with(body, d, shape)
    }

    fn add_prepared_collider(
        &mut self,
        body: BodyHandle,
        p: crate::PreparedCollider,
    ) -> ColliderHandle {
        let shape = p
            .rapier
            .clone()
            .unwrap_or_else(|| Self::shared_shape(&p.desc.shape));
        self.add_collider_with(body, &p.desc, shape)
    }

    fn add_joint(&mut self, d: &JointDesc) -> JointHandle {
        let idx = self.t.joints.len() as u32;
        let (joint, motor_axis) = Self::generic_joint(d);
        let (ra, rb) = (self.body(d.a).rb, self.body(d.b).rb);
        let multibody = d.multibody && d.break_impulse.is_none();
        let j = if multibody {
            match self.w.insert_multibody_joint(ra, rb, joint) {
                Some(h) => JointRef::Multibody(h),
                // Loops are not allowed in a multibody: fall back to an impulse joint.
                None => JointRef::Impulse(self.w.insert_impulse_joint(ra, rb, joint)),
            }
        } else {
            JointRef::Impulse(self.w.insert_impulse_joint(ra, rb, joint))
        };
        self.t.joints.push(Some(JointSlot {
            j,
            a: d.a.0,
            b: d.b.0,
            break_impulse: d.break_impulse,
            break_window: d.break_window_s,
            break_sum: 0.0,
            motor_axis,
        }));
        if d.break_impulse.is_some() && matches!(j, JointRef::Impulse(_)) {
            self.t.breakable.push(idx);
        }
        for b in [d.a, d.b] {
            self.t.bodies[b.0 as usize]
                .as_mut()
                .expect("live body")
                .joints
                .push(idx);
        }
        JointHandle(idx)
    }

    fn remove_body(&mut self, h: BodyHandle) {
        let slot = self.t.bodies[h.0 as usize]
            .take()
            .unwrap_or_else(|| panic!("dead or unknown body {h:?}"));
        if self.w.bodies[slot.rb].is_ccd_enabled() {
            self.t.ccd_bodies = self.t.ccd_bodies.saturating_sub(1);
        }
        for j in slot.joints.clone() {
            self.remove_joint_inner(j);
        }
        for c in slot.colliders {
            if let Some(cs) = self.t.colliders[c as usize].take()
                && cs.contact_event_impulse.is_some()
            {
                self.t.contact_event_colliders = self.t.contact_event_colliders.saturating_sub(1);
            }
        }
        self.t.forced.retain(|&b| b != h.0);
        self.w.remove_body(slot.rb);
    }

    fn remove_joint(&mut self, h: JointHandle) {
        let _ = self.joint(h);
        self.remove_joint_inner(h.0);
    }

    fn body_exists(&self, h: BodyHandle) -> bool {
        matches!(self.t.bodies.get(h.0 as usize), Some(Some(_)))
    }

    fn joint_impulse(&self, h: JointHandle) -> f32 {
        self.joint_linear_impulse(h.0)
    }

    fn set_ray_springs(&mut self, springs: &[RaySpring]) {
        self.t.ray_springs.clear();
        self.t.ray_springs.extend_from_slice(springs);
    }

    fn ray_spring_out(&self) -> &[RaySpringOut] {
        &self.t.ray_out
    }

    fn joint_exists(&self, h: JointHandle) -> bool {
        matches!(self.t.joints.get(h.0 as usize), Some(Some(_)))
    }

    fn set_motor(&mut self, j: JointHandle, target_vel: f32, max_torque: f32) {
        let slot = self.joint(j).clone();
        let ax = slot
            .motor_axis
            .unwrap_or_else(|| panic!("joint {j:?} has no motor axis"))
            .axis();
        let g = self.generic_joint_mut(slot.j).expect("live joint");
        g.set_motor_model(ax, r::MotorModel::ForceBased);
        g.set_motor_velocity(ax, target_vel, MOTOR_DAMPING);
        g.set_motor_max_force(ax, max_torque);
    }

    fn set_spring(&mut self, j: JointHandle, rest: f32, stiffness: f32, damping: f32) {
        let slot = self.joint(j).clone();
        let g = self.generic_joint_mut(slot.j).expect("live joint");
        g.set_motor_model(r::JointAxis::LinX, r::MotorModel::ForceBased);
        g.set_motor_position(r::JointAxis::LinX, rest, stiffness, damping);
    }

    fn remove_collider(&mut self, c: ColliderHandle) {
        let slot = self.t.colliders[c.0 as usize]
            .take()
            .unwrap_or_else(|| panic!("dead or unknown collider {c:?}"));
        if slot.contact_event_impulse.is_some() {
            self.t.contact_event_colliders = self.t.contact_event_colliders.saturating_sub(1);
        }
        self.w.remove_collider(slot.co);
        let body = BodyHandle(slot.body);
        let Some(Some(b)) = self.t.bodies.get(slot.body as usize) else {
            return;
        };
        let rest: Vec<u32> = b.colliders.iter().copied().filter(|&i| i != c.0).collect();
        // Rebuild the mass distribution from the colliders left.
        let mut base = r::MassProperties::default();
        let dynamic = self.rb(body).is_dynamic();
        for &i in &rest {
            if let Some(cs) = &self.t.colliders[i as usize]
                && let Some(co) = self.w.colliders.get(cs.co)
                && dynamic
                && !co.is_sensor()
            {
                let local = co.position_wrt_parent().copied().unwrap_or_default();
                base += co.shape().mass_properties(cs.density).transform_by(&local);
            }
        }
        let b = self.t.bodies[slot.body as usize]
            .as_mut()
            .expect("live body");
        b.colliders = rest;
        b.base = base;
        if dynamic {
            self.apply_mass(body);
        }
    }

    fn set_body_mass(&mut self, b: BodyHandle, mass: f32) {
        self.t.bodies[b.0 as usize]
            .as_mut()
            .unwrap_or_else(|| panic!("dead or unknown body {b:?}"))
            .mass = Some(mass);
        if self.rb(b).is_dynamic() {
            self.apply_mass(b);
        }
    }

    fn apply_force_at(&mut self, b: BodyHandle, f: Vec3, point: Vec3) {
        self.rb_mut(b).add_force_at_point(f, point, true);
        if !self.t.forced.contains(&b.0) {
            self.t.forced.push(b.0);
        }
    }

    fn apply_torque(&mut self, b: BodyHandle, t: Vec3) {
        self.rb_mut(b).add_torque(t, true);
        if !self.t.forced.contains(&b.0) {
            self.t.forced.push(b.0);
        }
    }

    fn body_state(&self, b: BodyHandle) -> BodyState {
        let rb = self.rb(b);
        BodyState {
            pos: rb.translation(),
            rot: *rb.rotation(),
            lin_vel: rb.linvel(),
            ang_vel: rb.angvel(),
            sleeping: rb.is_sleeping(),
        }
    }

    fn set_body_state(&mut self, b: BodyHandle, s: &BodyState) {
        let rb = self.rb_mut(b);
        let p = pose(s.pos, s.rot);
        if rb.is_kinematic() {
            rb.set_next_kinematic_position(p);
        } else {
            rb.set_position(p, !s.sleeping);
            rb.set_linvel(s.lin_vel, !s.sleeping);
            rb.set_angvel(s.ang_vel, !s.sleeping);
        }
        if s.sleeping {
            rb.sleep();
        }
    }

    fn shift_origin(&mut self, offset: Vec3) {
        for slot in self.t.bodies.iter().flatten() {
            let rb = &mut self.w.bodies[slot.rb];
            let p = *rb.position();
            let moved = r::Pose::from_parts(p.translation - offset, p.rotation);
            if rb.is_kinematic() {
                let n = *rb.next_position();
                rb.set_position(moved, false);
                rb.set_next_kinematic_position(r::Pose::from_parts(
                    n.translation - offset,
                    n.rotation,
                ));
            } else {
                rb.set_position(moved, false);
            }
        }
    }

    fn step(&mut self, cfg: &StepConfig, events: &mut Vec<PhysicsEvent>) {
        let substeps = cfg.substeps.max(1) as usize;
        let iters = self.opts.solver_iterations.max(1);
        let outer = if self.opts.internal_substeps {
            1
        } else if self.opts.outer_substeps > 0 {
            (self.opts.outer_substeps as usize).min(substeps)
        } else {
            substeps
        };
        let per_step_iters = substeps.div_ceil(outer) * iters;
        self.w.gravity = cfg.gravity;
        self.w.integration_parameters.dt = cfg.dt / outer as f32;
        self.w.integration_parameters.num_solver_iterations = per_step_iters;
        self.w.integration_parameters.warmstart_joints = self.opts.warmstart_joints;
        self.w.integration_parameters.num_internal_pgs_iterations = self.opts.pgs_iterations.max(1);
        self.w
            .integration_parameters
            .num_internal_stabilization_iterations = self.opts.stabilization_iterations;
        self.w.integration_parameters.max_ccd_substeps = usize::from(self.t.ccd_bodies > 0);
        if self.t.contact_event_colliders == 0 {
            for _ in 0..outer {
                let p = fate_core::prof::span("physics ray springs");
                let pushed = self.push_ray_springs();
                drop(p);
                let p = fate_core::prof::span("physics rapier step");
                self.w.step_with_events(&(), &());
                drop(p);
                let p = fate_core::prof::span("physics ray springs");
                self.pull_ray_springs(&pushed);
                drop(p);
                let _p = fate_core::prof::span("physics breaks");
                self.check_breaks(events);
            }
        } else {
            let collector = ContactCollector::default();
            for _ in 0..outer {
                let p = fate_core::prof::span("physics ray springs");
                let pushed = self.push_ray_springs();
                drop(p);
                let _p = fate_core::prof::span("physics rapier step");
                self.w.step_with_events(&(), &collector);
                self.pull_ray_springs(&pushed);
                self.check_breaks(events);
                let hits = std::mem::take(&mut *collector.hits.lock().expect("contact collector"));
                for (u1, u2, impulse, point) in hits {
                    let (c1, c2) = (u1 as u32, u2 as u32);
                    let thr = |c: u32| {
                        self.t
                            .colliders
                            .get(c as usize)
                            .and_then(Option::as_ref)
                            .and_then(|s| s.contact_event_impulse)
                    };
                    let limit = match (thr(c1), thr(c2)) {
                        (Some(a), Some(b)) => a.min(b),
                        (Some(a), None) | (None, Some(a)) => a,
                        (None, None) => continue,
                    };
                    if impulse > limit {
                        events.push(PhysicsEvent::Contact {
                            a: ColliderHandle(c1),
                            b: ColliderHandle(c2),
                            impulse,
                            point,
                        });
                    }
                }
            }
        }
        for b in std::mem::take(&mut self.t.forced) {
            if let Some(Some(slot)) = self.t.bodies.get(b as usize) {
                let rb = &mut self.w.bodies[slot.rb];
                rb.reset_forces(false);
                rb.reset_torques(false);
            }
        }
    }

    fn raycast(&self, origin: Vec3, dir: Vec3, max: f32, filter: QueryFilter) -> Option<RayHit> {
        let dir = dir.normalize_or_zero();
        if dir == Vec3::ZERO {
            return None;
        }
        let q = self.filter_for(&filter);
        let ray = r::Ray::new(origin, dir);
        let (co, hit) = self.w.cast_ray_and_get_normal(&ray, max, true, q)?;
        let (collider, body) = self.collider_ids(co);
        Some(RayHit {
            collider,
            body,
            toi: hit.time_of_impact,
            point: origin + dir * hit.time_of_impact,
            normal: hit.normal,
        })
    }

    fn body_bounds(&self, b: BodyHandle) -> Option<(Vec3, Vec3)> {
        self.body(b)
            .colliders
            .iter()
            .filter_map(|&i| self.t.colliders[i as usize].as_ref())
            .filter_map(|cs| self.w.colliders.get(cs.co))
            .map(|co| {
                let b = co.compute_aabb();
                (b.mins, b.maxs)
            })
            .reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)))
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
        if dir == Vec3::ZERO {
            return None;
        }
        let q = self.filter_for(&filter);
        let s = Self::shared_shape(shape);
        let opts = ShapeCastOptions {
            max_time_of_impact: max,
            ..ShapeCastOptions::default()
        };
        let (co, hit) = self
            .w
            .cast_shape(&pose(pos, rot), dir, s.as_ref(), opts, q)?;
        let (collider, body) = self.collider_ids(co);
        Some(ShapeHit {
            collider,
            body,
            toi: hit.time_of_impact,
            point: hit.witness1,
            normal: hit.normal1,
        })
    }

    fn snapshot(&self) -> Vec<u8> {
        let snap = SnapshotRef {
            world: &self.w,
            tables: &self.t,
            opts: &self.opts,
        };
        bincode::serde::encode_to_vec(&snap, bincode::config::standard()).expect("snapshot")
    }

    fn restore(&mut self, bytes: &[u8]) {
        let (snap, _): (SnapshotOwned, usize) =
            bincode::serde::decode_from_slice(bytes, bincode::config::standard())
                .expect("corrupt physics snapshot");
        self.w = snap.world;
        self.t = snap.tables;
        self.opts = snap.opts;
    }

    fn set_extra_solver_iterations(&mut self, b: BodyHandle, n: u32) {
        let rb = self.body(b).rb;
        self.w.bodies[rb].set_additional_solver_iterations(n as usize);
    }

    fn state_hash(&self) -> u64 {
        let mut h = StateHasher::new();
        for (i, slot) in self.t.bodies.iter().enumerate() {
            if slot.is_some() {
                let b = BodyHandle(i as u32);
                h.body(b, &self.body_state(b));
            }
        }
        h.finish()
    }
}
