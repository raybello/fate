//! Engine-agnostic physics data types (spec 06a §3).
//!
//! Everything here is plain data: no engine types leak through, so the same
//! descriptions drive Rapier today and Jolt in FATE-14.

use glam::{Quat, Vec3};
use serde::{Deserialize, Serialize};

/// Stable handle to a rigid body. Handles are dense indices in insertion order
/// and are never reused, so iterating them in order is deterministic.
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Serialize, Deserialize)]
pub struct BodyHandle(pub u32);

/// Stable handle to a collider, dense and in insertion order like [`BodyHandle`].
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Serialize, Deserialize)]
pub struct ColliderHandle(pub u32);

/// Stable handle to a joint, dense and in insertion order like [`BodyHandle`].
#[derive(Copy, Clone, Eq, PartialEq, Ord, PartialOrd, Hash, Debug, Serialize, Deserialize)]
pub struct JointHandle(pub u32);

/// How a body moves.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum BodyKind {
    /// Moved by forces, contacts and joints.
    #[default]
    Dynamic,
    /// Never moves (terrain, buildings).
    Fixed,
    /// Moved only by [`PhysicsWorld::set_body_state`](crate::PhysicsWorld::set_body_state);
    /// pushes dynamic bodies but is not pushed back.
    Kinematic,
}

/// A position and orientation, used for joint anchor frames.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Isometry {
    /// Translation in metres.
    pub pos: Vec3,
    /// Orientation.
    pub rot: Quat,
}

impl Isometry {
    /// The identity frame.
    pub const IDENTITY: Self = Self {
        pos: Vec3::ZERO,
        rot: Quat::IDENTITY,
    };

    /// A pure translation.
    pub fn from_pos(pos: Vec3) -> Self {
        Self {
            pos,
            rot: Quat::IDENTITY,
        }
    }
}

impl Default for Isometry {
    fn default() -> Self {
        Self::IDENTITY
    }
}

/// Description of a rigid body to create.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct BodyDesc {
    /// Dynamic, fixed or kinematic.
    pub kind: BodyKind,
    /// World position of the body origin, in metres.
    pub pos: Vec3,
    /// World orientation.
    pub rot: Quat,
    /// Initial linear velocity, m/s.
    pub lin_vel: Vec3,
    /// Initial angular velocity, rad/s.
    pub ang_vel: Vec3,
    /// Total mass in kg. `None` derives the mass from collider densities.
    /// When set, the inertia from the colliders is rescaled to match; with no
    /// collider it is [`colliderless_inertia`].
    pub mass: Option<f32>,
    /// Multiplier on the angular inertia. Raise it on light parts (hubs) to keep
    /// mass ratios in jointed chains modest. Default 1.
    pub inertia_scale: f32,
    /// Continuous collision detection, for fast or thin bodies.
    pub ccd: bool,
    /// Extra solver iterations for the constraints that touch this body
    /// (Rapier's per-body `additional_solver_iterations`; Jolt ignores it).
    /// Vehicles raise it so a crash does not stretch their joints (FATE-106).
    pub extra_solver_iterations: u32,
    /// Opaque game data, for example an entity id.
    pub user: u64,
    /// Centre of mass, body-local, m (FATE-109). `None` puts it at the
    /// colliders' centroid. The inertia keeps its colliders' shape. Jolt
    /// ignores it.
    #[serde(default)]
    pub com: Option<Vec3>,
}

impl Default for BodyDesc {
    fn default() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            lin_vel: Vec3::ZERO,
            ang_vel: Vec3::ZERO,
            mass: None,
            inertia_scale: 1.0,
            ccd: false,
            extra_solver_iterations: 0,
            user: 0,
            com: None,
        }
    }
}

/// Principal inertia (the same about every axis) of a dynamic body with a
/// mass but no collider, before [`BodyDesc::inertia_scale`]: a solid sphere
/// 1 m across, 0.4·m·0.5². The vehicle arms and hubs have no colliders
/// (FATE-101), so every backend must use this value (FATE-114).
pub fn colliderless_inertia(mass: f32) -> f32 {
    0.4 * mass * 0.25
}

