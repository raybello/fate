//! ECS glue for assembled vehicles (FATE-22): one entity per vehicle and one
//! per part, plus breakage handling.
//!
//! [`spawn_vehicle`] assembles a [`VehicleDef`] into the [`Physics`] world and
//! spawns:
//!
//! - a vehicle entity with [`Vehicle`];
//! - an entity per part with [`PartOf`], [`PartHealth`], [`PartSlot`] and the
//!   [`physics::track`] components (`SimBody`, `BodyShapes`, `Transform`).
//!
//! When a breakable joint breaks, [`detach_broken_parts`] turns the part into
//! debris (spec 06b §10) and repoints its entity at the debris body.

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3};
use fate_sim::drivetrain::{DriveInput, Drivetrain, DrivetrainDef, DrivetrainTelemetry};
use fate_sim::tire::{self, TireModelDef, TireState, TireTelemetry};
use fate_sim::vehicle::{
    self, ControllerDef, PartLibrary, SteeringDef, VehicleAssembly, VehicleDef, VehicleError,
};
use fate_sim::vehicle::{JointKindDef, Surface, TireStats};
use fate_sim::{
    BodyHandle, BodyKind, CollisionGroups, Isometry, JointHandle, PhysicsEvent, PhysicsWorld,
    QueryFilter, RayHit, RaySpring, groups,
};
use std::collections::BTreeMap;

use crate::physics::{self, BodyShapes, Physics, PostStep, PreStep, SimBody};

mod assemble;
mod drive;
mod impacts;

pub use assemble::*;
pub use drive::*;
pub use impacts::*;

/// A vehicle entity. Its assembly lives in [`Vehicles`].
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct Vehicle {
    /// Vehicle definition id.
    pub id: String,
}

/// The vehicle a part entity belongs to (cleared when it breaks off).
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct PartOf(pub Entity);

/// A part's hit points.
#[derive(Component, Copy, Clone, Debug, PartialEq)]
pub struct PartHealth {
    /// Current health.
    pub current: f32,
    /// Maximum health.
    pub max: f32,
}

/// Which part of the assembly an entity is: index into
/// [`VehicleAssembly::parts`] and the part id.
#[derive(Component, Clone, Debug, PartialEq, Eq)]
pub struct PartSlot {
    /// Index into the assembly's parts.
    pub index: usize,
    /// Part id.
    pub part_id: String,
}

/// A part entity that broke off.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct DebrisOf(pub Entity);

/// What destroyed parts have stopped (FATE-31, spec 06b §10). The damage
/// model ([`crate::damage`]) sets these; the drivetrain reads them.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct PartEffects {
    /// The engine is destroyed: no torque.
    pub engine_dead: bool,
    /// The transmission is destroyed: stuck in its current gear.
    pub gear_stuck: bool,
    /// The battery is destroyed: no ability energy.
    pub no_ability_energy: bool,
}

/// `InputFrame::buttons` bit for the handbrake.
pub const BUTTON_HANDBRAKE: u32 = 1 << 0;
/// `InputFrame::buttons` bit: shift up (manual gearbox).
pub const BUTTON_SHIFT_UP: u32 = 1 << 1;
/// `InputFrame::buttons` bit: shift down (manual gearbox).
pub const BUTTON_SHIFT_DOWN: u32 = 1 << 2;
/// `InputFrame::buttons` bit: 4x4 low range (held state).
pub const BUTTON_LOW_RANGE: u32 = 1 << 3;
/// `InputFrame::buttons` bit: manual shifting instead of automatic.
pub const BUTTON_MANUAL: u32 = 1 << 4;

/// What the driver asks of a vehicle (spec 06b §2): throttle and brake 0..1,
/// steer −1 (left) to 1 (right), handbrake on or off.
#[derive(Component, Copy, Clone, Debug, Default, PartialEq)]
pub struct VehicleController {
    /// Throttle, 0..1.
    pub throttle: f32,
    /// Brake, 0..1.
    pub brake: f32,
    /// Steering, −1 (left) to 1 (right).
    pub steer: f32,
    /// Handbrake.
    pub handbrake: bool,
    /// Drive in reverse (a negative throttle input).
    pub reverse: bool,
    /// Manual shifting.
    pub manual: bool,
    /// Shift up (manual).
    pub shift_up: bool,
    /// Shift down (manual).
    pub shift_down: bool,
    /// 4x4 low range.
    pub low_range: bool,
}

