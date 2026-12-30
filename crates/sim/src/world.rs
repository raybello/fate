//! The [`PhysicsWorld`] trait that every physics backend implements.

use glam::{Quat, Vec3};

use crate::types::*;

/// An engine-agnostic physics world (spec 06a §3).
///
/// Rules every backend follows:
///
/// - Handles are dense, assigned in insertion order and never reused. Removing a
///   body or joint leaves a dead slot.
/// - Removing a body removes its colliders and every joint attached to it.
/// - Forces and torques applied with [`apply_force_at`](Self::apply_force_at) and
///   [`apply_torque`](Self::apply_torque) last for the next [`step`](Self::step)
///   only (every substep of it), then are cleared.
/// - Calling a method with a dead or unknown handle panics, except
///   [`body_exists`](Self::body_exists) and [`joint_exists`](Self::joint_exists).
/// - Scene queries ([`raycast`](Self::raycast), [`shape_cast`](Self::shape_cast))
///   see the world as of the last [`step`](Self::step). Bodies added or moved
///   since then are visible to queries after the next step.
/// - With the same backend build, the same sequence of calls gives a bit-identical
///   [`state_hash`](Self::state_hash).
pub trait PhysicsWorld {
    /// Creates a body. It has no mass until a collider is attached (or `mass` is set).
    fn add_body(&mut self, d: &BodyDesc) -> BodyHandle;
    /// Attaches a collider to a body.
    fn add_collider(&mut self, body: BodyHandle, d: &ColliderDesc) -> ColliderHandle;
    /// Attaches a collider whose geometry was built ahead of time, possibly on
    /// another thread ([`PreparedCollider::new`]). Same result as
    /// [`add_collider`](Self::add_collider) with `p.desc`; backends that cannot
    /// use the prebuilt geometry just call that.
    fn add_prepared_collider(
        &mut self,
        body: BodyHandle,
        p: crate::PreparedCollider,
    ) -> ColliderHandle {
        self.add_collider(body, &p.desc)
    }
    /// Creates a joint between two existing bodies.
    fn add_joint(&mut self, d: &JointDesc) -> JointHandle;
    /// Removes a body with its colliders and joints.
    fn remove_body(&mut self, h: BodyHandle);
    /// Removes a joint.
    fn remove_joint(&mut self, h: JointHandle);
    /// Whether a body handle is live.
    fn body_exists(&self, h: BodyHandle) -> bool;
    /// Whether a joint handle is live (it was not removed or broken).
    fn joint_exists(&self, h: JointHandle) -> bool;
    /// The linear impulse a breakable joint's solver applied in the last
    /// substep, N·s: what its break limit is compared against (FATE-109).
    /// Backends without it report 0.
    fn joint_impulse(&self, _h: JointHandle) -> f32 {
        0.0
    }
    /// Sets the ray springs for the next step, replacing the last set
    /// (FATE-113). Backends that cannot apply them each substep apply them
    /// once, now, for the whole step.
    fn set_ray_springs(&mut self, springs: &[RaySpring]) {
        for s in springs {
            let b = self.body_state(s.body);
            if let Some(hit) = self
                .raycast(b.pos, s.dir, s.length, s.filter)
                .filter(|h| h.toi > 0.0)
            {
                let c = (s.length - hit.toi).min(s.max_compression);
                let n = hit.normal;
                let v = -b.lin_vel.dot(n);
                let f = (s.stiffness * c + s.damping * v).max(0.0);
                self.apply_force_at(s.body, n * f, b.pos);
            }
        }
    }
    /// What each ray spring of the last [`Self::set_ray_springs`] did, in
    /// order; empty where the backend does not report it.
    fn ray_spring_out(&self) -> &[RaySpringOut] {
        &[]
    }
    /// Sets or replaces the velocity motor on a revolute or prismatic joint.
    fn set_motor(&mut self, j: JointHandle, target_vel: f32, max_torque: f32);
    /// Applies a world-space force at a world-space point for the next step.
    fn apply_force_at(&mut self, b: BodyHandle, f: Vec3, point: Vec3);
    /// Applies a world-space torque for the next step.
    fn apply_torque(&mut self, b: BodyHandle, t: Vec3);
    /// Reads a body's state.
    fn body_state(&self, b: BodyHandle) -> BodyState;
    /// Overwrites a body's state (reconciliation, floating origin). Setting
    /// `sleeping: false` wakes the body.
    fn set_body_state(&mut self, b: BodyHandle, s: &BodyState);
    /// Moves the world origin to `offset`: every body, fixed ones included, moves
    /// by `-offset`, in handle order. Velocities, sleep state, joints and contacts
    /// are unchanged. Used by the floating origin (FATE-19), always on a tick
    /// boundary and with an offset that is a multiple of the chunk size, so fixed
    /// geometry stays exactly aligned.
    fn shift_origin(&mut self, offset: Vec3);
    /// Advances one tick of `cfg.dt` in `cfg.substeps` substeps and appends events.
    fn step(&mut self, cfg: &StepConfig, events: &mut Vec<PhysicsEvent>);
    /// Closest hit along a ray. `dir` need not be normalised; `max` is in metres.
    fn raycast(&self, origin: Vec3, dir: Vec3, max: f32, filter: QueryFilter) -> Option<RayHit>;
    /// The world-space box around `b`'s colliders where they are now, so a ray
    /// that misses it misses the body. `None` if it has none, or the backend
    /// does not say.
    fn body_bounds(&self, _b: BodyHandle) -> Option<(Vec3, Vec3)> {
        None
    }
    /// Sweeps `shape` from `pos`/`rot` along `dir` up to `max` metres.
    fn shape_cast(
        &self,
        shape: &Shape,
        pos: Vec3,
        rot: Quat,
        dir: Vec3,
        max: f32,
        filter: QueryFilter,
    ) -> Option<ShapeHit>;
    /// Serialises the full simulation state (bodies, colliders, joints, solver
    /// caches and handle tables).
    fn snapshot(&self) -> Vec<u8>;
    /// Replaces the whole state with a [`snapshot`](Self::snapshot).
    fn restore(&mut self, bytes: &[u8]);
    /// Hash of every live body's state, in handle order (see [`crate::hash`]).
    fn state_hash(&self) -> u64;
    /// Changes a spring joint's rest length, stiffness and damping (FATE-107).
    /// The game re-linearises each suspension spring every tick, so
    /// progressive springs, bump stops and two-rate dampers stay implicit in
    /// the solver. Panics if `j` is not a live spring joint.
    fn set_spring(&mut self, j: JointHandle, rest: f32, stiffness: f32, damping: f32);
    /// Removes a collider from its body; a dynamic body's mass distribution
    /// is rebuilt from the colliders left (FATE-32 settle-weld).
    fn remove_collider(&mut self, c: ColliderHandle);
    /// Sets a dynamic body's mass, kg, keeping the mass distribution its
    /// colliders give (FATE-32: a welded item's mass joins the bed).
    fn set_body_mass(&mut self, b: BodyHandle, mass: f32);
    /// Sets extra solver iterations for the constraints touching `b` (ADR
    /// 0005). The game raises a vehicle's for a few ticks after an impact.
    /// Backends without the knob ignore it.
    fn set_extra_solver_iterations(&mut self, b: BodyHandle, n: u32) {
        let _ = (b, n);
    }
}