/// Collision geometry. Cylinders and capsules are aligned with the local Y axis.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum Shape {
    /// Sphere with this radius.
    Ball(f32),
    /// Box with these half-extents.
    Cuboid(Vec3),
    /// Capsule along local Y.
    Capsule {
        /// Half the length of the straight segment.
        half_h: f32,
        /// Radius.
        r: f32,
    },
    /// Cylinder along local Y.
    Cylinder {
        /// Half the height.
        half_h: f32,
        /// Radius.
        r: f32,
    },
    /// Convex hull of these points.
    ConvexHull(Vec<Vec3>),
    /// Triangle mesh. Use only on fixed bodies.
    TriMesh {
        /// Vertices in collider-local space.
        verts: Vec<Vec3>,
        /// Counter-clockwise triangles.
        idx: Vec<[u32; 3]>,
    },
    /// Regular grid of heights. Use only on fixed bodies.
    HeightField {
        /// Number of samples along Z.
        rows: u32,
        /// Number of samples along X.
        cols: u32,
        /// `rows * cols` heights, row-major (index = row * cols + col).
        heights: Vec<f32>,
        /// Total size along X, height multiplier along Y, total size along Z.
        /// The field is centred on the collider origin.
        scale: Vec3,
    },
}

/// Bit flags for [`CollisionGroups`].
pub mod groups {
    /// Terrain chunks, ramps and static world geometry.
    pub const TERRAIN: u32 = 1 << 0;
    /// Vehicle parts.
    pub const VEHICLE: u32 = 1 << 1;
    /// Loose or strapped cargo.
    pub const CARGO: u32 = 1 << 2;
    /// Parts that broke off.
    pub const DEBRIS: u32 = 1 << 3;
    /// Trigger volumes.
    pub const SENSOR: u32 = 1 << 4;
    /// Bullets and other projectiles.
    pub const PROJECTILE: u32 = 1 << 5;
    /// Every group.
    pub const ALL: u32 = u32::MAX;
}

/// Which groups a collider belongs to and which groups it collides with.
/// Two colliders interact when each one's `memberships` intersects the other's `filter`.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Serialize, Deserialize)]
pub struct CollisionGroups {
    /// Groups this collider is a member of (see [`groups`]).
    pub memberships: u32,
    /// Groups this collider can touch.
    pub filter: u32,
}

impl CollisionGroups {
    /// Member of everything, collides with everything.
    pub const ALL: Self = Self {
        memberships: groups::ALL,
        filter: groups::ALL,
    };

    /// Shorthand constructor.
    pub const fn new(memberships: u32, filter: u32) -> Self {
        Self {
            memberships,
            filter,
        }
    }
}

impl Default for CollisionGroups {
    fn default() -> Self {
        Self::ALL
    }
}

/// How two colliders' friction coefficients combine. When the two differ,
/// the later variant wins (Average < Min < Multiply < Max), as in Rapier.
#[derive(Copy, Clone, Eq, PartialEq, Debug, Default, Serialize, Deserialize)]
pub enum FrictionCombine {
    /// The mean of the two (the default).
    #[default]
    Average,
    /// The smaller of the two: a zero-friction wheel stays frictionless on
    /// any ground (the tyre model owns grip, FATE-25).
    Min,
    /// The product.
    Multiply,
    /// The larger of the two.
    Max,
}

/// Description of a collider attached to a body.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ColliderDesc {
    /// Geometry.
    pub shape: Shape,
    /// Offset from the body origin, in body space.
    pub offset: Vec3,
    /// Rotation relative to the body.
    pub rot: Quat,
    /// Coulomb friction coefficient.
    pub friction: f32,
    /// How this friction combines with the other collider's. Jolt always
    /// uses the geometric mean, so a 0 there is frictionless too.
    pub friction_combine: FrictionCombine,
    /// Bounciness, 0 to 1.
    pub restitution: f32,
    /// Density in kg/m³. Ignored for the body's total mass when
    /// [`BodyDesc::mass`] is set, but still used to distribute it.
    pub density: f32,
    /// Collision filtering.
    pub groups: CollisionGroups,
    /// A sensor detects overlaps but produces no contact forces.
    pub sensor: bool,
    /// Emit [`PhysicsEvent::Contact`] when the contact impulse in one substep
    /// exceeds this many N·s. `None` emits nothing (the cheap default).
    pub contact_event_impulse: Option<f32>,
}