impl VehicleController {
    /// The controls from one input frame. A negative throttle asks for reverse.
    pub fn from_input(i: &InputFrame) -> Self {
        let raw = i.throttle_f32().clamp(-1.0, 1.0);
        Self {
            throttle: raw.abs(),
            brake: i.brake_f32(),
            steer: i.steer_f32().clamp(-1.0, 1.0),
            handbrake: i.buttons & BUTTON_HANDBRAKE != 0,
            reverse: raw < -0.05,
            manual: i.buttons & BUTTON_MANUAL != 0,
            shift_up: i.buttons & BUTTON_SHIFT_UP != 0,
            shift_down: i.buttons & BUTTON_SHIFT_DOWN != 0,
            low_range: i.buttons & BUTTON_LOW_RANGE != 0,
        }
    }
}

/// Which player's input drives this vehicle.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct DriverInput(pub usize);

/// The engine is stalled (an EMP, FATE-51) until this tick: the throttle
/// reads 0. Steering and brakes still work.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct EngineStall {
    /// First tick the engine runs again.
    pub until_tick: u32,
}

/// Controller state carried between ticks.
#[derive(Component, Copy, Clone, Debug, Default, PartialEq)]
pub struct ControlState {
    /// Commanded steering angle after the rate limit, rad (positive = left).
    pub steer_cmd: f32,
    /// Integrated steering error of the front-left and front-right hubs, rad·s.
    pub steer_integral: [f32; 2],
}

/// Full steering lock at `speed` m/s: `max_rad` when stopped, falling
/// linearly to `min_rad` at `min_at_mps` and above.
pub fn steer_limit(s: &SteeringDef, speed: f32) -> f32 {
    let t = (speed / s.min_at_mps).clamp(0.0, 1.0);
    s.max_rad + (s.min_rad - s.max_rad) * t
}

/// Small-angle rotation of `b` relative to `a` about `a`'s local `axis`
/// (0 = X, 1 = Y), from the relative quaternion. No transcendental functions.
fn rel_angle(a: fate_core::Quat, b: fate_core::Quat, axis: usize) -> f32 {
    let r = a.inverse() * b;
    let v = if axis == 0 { r.x } else { r.y };
    2.0 * v * if r.w < 0.0 { -1.0 } else { 1.0 }
}

/// Rotation of `b` relative to `a` about `axis` (in `a`'s frame), rad: the
/// twist part of the relative quaternion. Exact for a hinge about `axis`,
/// such as a steering axis tilted by caster and kingpin inclination.
fn twist_angle(a: fate_core::Quat, b: fate_core::Quat, axis: Vec3) -> f32 {
    let r = a.inverse() * b;
    let s = Vec3::new(r.x, r.y, r.z).dot(axis.normalize_or_zero());
    let ang = 2.0 * libm::atan2f(s, r.w);
    // Shortest way round.
    if ang > std::f32::consts::PI {
        ang - std::f32::consts::TAU
    } else if ang < -std::f32::consts::PI {
        ang + std::f32::consts::TAU
    } else {
        ang
    }
}

/// Tyre-model constants (`data/tire_model.ron`).
#[derive(Resource, Clone, Debug)]
pub struct TireModel(pub TireModelDef);

/// Which surface each ground body is, for the tyre model. Bodies not listed
/// are `default`. Voxel terrain maps its materials through
/// [`surface_from_world`].
#[derive(Resource, Clone, Debug)]
pub struct GroundSurfaces {
    /// Surface per fixed ground body.
    pub by_body: BTreeMap<BodyHandle, Surface>,
    /// Surface of any other body the ray hits.
    pub default: Surface,
}

impl Default for GroundSurfaces {
    fn default() -> Self {
        Self {
            by_body: BTreeMap::new(),
            default: Surface::Asphalt,
        }
    }
}

