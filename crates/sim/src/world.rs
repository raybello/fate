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
/// - With the same backend build, the same sequence of calls gives a bit-identical
///   [`state_hash`](Self::state_hash).
pub trait PhysicsWorld {
    /// Creates a body. It has no mass until a collider is attached (or `mass` is set).
    fn add_body(&mut self, d: &BodyDesc) -> BodyHandle;
    /// Attaches a collider to a body.
    fn add_collider(&mut self, body: BodyHandle, d: &ColliderDesc) -> ColliderHandle;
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
    /// Advances one tick of `cfg.dt` in `cfg.substeps` substeps and appends events.
    fn step(&mut self, cfg: &StepConfig, events: &mut Vec<PhysicsEvent>);
    /// Brings scene queries up to date after bodies or colliders were added,
    /// removed or moved with [`set_body_state`](Self::set_body_state). Queries
    /// otherwise see the world as of the last [`step`](Self::step). Cheap when
    /// nothing changed.
    fn update_queries(&mut self);
    /// Closest hit along a ray. `dir` need not be normalised; `max` is in metres.
    fn raycast(&self, origin: Vec3, dir: Vec3, max: f32, filter: QueryFilter) -> Option<RayHit>;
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
}