impl ColliderDesc {
    /// A collider with this shape and default material.
    pub fn new(shape: Shape) -> Self {
        Self {
            shape,
            offset: Vec3::ZERO,
            rot: Quat::IDENTITY,
            friction: 0.7,
            friction_combine: FrictionCombine::Average,
            restitution: 0.0,
            density: 1000.0,
            groups: CollisionGroups::ALL,
            sensor: false,
            contact_event_impulse: None,
        }
    }
}

/// Joint type. Axes are given in the joint frame (`anchor_a` and `anchor_b`):
/// the axis vector is expressed in each anchor's local frame.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum JointKind {
    /// Locks all six degrees of freedom.
    Fixed,
    /// Hinge: rotation about `axis` only, with optional limits in radians.
    Revolute {
        /// Hinge axis.
        axis: Vec3,
        /// Angle limits (min, max) in radians.
        limits: Option<(f32, f32)>,
    },
    /// Slider: translation along `axis` only, with optional limits in metres.
    Prismatic {
        /// Slide axis.
        axis: Vec3,
        /// Position limits (min, max) in metres.
        limits: Option<(f32, f32)>,
    },
    /// Damped spring on the distance between the two anchors. Rotation is free.
    Spring {
        /// Rest length in metres.
        rest: f32,
        /// Stiffness in N/m.
        stiffness: f32,
        /// Damping in N·s/m.
        damping: f32,
    },
    /// Ball and socket: anchors coincide, rotation is free.
    Spherical,
    /// Anchor distance kept within `[min, max]`, rotation free (straps, ropes).
    Distance {
        /// Minimum distance in metres.
        min: f32,
        /// Maximum distance in metres.
        max: f32,
    },
}

/// Velocity motor on a joint's free axis (revolute or prismatic).
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct Motor {
    /// Target velocity in rad/s (revolute) or m/s (prismatic).
    pub target_vel: f32,
    /// Maximum torque in N·m (revolute) or force in N (prismatic).
    pub max_force: f32,
}

/// Description of a joint between two bodies.
#[derive(Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct JointDesc {
    /// First body (the parent, for multibody chains).
    pub a: BodyHandle,
    /// Second body (the child).
    pub b: BodyHandle,
    /// Joint frame in `a`'s local space.
    pub anchor_a: Isometry,
    /// Joint frame in `b`'s local space.
    pub anchor_b: Isometry,
    /// Joint type.
    pub kind: JointKind,
    /// Optional velocity motor.
    pub motor: Option<Motor>,
    /// Break the joint when its solver impulse in one substep exceeds this, in N·s.
    pub break_impulse: Option<f32>,
    /// With a window, compare `break_impulse` with the impulse summed over
    /// about this long instead of one substep's, s: an exponential window,
    /// `S ← S·e^(−h/τ) + J` each substep (FATE-109). One substep's impulse
    /// spikes with solver noise; the sum follows the load. Rapier only.
    pub break_window_s: Option<f32>,
    /// Ask for a reduced-coordinate (multibody) joint when the engine supports it.
    /// Breakable joints always use the maximal-coordinate solver.
    pub multibody: bool,
    /// Keep contacts between the two bodies (FATE-32 straps: a strapped crate
    /// still rests on the bed). Off by default: jointed parts overlap.
    #[serde(default)]
    pub contacts: bool,
}

impl JointDesc {
    /// A joint with no motor, not breakable, maximal coordinates.
    pub fn new(
        a: BodyHandle,
        b: BodyHandle,
        anchor_a: Isometry,
        anchor_b: Isometry,
        kind: JointKind,
    ) -> Self {
        Self {
            a,
            b,
            anchor_a,
            anchor_b,
            kind,
            motor: None,
            break_impulse: None,
            break_window_s: None,
            multibody: false,
            contacts: false,
        }
    }
}

/// Fixed-step settings.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct StepConfig {
    /// Tick length in seconds.
    pub dt: f32,
    /// Substeps per tick. Breakable joints are checked after each one.
    pub substeps: u32,
    /// Gravity in m/s².
    pub gravity: Vec3,
}

impl Default for StepConfig {
    fn default() -> Self {
        Self {
            dt: 1.0 / 60.0,
            substeps: 4,
            gravity: Vec3::new(0.0, -9.81, 0.0),
        }
    }
}