impl GroundSurfaces {
    /// The surface under a ray hit.
    pub fn at(&self, hit: &RayHit) -> Surface {
        self.by_body.get(&hit.body).copied().unwrap_or(self.default)
    }
}

/// The tyre surface of a voxel material class (`data/materials.ron`).
pub fn surface_from_world(s: fate_world::TireSurface) -> Surface {
    match s {
        fate_world::TireSurface::Asphalt => Surface::Asphalt,
        fate_world::TireSurface::Dirt => Surface::Dirt,
        fate_world::TireSurface::Sand => Surface::Sand,
        fate_world::TireSurface::Mud => Surface::Mud,
        fate_world::TireSurface::Rock => Surface::Rock,
    }
}

/// One wheel's tyre: its stats, how to estimate its load, and its state.
#[derive(Clone, Debug)]
pub struct WheelTire {
    /// Grip per surface; `None` for a wheel without tyre stats (no grip).
    pub tire: Option<TireStats>,
    /// The corner spring: (index into the assembly's joints, rest m, k N/m).
    pub spring: Option<(usize, f32, f32)>,
    /// Weight below the spring (wheel, hub and half the arm), kg.
    pub unsprung_kg: f32,
    /// Spin moment of inertia, kg·m².
    pub spin_inertia: f32,
    /// Bristle state and puncture flag.
    pub state: TireState,
    /// What the tyre did on the last tick.
    pub telemetry: TireTelemetry,
    /// This tyre's slot in the world's ray springs this tick (FATE-113).
    pub ray: Option<usize>,
}

/// What one corner's suspension did on the last tick (FATE-107).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SuspensionTelemetry {
    /// Spring compression from its rest length, m (positive is bump).
    pub compression_m: f32,
    /// Wheel travel from ride height, m (positive is bump): the compression
    /// less its value at assembly, which is the design ride height.
    pub travel_m: f32,
    /// Compression speed, m/s (positive in bump).
    pub speed_mps: f32,
    /// Spring and end-stop force, N (positive pushes the ends apart).
    pub spring_n: f32,
    /// Damper force, N.
    pub damper_n: f32,
    /// The bump stop is touching.
    pub bump_stop: bool,
    /// The droop stop is touching.
    pub droop_stop: bool,
    /// Arm angle about the frame's X axis, rad (0 with the spring at rest).
    pub arm_angle: f32,
}

/// Every assembled vehicle, with the entity of each part.
#[derive(Resource, Default)]
pub struct Vehicles(pub Vec<VehicleEntry>);