/// Something that happened during a step.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub enum PhysicsEvent {
    /// A breakable joint exceeded its threshold and was removed.
    JointBroken {
        /// The removed joint. Its handle is now dead.
        joint: JointHandle,
        /// The impulse that broke it, N·s.
        impulse: f32,
    },
    /// A contact above a collider's `contact_event_impulse` threshold.
    Contact {
        /// First collider.
        a: ColliderHandle,
        /// Second collider.
        b: ColliderHandle,
        /// Total contact impulse over the substep, N·s.
        impulse: f32,
        /// A world-space contact point.
        point: Vec3,
    },
}

/// Kinematic state of a body.
#[derive(Copy, Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct BodyState {
    /// World position.
    pub pos: Vec3,
    /// World orientation.
    pub rot: Quat,
    /// Linear velocity, m/s.
    pub lin_vel: Vec3,
    /// Angular velocity, rad/s.
    pub ang_vel: Vec3,
    /// Whether the engine has put the body to sleep.
    pub sleeping: bool,
}

/// A spring along a ray from a body (FATE-113: a tyre's vertical
/// compliance). Each substep the physics casts the ray and pushes the body
/// back along the hit normal by `k c + d v`, with `c` how far the hit is
/// inside `length` (at most `max_compression`) and `v` the closing speed. A
/// ray that starts inside a collider pushes nothing.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RaySpring {
    /// The body pushed (the wheel), and where the ray starts (its origin).
    pub body: BodyHandle,
    /// Where the ray starts and the force acts, in the body's frame (§20: a
    /// chassis corner at a low LOD tier). Zero is the body's origin, with
    /// the force through its centre of mass, as for a wheel.
    #[serde(default)]
    pub origin: Vec3,
    /// World direction of the ray, unit length (down).
    pub dir: Vec3,
    /// Free length, m (the tyre's radius plus its preload).
    pub length: f32,
    /// Compression past which the spring stops stiffening, m: a tyre
    /// squashed onto its rim, which then takes the load.
    pub max_compression: f32,
    /// Stiffness, N/m.
    pub stiffness: f32,
    /// Damping, N·s/m.
    pub damping: f32,
    /// What the ray hits.
    pub filter: QueryFilter,
}

/// What a [`RaySpring`] did in the last substep of a step.
#[derive(Copy, Clone, PartialEq, Debug, Default, Serialize, Deserialize)]
pub struct RaySpringOut {
    /// Compression, m (0 off the ground).
    pub compression: f32,
    /// Force, N.
    pub force: f32,
}

/// Filter for ray and shape casts.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct QueryFilter {
    /// The query hits colliders whose memberships intersect `groups.filter`
    /// and whose filter intersects `groups.memberships`.
    pub groups: CollisionGroups,
    /// Ignore every collider of this body (typically the caster itself).
    pub exclude_body: Option<BodyHandle>,
    /// Ignore sensors.
    pub exclude_sensors: bool,
    /// Ignore fixed bodies: terrain and static world geometry, whatever
    /// their groups (FATE-52: the excavator's stall sweeps). The Rapier
    /// backends honour it; the optional Jolt backend does not yet.
    #[serde(default)]
    pub exclude_fixed: bool,
}

impl Default for QueryFilter {
    fn default() -> Self {
        Self {
            groups: CollisionGroups::ALL,
            exclude_body: None,
            exclude_sensors: true,
            exclude_fixed: false,
        }
    }
}

/// Result of a ray cast.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct RayHit {
    /// The collider hit.
    pub collider: ColliderHandle,
    /// Its body.
    pub body: BodyHandle,
    /// Distance along the (normalised) ray, in metres.
    pub toi: f32,
    /// World-space hit point.
    pub point: Vec3,
    /// World-space surface normal.
    pub normal: Vec3,
}

/// Result of a shape cast.
#[derive(Copy, Clone, PartialEq, Debug, Serialize, Deserialize)]
pub struct ShapeHit {
    /// The collider hit.
    pub collider: ColliderHandle,
    /// Its body.
    pub body: BodyHandle,
    /// Distance travelled along the (normalised) direction before impact, in metres.
    pub toi: f32,
    /// World-space contact point on the hit collider.
    pub point: Vec3,
    /// World-space normal on the hit collider.
    pub normal: Vec3,
}