/// One vehicle in [`Vehicles`].
pub struct VehicleEntry {
    /// The vehicle entity.
    pub entity: Entity,
    /// Its assembly.
    pub assembly: VehicleAssembly,
    /// The entity of each part, same order as the assembly.
    pub parts: Vec<Entity>,
    /// Controller tuning from the vehicle file.
    pub controller: Option<ControllerDef>,
    /// Anti-roll bars: (left arm, right arm, stiffness N·m/rad).
    pub anti_roll: Vec<(usize, usize, f32)>,
    /// Impact breakage tuning.
    pub impact_break: Option<fate_sim::vehicle::ImpactBreakDef>,
    /// Tyres, same order as `assembly.wheels` (fl, fr, rl, rr).
    pub tires: Vec<WheelTire>,
    /// The drivetrain, when the vehicle has an engine, gearbox, cell and diffs.
    pub drivetrain: Option<(DrivetrainDef, Drivetrain)>,
    /// What the drivetrain did on the last tick (HUD).
    pub drive_telemetry: DrivetrainTelemetry,
    /// Drag.
    pub aero: Option<fate_sim::vehicle::AeroDef>,
    /// Wheel torques from the drivetrain on the last tick, N·m (forward positive).
    pub wheel_torque: Vec<f32>,
    /// Impact solver boost (ADR 0005).
    pub impact_boost: Option<fate_sim::vehicle::ImpactBoostDef>,
    /// Ticks of boost left; 0 when not boosted.
    pub boost_left: u32,
    /// Frame velocity after the last step, for the Δv trigger.
    pub prev_vel: Vec3,
    /// Suspension feel (FATE-107); `None` keeps the spring links linear.
    pub suspension: Option<fate_sim::vehicle::SuspensionDef>,
    /// Each corner's suspension on the last tick (fl, fr, rl, rr).
    pub susp: Vec<SuspensionTelemetry>,
    /// Wheelbase and front kingpin track for Ackermann steering, m.
    pub steer_geometry: (f32, f32),
    /// Anti-roll bars as wheel rates (FATE-107): (left corner, right corner,
    /// `k / lever²` N/m), so the tyre load sees the bar's share of the
    /// load transfer.
    pub anti_roll_rate: Vec<(usize, usize, f32)>,
    /// Where the drive torque reacts (FATE-109).
    pub reaction: fate_sim::vehicle::DriveReaction,
    /// Weapon mounts from the vehicle file (FATE-109).
    pub weapon_mounts: Vec<fate_sim::vehicle::WeaponMountDef>,
    /// The hitch (FATE-109): the part carrying it, the coupling's pose on
    /// that part (X up, the swivel axis), and its definition.
    pub hitch: Option<(usize, Isometry, fate_sim::vehicle::HitchDef)>,
    /// The kingpin's pose on the frame (FATE-109), X up, for a towed vehicle.
    pub kingpin: Option<Isometry>,
    /// Each corner's spring compression at assembly (design ride height), m.
    pub ride_compression: Vec<f32>,
    /// Cargo in the bed (FATE-32), when the vehicle has a cargo area.
    pub cargo: Option<crate::cargo::VehicleCargo>,
    /// What destroyed parts have stopped (FATE-31).
    pub effects: PartEffects,
    /// Its LOD tier (§20, [`crate::lod`]): 0 and 1 run the full simulation;
    /// at 2 and 3 its parts are set aside and the systems here skip it.
    pub lod_tier: u8,
    /// Getting back on its wheels ([`crate::self_right`]).
    pub self_right: crate::self_right::SelfRight,
}

impl VehicleEntry {
    /// Whether the full simulation runs it (§20: LOD tier 0 or 1).
    pub fn full_sim(&self) -> bool {
        self.lod_tier < 2
    }
}

/// Copies each driven vehicle's player input into its [`VehicleController`].
/// A vehicle with an [`EngineStall`] still running gets no throttle, and a
/// wrecked one ([`crate::damage::Wrecked`], FATE-46) no input at all: it
/// can't be driven.
#[allow(clippy::type_complexity)]
pub fn read_driver_input(
    inputs: Option<Res<CurrentInputs>>,
    tick: Option<Res<fate_core::Tick>>,
    mut q: Query<(
        &DriverInput,
        &mut VehicleController,
        Option<&EngineStall>,
        Has<crate::damage::Wrecked>,
    )>,
) {
    let Some(inputs) = inputs else { return };
    let now = tick.map_or(0, |t| t.0);
    for (d, mut c, stall, wrecked) in &mut q {
        if wrecked {
            *c = VehicleController::default();
            continue;
        }
        *c = inputs
            .0
            .get(d.0)
            .map(VehicleController::from_input)
            .unwrap_or_default();
        if stall.is_some_and(|s| now < s.until_tick) {
            c.throttle = 0.0;
        }
    }
}

/// Schedules input reading and controls before the physics step and
/// [`detach_broken_parts`] after it. Call after [`physics::install`].
pub fn install(app: &mut App) {
    app.world.init_resource::<Vehicles>();
    app.world.init_resource::<GroundSurfaces>();
    app.world.insert_resource(TireModel(
        crate::content::tire_model().expect("embedded data/tire_model.ron"),
    ));
    crate::cargo::install(app);
    // The power cell: grid-point charging and the range readout (FATE-97).
    crate::power::install(app);
    app.fixed.add_systems(
        (
            read_driver_input.in_set(PreStep::Input),
            (crate::self_right::self_right, apply_vehicle_controls)
                .chain()
                .in_set(PreStep::Vehicles),
            (impact_boost, impact_breakage, detach_broken_parts)
                .chain()
                .in_set(PostStep::Impacts),
        )
            .in_set(fate_core::FixedUpdate),
    );
}
