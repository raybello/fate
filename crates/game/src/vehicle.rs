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

/// Speed along the frame's forward axis above which the throttle asked for
/// the other way brakes instead of driving, m/s: the drivetrain changes
/// between reverse and first only below it (playtest finding 11).
const AGAINST_TRAVEL_MPS: f32 = 1.0;

/// The controls for a vehicle moving at `forward_mps` along its nose: a
/// throttle for the other direction brakes to a stop first, then the
/// gearbox changes direction (forward throttle while rolling backwards used
/// to keep reverse and speed the truck up backwards).
fn against_travel(mut c: VehicleController, forward_mps: f32) -> VehicleController {
    let opposed = if c.reverse {
        forward_mps > AGAINST_TRAVEL_MPS
    } else {
        forward_mps < -AGAINST_TRAVEL_MPS
    };
    if opposed && c.throttle > 0.0 {
        c.brake = c.brake.max(c.throttle);
        c.throttle = 0.0;
        // Keep the gear the vehicle is rolling in until it is slow.
        c.reverse = forward_mps < 0.0;
    }
    c
}

/// The frame's velocity along its nose (−Z), m/s.
fn forward_speed(world: &fate_sim::RapierWorld, entry: &VehicleEntry) -> f32 {
    let f = world.body_state(entry.assembly.root);
    f.lin_vel.dot(f.rot * Vec3::NEG_Z)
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
}

impl VehicleEntry {
    /// Whether the full simulation runs it (§20: LOD tier 0 or 1).
    pub fn full_sim(&self) -> bool {
        self.lod_tier < 2
    }
}

/// Assembles `def` at `at` into the app's physics world and spawns its entities.
pub fn spawn_vehicle(
    app: &mut App,
    def: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<Entity, VehicleError> {
    spawn_vehicle_in(&mut app.world, def, lib, at)
}

/// [`spawn_vehicle`] on a bare world (exclusive systems, the garage).
pub fn spawn_vehicle_in(
    world: &mut World,
    def: &VehicleDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<Entity, VehicleError> {
    let assembly = {
        let mut p = world.resource_mut::<Physics>();
        vehicle::assemble(&mut p.world, def, lib, at)?
    };
    let mut anti_roll = Vec::new();
    for bar in &def.anti_roll {
        let find = |a: &str| {
            assembly
                .mounted_at(a)
                .ok_or_else(|| VehicleError::Assembly {
                    vehicle: def.id.clone(),
                    message: format!("anti-roll bar: nothing is mounted at {a}"),
                })
        };
        anti_roll.push((find(&bar.left)?, find(&bar.right)?, bar.stiffness_nm_rad));
    }
    let tires = wheel_tires(&assembly, def, lib);
    let n_wheels = assembly.wheels.len();
    let steer_geometry = steer_geometry(&assembly);
    let cargo = crate::cargo::VehicleCargo::new(&assembly, def.cargo.as_ref(), lib);
    let mut ride_compression = vec![0.0; assembly.wheels.len()];
    for (i, t) in tires.iter().enumerate() {
        if let Some((ji, rest, _)) = t.spring {
            let j = &assembly.joints[ji];
            let pose = |b: BodyHandle| {
                assembly
                    .parts
                    .iter()
                    .find(|p| p.body == b)
                    .map(|p| p.pose_vs)
                    .unwrap_or(Isometry::IDENTITY)
            };
            let (pa, pb) = (pose(j.a), pose(j.b));
            let len = (pa.pos + pa.rot * j.anchor_a).distance(pb.pos + pb.rot * j.anchor_b);
            ride_compression[i] = rest - len;
        }
    }
    // Walking-beam tandems (FATE-109): a torsion bar of negative stiffness
    // between the two arms on one beam takes `share` of the stiffness out of
    // the mode where the axles move opposite ways, so the pair shares its
    // load; the anti-roll machinery applies it.
    for beam in &def.walking_beams {
        let arm = |corner: &str| -> Option<(usize, usize)> {
            let i = assembly.wheels.iter().position(|w| {
                let mut ch = corner.chars();
                Some(w.axle) == ch.next() && Some(w.left) == ch.next().map(|c| c == 'l')
            })?;
            let part = assembly.parts[assembly.wheels[i].part].parent?;
            Some((i, assembly.parts[part].parent?))
        };
        let (Some((wf, af)), Some((wr, ar))) = (arm(&beam.front), arm(&beam.rear)) else {
            return Err(VehicleError::Assembly {
                vehicle: def.id.clone(),
                message: format!(
                    "walking beam {} / {}: no such corners",
                    beam.front, beam.rear
                ),
            });
        };
        let k_eq = |i: usize| -> f32 {
            let k = tires[i].spring.map_or(0.0, |s| s.2);
            arm_lever(&assembly, &tires[i]).map_or(0.0, |l| k * l * l)
        };
        let kb = -0.5 * beam.share * 0.5 * (k_eq(wf) + k_eq(wr));
        anti_roll.push((af, ar, kb));
    }
    let anti_roll_rate = anti_roll
        .iter()
        .filter_map(|&(l, r, k)| {
            let corner = |arm: usize| {
                (0..assembly.wheels.len()).find(|&i| {
                    let w = &assembly.parts[assembly.wheels[i].part];
                    w.parent.and_then(|h| assembly.parts[h].parent) == Some(arm)
                })
            };
            let (cl, cr) = (corner(l)?, corner(r)?);
            let lever = arm_lever(&assembly, &tires[cl])?;
            Some((cl, cr, k / (lever * lever)))
        })
        .collect();
    // The swivel axis is up: a revolute about the anchor's X, so X goes up.
    let up = Quat::from_rotation_arc(Vec3::X, Vec3::Y);
    let hitch = def.hitch.as_ref().and_then(|h| {
        // A part's anchor (the fifth-wheel plate), else a model node on the
        // frame (the cab truck's body mount).
        let on_part = assembly.parts.iter().enumerate().find_map(|(i, p)| {
            let a = lib
                .part(&p.part_id)?
                .anchors
                .iter()
                .find(|a| a.name == h.anchor)?;
            Some((
                i,
                Isometry {
                    pos: Vec3::from(a.pos),
                    rot: up,
                },
            ))
        });
        let on_frame = || {
            let model = lib.models.get(def.model.as_ref()?)?;
            let n = model.node(&h.anchor)?.world;
            let frame = assembly.parts[0].pose_vs;
            Some((
                0,
                Isometry {
                    pos: frame.rot.inverse() * (n.pos - frame.pos),
                    rot: frame.rot.inverse() * up,
                },
            ))
        };
        let (i, local) = on_part.or_else(on_frame)?;
        Some((i, local, h.clone()))
    });
    let kingpin = def.towed.as_ref().and_then(|t| {
        let model = lib.models.get(def.model.as_ref()?)?;
        let k = model.node(&t.kingpin)?.world;
        let frame = assembly.parts[0].pose_vs;
        Some(Isometry {
            pos: frame.rot.inverse() * (k.pos - frame.pos),
            rot: frame.rot.inverse() * up,
        })
    });
    let drivetrain = drivetrain_def(&assembly, def, lib, &tires).map(|d| {
        let s = Drivetrain::new(&d);
        (d, s)
    });
    let v = world
        .spawn((
            Vehicle { id: def.id.clone() },
            VehicleController::default(),
            ControlState::default(),
        ))
        .id();
    let mut parts = Vec::with_capacity(assembly.parts.len());
    for (i, part) in assembly.parts.iter().enumerate() {
        let e = physics::track_in(
            world,
            part.body,
            BodyKind::Dynamic,
            part.render_shapes.clone(),
        );
        world.entity_mut(e).insert((
            PartOf(v),
            PartHealth {
                current: part.health,
                max: part.max_health,
            },
            PartSlot {
                index: i,
                part_id: part.part_id.clone(),
            },
        ));
        parts.push(e);
    }
    world.init_resource::<Vehicles>();
    world.resource_mut::<Vehicles>().0.push(VehicleEntry {
        entity: v,
        assembly,
        parts,
        controller: def.controller.clone(),
        anti_roll,
        impact_break: def.impact_break.clone(),
        tires,
        drivetrain,
        drive_telemetry: DrivetrainTelemetry::default(),
        aero: def.aero.clone(),
        wheel_torque: vec![0.0; n_wheels],
        impact_boost: def.impact_boost.clone(),
        boost_left: 0,
        prev_vel: Vec3::ZERO,
        suspension: def.suspension.clone(),
        susp: vec![SuspensionTelemetry::default(); n_wheels],
        steer_geometry,
        anti_roll_rate,
        reaction: def
            .drivetrain
            .as_ref()
            .map_or(Default::default(), |d| d.reaction),
        weapon_mounts: def.weapon_mounts.clone(),
        hitch,
        kingpin,
        ride_compression,
        cargo,
        effects: PartEffects::default(),
        lod_tier: 0,
    });
    // Its placement, for debris claims (FATE-136).
    let placed = crate::debris::place(world, at.pos);
    world.entity_mut(v).insert(placed);
    Ok(v)
}

/// After the physics step: a hard contact on a frame or bed collider breaks
/// off the panels mounted near the contact point (see `ImpactBreakDef`).
/// Their joints are removed, so [`detach_broken_parts`] picks them up.
///
/// It stands down when the damage model is installed ([`crate::damage`]),
/// which breaks panels by their health instead.
pub fn impact_breakage(
    mut p: ResMut<Physics>,
    vehicles: Option<Res<Vehicles>>,
    damage: Option<Res<crate::damage::DamageRules>>,
) {
    let Some(vehicles) = vehicles else { return };
    if damage.is_some() {
        return;
    }
    let hits: Vec<(
        fate_sim::ColliderHandle,
        fate_sim::ColliderHandle,
        f32,
        Vec3,
    )> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::Contact {
                a,
                b,
                impulse,
                point,
            } => Some((*a, *b, *impulse, *point)),
            _ => None,
        })
        .collect();
    let mut extra = Vec::new();
    for entry in &vehicles.0 {
        let Some(ib) = &entry.impact_break else {
            continue;
        };
        let a = &entry.assembly;
        let Some(owner) = a
            .parts
            .iter()
            .position(|pt| pt.kind == fate_sim::vehicle::PartKind::Frame)
        else {
            continue;
        };
        let frame = &a.parts[owner];
        if !p.world.body_exists(frame.body) {
            continue;
        }
        let fs = p.world.body_state(frame.body);
        for &(ca, cb, impulse, point) in &hits {
            let hit_part = a.parts.iter().any(|pt| {
                matches!(
                    pt.kind,
                    fate_sim::vehicle::PartKind::Frame | fate_sim::vehicle::PartKind::Bed
                ) && (pt.colliders.contains(&ca) || pt.colliders.contains(&cb))
            });
            if !hit_part || impulse < ib.min_impulse_ns {
                continue;
            }
            // Contact point in the frame's rest (vehicle) space.
            let local = fs.rot.inverse() * (point - fs.pos);
            let point_vs = frame.pose_vs.pos + frame.pose_vs.rot * local;
            for pt in a
                .parts
                .iter()
                .filter(|pt| pt.attached && pt.kind == fate_sim::vehicle::PartKind::Panel)
            {
                if pt.pose_vs.pos.distance(point_vs) <= ib.radius_m
                    && let Some(j) = pt.joint
                    && p.world.joint_exists(j)
                {
                    p.world.remove_joint(j);
                    extra.push(PhysicsEvent::JointBroken { joint: j, impulse });
                }
            }
        }
    }
    p.events.extend(extra);
}

/// After the physics step: the impact solver boost (FATE-106, ADR 0005).
/// A frame or bed contact above `contact_impulse_ns`, or a frame velocity
/// change above `delta_v_mps` in one tick, gives every attached part body
/// `iterations` extra solver iterations for `ticks` ticks. The trigger is
/// sim state, so it is deterministic.
pub fn impact_boost(
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    couplings: Option<Res<crate::tow::Couplings>>,
) {
    let Some(mut vehicles) = vehicles else { return };
    let hits: Vec<(fate_sim::ColliderHandle, fate_sim::ColliderHandle, f32)> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::Contact { a, b, impulse, .. } => Some((*a, *b, *impulse)),
            _ => None,
        })
        .collect();
    // Vehicle-to-vehicle look-ahead (FATE-109): each vehicle's box as a
    // world-space AABB, swept by the relative velocity over the look-ahead
    // time; an overlap while closing boosts both vehicles.
    let boxes: Vec<Option<(Vec3, Vec3, Vec3)>> = vehicles
        .0
        .iter()
        .map(|e| {
            let d = e.impact_boost.as_ref()?;
            if !p.world.body_exists(e.assembly.root) {
                return None;
            }
            let s = p.world.body_state(e.assembly.root);
            let h = Vec3::new(
                d.probe_half_extents.0,
                d.probe_half_extents.1,
                d.probe_half_extents.2,
            );
            let m = fate_core::Mat3::from_quat(s.rot);
            let half = Vec3::new(
                m.x_axis.x.abs() * h.x + m.y_axis.x.abs() * h.y + m.z_axis.x.abs() * h.z,
                m.x_axis.y.abs() * h.x + m.y_axis.y.abs() * h.y + m.z_axis.y.abs() * h.z,
                m.x_axis.z.abs() * h.x + m.y_axis.z.abs() * h.y + m.z_axis.z.abs() * h.z,
            );
            Some((s.pos, half, s.lin_vel))
        })
        .collect();
    let mut closing = vec![false; boxes.len()];
    for i in 0..boxes.len() {
        let (Some((pi, hi, vi)), Some(def)) = (boxes[i], vehicles.0[i].impact_boost.as_ref())
        else {
            continue;
        };
        for j in i + 1..boxes.len() {
            let Some((pj, hj, vj)) = boxes[j] else {
                continue;
            };
            // A tractor and its trailer always overlap; they are not about
            // to collide (FATE-109).
            let (ei, ej) = (vehicles.0[i].entity, vehicles.0[j].entity);
            if couplings.as_ref().is_some_and(|c| {
                c.0.iter().any(|k| {
                    (k.tractor == ei && k.trailer == ej) || (k.tractor == ej && k.trailer == ei)
                })
            }) {
                continue;
            }
            let rel = vi - vj;
            let gap = pj - pi;
            if rel.length() < def.min_speed_mps || rel.dot(gap) <= 0.0 {
                continue;
            }
            // Swept box: i's AABB at t = 0 and at t = look-ahead, unioned.
            let end = pi + rel * def.lookahead_s;
            let lo = (pi - hi).min(end - hi);
            let hi_ = (pi + hi).max(end + hi);
            let (lo_j, hi_j) = (pj - hj, pj + hj);
            if lo.cmple(hi_j).all() && lo_j.cmple(hi_).all() {
                closing[i] = true;
                closing[j] = true;
            }
        }
    }
    for (k, entry) in vehicles.0.iter_mut().enumerate() {
        let Some(def) = entry.impact_boost.clone() else {
            continue;
        };
        let a = &entry.assembly;
        if !p.world.body_exists(a.root) {
            continue;
        }
        let frame = p.world.body_state(a.root);
        let v = frame.lin_vel;
        let dv = (v - entry.prev_vel).length();
        entry.prev_vel = v;
        // Look-ahead: sweep a vehicle-sized box along the velocity; a face-on
        // terrain hit within `lookahead_s` starts the boost before the impact.
        let speed = v.length();
        let ahead = speed > def.min_speed_mps && {
            let dir = v / speed;
            let up = frame.rot * Vec3::Y;
            let he = def.probe_half_extents;
            let shape = fate_sim::Shape::Cuboid(Vec3::new(he.0, he.1, he.2));
            // Raised so the box clears the ground it drives on.
            let pos = frame.pos + up * (he.1 + 0.3);
            let filter = fate_sim::QueryFilter {
                groups: fate_sim::CollisionGroups::new(
                    fate_sim::groups::ALL,
                    fate_sim::groups::TERRAIN,
                ),
                exclude_body: Some(a.root),
                exclude_sensors: true,
                exclude_fixed: false,
            };
            p.world
                .shape_cast(&shape, pos, frame.rot, dir, speed * def.lookahead_s, filter)
                .is_some_and(|h| h.normal.dot(-dir) > 0.7)
        };
        let hit = hits.iter().any(|&(ca, cb, imp)| {
            imp >= def.contact_impulse_ns
                && a.parts.iter().any(|pt| {
                    pt.attached && (pt.colliders.contains(&ca) || pt.colliders.contains(&cb))
                })
        });
        let set = |world: &mut fate_sim::RapierWorld, n: u32| {
            for pt in a.parts.iter().filter(|pt| pt.attached) {
                world.set_extra_solver_iterations(pt.body, n);
            }
        };
        if hit || ahead || closing[k] || dv > def.delta_v_mps {
            if entry.boost_left == 0 {
                set(&mut p.world, def.iterations);
            }
            entry.boost_left = def.ticks;
        } else if entry.boost_left > 0 {
            entry.boost_left -= 1;
            if entry.boost_left == 0 {
                set(&mut p.world, 0);
            }
        }
    }
}

/// After the physics step: every part whose joint broke becomes debris.
pub fn detach_broken_parts(
    mut commands: Commands,
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    mut q: Query<(&mut SimBody, &mut BodyShapes)>,
) {
    let Some(mut vehicles) = vehicles else {
        return;
    };
    let broken: Vec<_> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::JointBroken { joint, .. } => Some(*joint),
            _ => None,
        })
        .collect();
    for joint in broken {
        for entry in vehicles.0.iter_mut() {
            let Some(idx) = entry
                .assembly
                .parts
                .iter()
                .position(|pt| pt.attached && pt.joint == Some(joint))
            else {
                continue;
            };
            detach_part(&mut commands, &mut p.world, entry, idx, &mut q);
        }
    }
}

/// Detaches part `idx` (and the parts mounted on it) from `entry` as debris:
/// repoints each part entity at its debris body and swaps [`PartOf`] for
/// [`DebrisOf`]. Returns the part indices that came off, or none if the part
/// could not be detached.
pub fn detach_part(
    commands: &mut Commands,
    world: &mut fate_sim::RapierWorld,
    entry: &mut VehicleEntry,
    idx: usize,
    q: &mut Query<(&mut SimBody, &mut BodyShapes)>,
) -> Vec<usize> {
    let Ok(d) = vehicle::detach(world, &mut entry.assembly, idx) else {
        return Vec::new();
    };
    let mut off = Vec::new();
    for (i, body) in std::iter::once((d.part, d.body)).chain(d.carried) {
        let e = entry.parts[i];
        if let Ok((mut sb, mut shapes)) = q.get_mut(e) {
            sb.0 = body;
            let pt = &entry.assembly.parts[i];
            if shapes.shapes.is_empty() {
                // Hidden parts become visible once they break off.
                shapes.shapes = pt.shapes.clone();
            }
        }
        commands
            .entity(e)
            .remove::<PartOf>()
            .insert(DebrisOf(entry.entity));
        off.push(i);
    }
    off
}

/// The drivetrain from the mounted engine, gearbox and power cell and the
/// vehicle's diff choices; `None` if any is missing.
fn drivetrain_def(
    a: &VehicleAssembly,
    def: &VehicleDef,
    lib: &PartLibrary,
    tires: &[WheelTire],
) -> Option<DrivetrainDef> {
    use fate_sim::vehicle::PartStats;
    let spec = def.drivetrain.as_ref()?;
    let stats = |kind: fate_sim::vehicle::PartKind| {
        a.parts
            .iter()
            .find(|p| p.kind == kind)
            .and_then(|p| lib.part(&p.part_id))
            .map(|d| d.stats.clone())
    };
    let engine = match stats(fate_sim::vehicle::PartKind::Engine)? {
        PartStats::Engine(e) => e,
        _ => return None,
    };
    let gearbox = match stats(fate_sim::vehicle::PartKind::Transmission)? {
        PartStats::Gearbox(g) => g,
        _ => return None,
    };
    let battery = match stats(fate_sim::vehicle::PartKind::Battery)? {
        PartStats::Battery(b) => b,
        _ => return None,
    };
    let diff = |id: &str| match lib.part(id).map(|d| &d.stats) {
        Some(PartStats::Diff(d)) => Some(d.kind),
        _ => None,
    };
    Some(DrivetrainDef {
        engine,
        gearbox,
        front: diff(&spec.front_diff)?,
        rear: diff(&spec.rear_diff)?,
        centre: diff(&spec.centre_diff)?,
        battery,
        power: crate::power::PowerFile::builtin().cell,
        wheel_inertia: tires.first().map_or(1.0, |t| t.spin_inertia),
        axles: drive_axles(a, &spec.driven),
    })
}

/// Steps the drivetrain from the wheel spin rates and the controls, and
/// applies drag to the frame.
/// The empty cell's governor (FATE-97 follow-up): the throttle fades to 0
/// over the last 2 km/h below `empty_top_kmh`, so the floor's power climbs
/// the steepest road without making the empty vehicle fast on the flat.
fn empty_governor(def: &DrivetrainDef, charge_kwh: f32, speed_kmh: f32) -> f32 {
    if def.battery.capacity_kwh <= 0.0 || charge_kwh > 0.0 {
        return 1.0;
    }
    ((def.power.empty_top_kmh - speed_kmh) / 2.0).clamp(0.0, 1.0)
}

fn step_drivetrain(
    world: &mut fate_sim::RapierWorld,
    entry: &mut VehicleEntry,
    c: VehicleController,
    dt: f32,
) {
    let a = &entry.assembly;
    let mut omegas = vec![0.0f32; a.wheels.len()];
    for (i, w) in a.wheels.iter().enumerate() {
        if a.parts[w.part].attached {
            let s = world.body_state(w.body);
            omegas[i] = -s.ang_vel.dot(s.rot * Vec3::X);
        }
    }
    let fx = entry.effects;
    let speed_kmh = forward_speed(world, entry).abs() * 3.6;
    if let Some((def, dt_state)) = &mut entry.drivetrain {
        let throttle = if fx.engine_dead {
            0.0
        } else {
            c.throttle * empty_governor(def, dt_state.charge_kwh, speed_kmh)
        };
        // A stuck gearbox holds its gear: manual, no shifts, and reverse
        // only if it is already in reverse.
        let input = DriveInput {
            throttle,
            reverse: if fx.gear_stuck {
                dt_state.gear < 0
            } else {
                c.reverse
            },
            manual: c.manual || fx.gear_stuck,
            shift_up: c.shift_up && !fx.gear_stuck,
            shift_down: c.shift_down && !fx.gear_stuck,
            low_range: c.low_range,
            ability_kw: 0.0,
        };
        entry.wheel_torque = dt_state.step(def, dt, &omegas, &input);
        entry.drive_telemetry = dt_state.telemetry(def);
    }
    if let Some(aero) = &entry.aero {
        let f = world.body_state(a.root);
        let v = f.lin_vel;
        let speed = v.length();
        if speed > 1e-4 {
            let mass = a.attached_mass();
            // Below 0.1 m/s rolling resistance fades with speed, so a free
            // wheel's last creep dies away instead of rolling on (FATE-113:
            // a tyre spring has no sphere sunk in the ground to stop it).
            let creep = (speed / 0.1).min(1.0);
            let drag = 0.5 * aero.air_density * aero.cd_a_m2 * speed * speed
                + aero.rolling * mass * 9.81 * creep;
            // On the vehicle's centreline (FATE-104): the frame's origin can
            // sit off it (the art pickup's is 1 cm left), and drag pushed
            // there turned the pickup at speed.
            let off = a.parts.first().map_or(0.0, |p| p.pose_vs.pos.x);
            let at = f.pos + f.rot * Vec3::new(-off, 0.0, 0.0);
            world.apply_force_at(a.root, -v / speed * drag, at);
        }
    }
}

fn wheel_tires(a: &VehicleAssembly, def: &VehicleDef, lib: &PartLibrary) -> Vec<WheelTire> {
    // Link joints follow the mounts, in `def.links` order.
    let first_link = a.joints.iter().position(|j| j.child.is_none());
    a.wheels
        .iter()
        .map(|w| {
            let part = &a.parts[w.part];
            let pdef = lib.part(&part.part_id);
            let tire = pdef.and_then(|d| d.tire()).cloned();
            let spin_inertia = 0.4 * part.mass * w.radius * w.radius * part.inertia_scale;
            let hub = part.parent.map(|h| &a.parts[h]);
            let arm = a.mounted_at(&format!("ANCHOR_susp_{}", part.suffix));
            let arm_mass = arm.map_or(0.0, |i| a.parts[i].mass);
            let unsprung_kg = part.mass + hub.map_or(0.0, |h| h.mass) + 0.5 * arm_mass;
            let spring = arm.and_then(|ai| {
                let arm_body = a.parts[ai].body;
                let (ji, _) = a.joints.iter().enumerate().find(|(_, j)| {
                    j.child.is_none() && !j.rigid && (j.a == arm_body || j.b == arm_body)
                })?;
                let link = def.links.get(ji - first_link?)?;
                match link.joint.kind {
                    JointKindDef::Spring {
                        rest, stiffness, ..
                    } => Some((ji, rest, stiffness)),
                    _ => None,
                }
            });
            WheelTire {
                tire,
                spring,
                unsprung_kg,
                spin_inertia,
                state: TireState::default(),
                telemetry: TireTelemetry::default(),
                ray: None,
            }
        })
        .collect()
}

/// Wheelbase (front steering axes to the mean of the other axles' wheel
/// centres) and front kingpin track (between the steering axes), m, in
/// vehicle space at assembly.
fn steer_geometry(a: &VehicleAssembly) -> (f32, f32) {
    let steer_at = |w: &vehicle::WheelRef| -> Option<Vec3> {
        let hub = a.parts[w.part].parent?;
        let arm = a.parts[hub].parent?;
        let j = a.joints.iter().find(|j| j.child == Some(hub))?;
        let arm_pose = a.parts[arm].pose_vs;
        Some(arm_pose.pos + arm_pose.rot * j.anchor_a)
    };
    let front: Vec<&vehicle::WheelRef> = a.wheels.iter().filter(|w| w.axle == 'f').collect();
    let (Some(fl), Some(fr)) = (
        front.iter().find(|w| w.left).and_then(|w| steer_at(w)),
        front.iter().find(|w| !w.left).and_then(|w| steer_at(w)),
    ) else {
        return (0.0, 0.0);
    };
    let others: Vec<Vec3> = a
        .wheels
        .iter()
        .filter(|w| w.axle != 'f')
        .map(|w| a.parts[w.part].pose_vs.pos)
        .collect();
    let rear = others.iter().copied().sum::<Vec3>() / others.len().max(1) as f32;
    let front = 0.5 * (fl + fr);
    ((front.z - rear.z).abs(), (fl.x - fr.x).abs())
}

/// Lever of a corner's arm, m: from its pivot to where the spring acts on it.
fn arm_lever(a: &VehicleAssembly, tire: &WheelTire) -> Option<f32> {
    let (ji, _, _) = tire.spring?;
    let spring = &a.joints[ji];
    let arm = a.parts.iter().position(|p| p.body == spring.b)?;
    let mount = a.joints.iter().find(|j| j.child == Some(arm))?;
    Some(spring.anchor_b.distance(mount.anchor_b).max(0.05))
}

/// The drivetrain's view of the axles: each axle's left and right wheel, in
/// the front group if it is the `f` axle, driven if listed (all when the
/// list is empty).
fn drive_axles(a: &VehicleAssembly, driven: &[String]) -> Vec<fate_sim::drivetrain::DriveAxle> {
    let mut out = Vec::new();
    for (i, w) in a.wheels.iter().enumerate() {
        if !w.left {
            continue;
        }
        let Some(r) = a.wheels.iter().position(|x| x.axle == w.axle && !x.left) else {
            continue;
        };
        out.push(fate_sim::drivetrain::DriveAxle {
            wheels: (i, r),
            front: w.axle == 'f',
            driven: driven.is_empty() || driven.iter().any(|d| d.starts_with(w.axle)),
        });
    }
    out
}

/// Velocity of a body's point `p` (world space).
fn point_vel(s: &fate_sim::BodyState, p: Vec3) -> Vec3 {
    s.lin_vel + s.ang_vel.cross(p - s.pos)
}

/// Re-linearises each corner's spring link for this tick (FATE-107): the
/// progressive spring, end stops and two-rate damper become the joint's
/// rate, rest length and damping, so the solver keeps them implicit. Fills
/// [`VehicleEntry::susp`] either way; the tyre load uses its spring force.
fn apply_suspension(world: &mut fate_sim::RapierWorld, entry: &mut VehicleEntry) {
    let a = &entry.assembly;
    let frame = world.body_state(a.root);
    for i in 0..a.wheels.len() {
        let mut t = SuspensionTelemetry::default();
        let arm = a.parts[a.wheels[i].part]
            .parent
            .and_then(|h| a.parts[h].parent);
        if let Some(arm) = arm {
            t.arm_angle = rel_angle(frame.rot, world.body_state(a.parts[arm].body).rot, 0);
        }
        let Some((ji, rest, k)) = entry.tires[i].spring else {
            entry.susp[i] = t;
            continue;
        };
        let j = &a.joints[ji];
        if !j.alive || !world.joint_exists(j.joint) {
            entry.susp[i] = t;
            continue;
        }
        let sa = world.body_state(j.a);
        let sb = world.body_state(j.b);
        let (pa, pb) = (sa.pos + sa.rot * j.anchor_a, sb.pos + sb.rot * j.anchor_b);
        let d = pb - pa;
        let len = d.length();
        let dir = d / len.max(1e-6);
        let c = rest - len;
        let v = -(point_vel(&sb, pb) - point_vel(&sa, pa)).dot(dir);
        t.compression_m = c;
        t.travel_m = c - entry.ride_compression[i];
        t.speed_mps = v;
        match &entry.suspension {
            Some(s) => {
                let cd = if a.wheels[i].axle == 'f' {
                    &s.front
                } else {
                    &s.rear
                };
                let (f, rate) = cd.spring(k, c);
                let fd = cd.damper(v);
                let damping = if v.abs() > 1e-4 {
                    fd / v
                } else if v >= 0.0 {
                    cd.bump_low_ns_m
                } else {
                    cd.rebound_low_ns_m
                };
                // Tangent at this length: F ≈ rate · ((len + f / rate) − l).
                world.set_spring(j.joint, len + f / rate, rate, damping);
                t.spring_n = f;
                t.damper_n = fd;
                t.bump_stop = c > cd.bump_stop_at_m;
                t.droop_stop = -c > cd.droop_at_m;
            }
            None => t.spring_n = k * c,
        }
        entry.susp[i] = t;
    }
}

/// Wheel load from the anti-roll bars, N per corner: the more compressed
/// side of an axle carries `k_w (c_i − c_j)` more.
fn anti_roll_load(entry: &VehicleEntry) -> Vec<f32> {
    let mut out = vec![0.0; entry.susp.len()];
    for &(l, r, kw) in &entry.anti_roll_rate {
        let d = entry.susp[l].compression_m - entry.susp[r].compression_m;
        out[l] += kw * d;
        out[r] -= kw * d;
    }
    out
}

/// Runs the tyre model on every wheel of every vehicle (spec 06b §4).
fn apply_tires(
    world: &mut fate_sim::RapierWorld,
    model: &TireModelDef,
    surfaces: &dyn Fn(&RayHit) -> Surface,
    entry: &mut VehicleEntry,
    controls: VehicleController,
    dt: f32,
    springs: &mut Vec<RaySpring>,
) {
    let a = &entry.assembly;
    let frame = world.body_state(a.root);
    let up = frame.rot * Vec3::Y;
    let corner_mass = a.attached_mass() / 4.0;
    let caster = entry
        .controller
        .as_ref()
        .map_or(0.0, |c| c.steering.caster_trail_m);
    let arb = anti_roll_load(entry);
    for (i, w) in a.wheels.iter().enumerate() {
        let wt = &mut entry.tires[i];
        let part = &a.parts[w.part];
        let Some(stats) = &wt.tire else { continue };
        let Some(hub) = part.parent.map(|h| &a.parts[h]) else {
            continue;
        };
        // What the tyre's own spring did last tick (FATE-113).
        let last = wt.ray.and_then(|k| world.ray_spring_out().get(k).copied());
        wt.ray = None;
        if !part.attached || !hub.attached {
            wt.telemetry = TireTelemetry::default();
            continue;
        }
        // The tyre's vertical spring: a ray from the wheel centre down to
        // the ground; the sphere collider, `travel_m` smaller, is the rim's
        // backstop. A flat tyre rides on its rim. The spring is preloaded so
        // that under its nominal load the wheel centre sits at the tyre's
        // radius, as a rigid tyre's would: ride height does not change.
        if let Some(v) = stats.vertical
            && !wt.state.punctured
        {
            let nominal = stats.nominal_load_n.unwrap_or(model.nominal_load_n);
            wt.ray = Some(springs.len());
            springs.push(RaySpring {
                body: part.body,
                origin: Vec3::ZERO,
                dir: -up,
                length: w.radius + nominal / v.stiffness_n_m.max(1.0),
                max_compression: nominal / v.stiffness_n_m.max(1.0) + v.travel_m,
                stiffness: v.stiffness_n_m,
                damping: v.damping_ns_m,
                filter: QueryFilter {
                    groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
                    exclude_body: Some(part.body),
                    exclude_sensors: true,
                    exclude_fixed: false,
                },
            });
        }
        let spring_n = wt.spring.map_or(corner_mass * 9.81, |(ji, _, _)| {
            if a.joints[ji].alive {
                entry.susp[i].spring_n + arb[i]
            } else {
                0.0
            }
        });
        let braked = controls.brake > 0.0 || (controls.handbrake && w.axle != 'f');
        let jack = arm_jacking(world, a, wt, w, up, braked);
        // The estimate: the corner spring carries the contact load plus the
        // moment the tyre's longitudinal force puts on the arm (FATE-121);
        // take that out.
        let estimate = (spring_n + wt.unsprung_kg * 9.81 - jack * wt.telemetry.fx).max(0.0);
        // A compliant tyre's load is its own spring's force (FATE-113): no
        // estimate and no feedback. Squashed onto the rim, the backstop
        // carries the rest, so the estimate counts there too, but it may add
        // at most the spring's own force at the rim: the estimate holds the
        // suspension's end-stop force, a spike of several times the load.
        let load_n = match (last, stats.vertical) {
            (Some(o), Some(v)) => {
                let rim = stats.nominal_load_n.unwrap_or(model.nominal_load_n)
                    / v.stiffness_n_m.max(1.0)
                    + v.travel_m;
                if o.compression >= rim - 1e-4 {
                    o.force.max(estimate.min(o.force + v.stiffness_n_m * rim))
                } else {
                    o.force
                }
            }
            _ => estimate,
        };
        let input = tire::WheelInput {
            wheel: part.body,
            hub: hub.body,
            radius: w.radius,
            spin_inertia: wt.spin_inertia,
            tire: stats,
            load_n,
            corner_mass,
            up,
            brake_hold: braked,
            caster_trail_m: if w.axle == 'f' { caster } else { 0.0 },
        };
        wt.telemetry = tire::apply(world, model, &input, &mut wt.state, dt, surfaces);
        if let Some(o) = last {
            // From the unloaded tyre.
            wt.telemetry.deflection_m = o.compression.max(0.0);
            wt.telemetry.spring_n = o.force;
        }
    }
}

/// Below this wheel speed the foot brake holds without ABS, m/s: slip
/// ratios mean nothing near a standstill, and a parked vehicle must hold.
pub const ABS_MIN_SPEED_MPS: f32 = 3.0;

/// Ticks the ABS takes to correct a slip error: 6 (0.1 s) keeps a heavy
/// rig's wheels from chattering; 3 shook the semi's coupling.
const ABS_TICKS: f32 = 6.0;

/// The foot brake's torque on wheel `i` (FATE-121), as ABS gives it: the
/// tyre's own torque `|Fx| r` plus a correction that drives the slip ratio
/// to `abs_slip` (near peak grip) within [`ABS_TICKS`], capped by the
/// pedal's `full` torque. Each wheel's brake force then follows its own
/// load, so the lightly loaded rear does not lock first and the front keeps
/// steering. Below [`ABS_MIN_SPEED_MPS`] the pedal acts directly.
fn foot_brake(
    entry: &VehicleEntry,
    i: usize,
    full: f32,
    abs_slip: f32,
    speed: f32,
    dt: f32,
) -> f32 {
    let (Some(t), Some(w)) = (entry.tires.get(i), entry.assembly.wheels.get(i)) else {
        return full;
    };
    let tl = &t.telemetry;
    if !tl.contact || speed < ABS_MIN_SPEED_MPS {
        return full;
    }
    // Torque per unit of slip error that closes it in ABS_TICKS: a slip
    // change Δκ needs Δω = Δκ v / r.
    let gain = t.spin_inertia * speed / (w.radius * ABS_TICKS * dt);
    (tl.fx.abs() * w.radius + gain * (tl.kappa - abs_slip)).clamp(0.0, full)
}

/// How much of a braked tyre's longitudinal force the spring mistakes for
/// load (FATE-121): the spring reads `N + jack · Fx`. The brake reacts on the
/// hub or arm, so the wheel and arm turn as one about the arm's pivot, so `Fx` at the contact patch has a moment about
/// the pivot that compresses or extends the spring as a change in the normal
/// force `N` would (anti-dive, anti-lift and anti-squat).
///
/// `jack = ((d_patch × heading) · x) / ((d_patch × up) · x)`, with `d_patch`
/// from the pivot to the patch and `x` the pivot axis. 0 when the wheel is
/// not braked or has no sprung arm. An unbraked wheel passes `Fx` to the arm
/// at its axle, near the pivot's height; that small term is left out,
/// because feeding a one-tick-old `Fx` back into the load only added noise
/// over kerbs. A live axle's drive torque also reacts on the arm (the
/// pickup); its tests are calibrated without the term, so it is left out
/// too (see docs/architecture/sim.md, FATE-121).
fn arm_jacking(
    world: &fate_sim::RapierWorld,
    a: &VehicleAssembly,
    wt: &WheelTire,
    w: &vehicle::WheelRef,
    up: Vec3,
    braked: bool,
) -> f32 {
    if !braked {
        return 0.0;
    }
    let Some((ji, _, _)) = wt.spring else {
        return 0.0;
    };
    let spring = &a.joints[ji];
    let Some(arm) = a.parts.iter().position(|p| p.body == spring.b) else {
        return 0.0;
    };
    let Some(mount) = a.joints.iter().find(|j| j.child == Some(arm) && j.alive) else {
        return 0.0;
    };
    let parent = world.body_state(mount.a);
    let pivot = parent.pos + parent.rot * mount.anchor_a;
    let x = parent.rot * a.parts[arm].joint_axis.normalize_or_zero();
    let patch = world.body_state(w.body).pos - up * w.radius;
    let heading = up.cross(x).normalize_or_zero();
    let lever = (patch - pivot).cross(up).dot(x);
    if lever.abs() < 0.05 {
        return 0.0;
    }
    (patch - pivot).cross(heading).dot(x) / lever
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

/// Removes vehicle `e` from the world (FATE-46: a wreck's husk): its
/// attached parts' bodies and entities, its entry in [`Vehicles`] (later
/// vehicles move up one place) and the entity. Parts that already broke off
/// stay as debris. Does nothing if `e` is not a vehicle.
pub fn despawn_vehicle(world: &mut World, e: Entity) {
    let Some(v) = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.iter().position(|x| x.entity == e))
    else {
        return;
    };
    let entry = world.resource_mut::<Vehicles>().0.remove(v);
    let attached: Vec<(BodyHandle, Entity)> = entry
        .assembly
        .parts
        .iter()
        .zip(&entry.parts)
        .filter(|(p, _)| p.attached)
        .map(|(p, pe)| (p.body, *pe))
        .collect();
    {
        let mut p = world.resource_mut::<Physics>();
        for (b, _) in &attached {
            if p.world.body_exists(*b) {
                p.world.remove_body(*b);
            }
        }
    }
    if let Some(mut t) = world.get_resource_mut::<crate::terrain::Terrain>() {
        t.focus
            .retain(|(b, _)| !attached.iter().any(|(x, _)| x == b));
    }
    for (_, pe) in attached {
        if world.get_entity(pe).is_ok() {
            world.despawn(pe);
        }
    }
    if world.get_entity(e).is_ok() {
        world.despawn(e);
    }
}

/// Turns each vehicle's controls into joint motors and anti-roll torques,
/// before the physics step:
///
/// - **Steering:** the target angle is `−steer × steer_limit(speed)`; the
///   commanded angle moves toward it at most `rate_rad_s`; each front hub's
///   motor drives its angle to the command with a proportional gain.
/// - **Drivetrain (FATE-24):** the wheel torques from
///   [`fate_sim::drivetrain`] go through the spin-joint motors; the brake
///   holds all four wheels and the handbrake the rear two. Drag acts on the frame.
/// - **Anti-roll bars:** a torque `k (θ_left − θ_right)` twists the two arms
///   of an axle toward each other about the frame's X axis.
#[allow(clippy::too_many_arguments)] // Bevy system: one parameter per resource.
pub fn apply_vehicle_controls(
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    model: Option<Res<TireModel>>,
    surfaces: Option<Res<GroundSurfaces>>,
    terrain: Option<Res<crate::terrain::Terrain>>,
    origin: Option<Res<fate_core::WorldOrigin>>,
    couplings: Option<ResMut<crate::tow::Couplings>>,
    mut power: Option<ResMut<crate::power::PowerState>>,
    mut q: Query<(&VehicleController, &mut ControlState, Option<&DriverInput>)>,
    aliens: Option<Res<crate::ability_systems::Aliens>>,
) {
    let Some(mut vehicles) = vehicles else { return };
    let dt = p.cfg.dt;
    // Voxel terrain (FATE-28): a ray that hits a terrain collider reads the
    // material just under the hit point.
    let origin = origin.map(|o| *o).unwrap_or_default();
    let surface_of = |h: &RayHit| -> Surface {
        if let Some(t) = &terrain
            && t.colliders.owns(h.body)
        {
            let (_, m) = t.world.sample(origin.to_world(h.point - h.normal * 0.05));
            if let Some(props) = fate_world::MaterialTable::builtin().get(m) {
                return surface_from_world(props.surface);
            }
        }
        surfaces.as_ref().map_or(Surface::Asphalt, |s| s.at(h))
    };
    // A towed vehicle brakes with its tractor, after the air brakes' lag
    // (FATE-109).
    let mut couplings = couplings;
    if let Some(c) = couplings.as_mut() {
        c.step_brakes(&p.world, dt, |e| q.get(e).map_or(0.0, |(c, _, _)| c.brake));
    }
    let mut springs = Vec::new();
    for entry in vehicles.0.iter_mut() {
        // At LOD tier 2 and 3 its parts are set aside (§20, `crate::lod`).
        if !entry.full_sim() {
            continue;
        }
        let tow_brake = couplings.as_ref().and_then(|c| c.brake_for(entry.entity));
        if p.world.body_exists(entry.assembly.root) {
            apply_suspension(&mut p.world, entry);
        }
        if let (Some(model), Some(_)) = (&model, &surfaces)
            && p.world.body_exists(entry.assembly.root)
        {
            let mut controls = against_travel(
                q.get(entry.entity).map(|(c, _, _)| *c).unwrap_or_default(),
                forward_speed(&p.world, entry),
            );
            if let Some(b) = tow_brake {
                controls.brake = b;
            }
            apply_tires(
                &mut p.world,
                &model.0,
                &surface_of,
                entry,
                controls,
                dt,
                &mut springs,
            );
        }
        if p.world.body_exists(entry.assembly.root) {
            let controls = against_travel(
                q.get(entry.entity).map(|(c, _, _)| *c).unwrap_or_default(),
                forward_speed(&p.world, entry),
            );
            step_drivetrain(&mut p.world, entry, controls, dt);
            // The power cell: grid-point charging and the readout (FATE-97).
            if let Some(ps) = power.as_deref_mut() {
                let s = p.world.body_state(entry.assembly.root);
                let o = origin;
                crate::power::tick(ps, entry, s.pos, s.lin_vel.length(), o, dt);
            }
        }
        let entry = &*entry;
        let a = &entry.assembly;
        if !p.world.body_exists(a.root) {
            continue;
        }
        let frame = p.world.body_state(a.root);
        let forward = frame.lin_vel.dot(frame.rot * Vec3::NEG_Z);
        if let (Some(def), Ok((c, mut st, driver))) = (&entry.controller, q.get_mut(entry.entity)) {
            let speed = frame.lin_vel.length();
            let s = &def.steering;
            // With the wheel near centre the hold eases off, so the tyres'
            // aligning torque (pneumatic plus caster trail) centres the wheels.
            // Only at speed: parked or crawling, the hold stays firm.
            let at_speed = ((speed - 3.0) / 5.0).clamp(0.0, 1.0);
            let centring = (1.0 - c.steer.abs() / 0.1).clamp(0.0, 1.0) * at_speed;
            let mut target = -c.steer * steer_limit(s, speed);
            // Added only when set, so a vehicle without trim keeps its exact
            // arithmetic (adding 0.0 turns a -0.0 command into +0.0).
            if s.trim_rad != 0.0 {
                target += s.trim_rad;
            }
            let hold_torque = s.max_torque_nm + (s.centred_torque_nm - s.max_torque_nm) * centring;
            // Sync (FATE-53, 07a §12): the driver's chips raise the steering
            // rate by stat × 0.15%.
            let rate = match driver
                .and_then(|d| crate::ability_systems::chips_of(aliens.as_deref(), d.0))
            {
                Some(t) => s.rate_rad_s * crate::abilities::chips().steer_mult(&t),
                None => s.rate_rad_s,
            };
            let step = rate * dt;
            st.steer_cmd += (target - st.steer_cmd).clamp(-step, step);
            let (wheelbase, track) = entry.steer_geometry;
            let angles = s.wheel_angles(st.steer_cmd, wheelbase, track);
            // The front axle steers: left wheel k = 0, right k = 1. First each
            // hub's angle error.
            let mut hubs: Vec<(usize, usize, JointHandle, usize, f32)> = Vec::with_capacity(2);
            for (wi, w) in a.wheels.iter().enumerate().filter(|(_, w)| w.axle == 'f') {
                let k = if w.left { 0 } else { 1 };
                let Some(hub) = a.parts[w.part].parent else {
                    continue;
                };
                let part = &a.parts[hub];
                // Only hubs on a steering joint (a trailer's front axle is fixed).
                if !part
                    .anchor
                    .as_deref()
                    .is_some_and(|n| n.starts_with("ANCHOR_steer"))
                {
                    continue;
                }
                let (Some(joint), Some(arm)) = (part.joint, part.parent) else {
                    continue;
                };
                if !part.attached || !p.world.joint_exists(joint) {
                    continue;
                }
                let ra = p.world.body_state(a.parts[arm].body).rot;
                let rh = p.world.body_state(part.body).rot;
                // Bump steer: a compressed wheel steers outward (left wheel
                // left, right wheel right) for a positive coefficient.
                let outward = if k == 0 { 1.0 } else { -1.0 };
                let bump = s.bump_steer_rad_per_m * entry.susp[wi].travel_m * outward;
                let err = angles[k] + bump - twist_angle(ra, rh, part.joint_axis);
                hubs.push((k, hub, joint, arm, err));
            }
            // Tie rods (FATE-109): the rack may go soft around centre (hands
            // off), but toe may not. Split the errors into the common part
            // (steering) and the differential part (toe): the hold torque
            // rises from the soft hold to the full hold with the toe's share,
            // so drive torque at the scrub radius cannot splay the wheels.
            let (e_c, e_d) = match hubs.as_slice() {
                [l, r] => (0.5 * (l.4 + r.4), 0.5 * (l.4 - r.4)),
                _ => (0.0, 0.0),
            };
            let toe_share = e_d.abs() / (e_c.abs() + e_d.abs() + 1e-4);
            let hold = hold_torque + (s.max_torque_nm - hold_torque) * toe_share;
            for &(k, hub, joint, arm, err) in &hubs {
                let part = &a.parts[hub];
                // Anti-windup: the integral term may add at most 0.5 rad/s.
                let cap = 0.5 / s.integral_gain.max(1e-6);
                st.steer_integral[k] = (st.steer_integral[k] + err * dt).clamp(-cap, cap);
                let rate = s.gain * err + s.integral_gain * st.steer_integral[k];
                p.world.set_motor(joint, rate, hold);
                if s.damper_nms_rad > 0.0 {
                    let arm_s = p.world.body_state(a.parts[arm].body);
                    let hub_s = p.world.body_state(part.body);
                    let axis = arm_s.rot * part.joint_axis.normalize_or_zero();
                    let w = (hub_s.ang_vel - arm_s.ang_vel).dot(axis);
                    let t = axis * (-s.damper_nms_rad * w);
                    p.world.apply_torque(part.body, t);
                    p.world.apply_torque(a.parts[arm].body, -t);
                }
            }
            let b = &def.brakes;
            let abs_slip = model.as_ref().map_or(-0.12, |m| m.0.abs_slip);
            for (i, w) in a.wheels.iter().enumerate() {
                if !a.parts[w.part].attached || !p.world.joint_exists(w.joint) {
                    continue;
                }
                let rear = w.axle != 'f';
                let brake = tow_brake.unwrap_or(against_travel(*c, forward).brake);
                if brake > 0.0 {
                    let full = b.brake_torque_nm * brake;
                    let speed = p.world.body_state(w.body).lin_vel.length();
                    let t = foot_brake(entry, i, full, abs_slip, speed, dt);
                    p.world.set_motor(w.joint, 0.0, t);
                } else if c.handbrake && rear {
                    p.world.set_motor(w.joint, 0.0, b.handbrake_torque_nm);
                } else {
                    // The drivetrain torque goes through the spin joint's
                    // motor: a target far beyond any speed, in the torque's
                    // direction, with the torque as the limit (forward spin
                    // is negative about +X).
                    let t = entry.wheel_torque[i];
                    let target = if t >= 0.0 { -400.0 } else { 400.0 };
                    p.world.set_motor(w.joint, target, t.abs());
                    // The motor reacts on the hub, as a live axle does. With
                    // the diff on the chassis, move the reaction there, so the
                    // arm carries only the tyre's force and the chassis pitches.
                    if let Some(hub) = a.parts[w.part].parent
                        && t != 0.0
                        && entry.reaction == fate_sim::vehicle::DriveReaction::Chassis
                    {
                        let hub_rot = p.world.body_state(a.parts[hub].body).rot;
                        let axis = hub_rot * a.parts[w.part].joint_axis.normalize_or_zero();
                        p.world.apply_torque(a.parts[hub].body, axis * -t);
                        p.world.apply_torque(a.root, axis * t);
                    }
                }
            }
        }
        let axis = frame.rot * Vec3::X;
        for &(l, r, k) in &entry.anti_roll {
            let (pl, pr) = (&a.parts[l], &a.parts[r]);
            if !pl.attached || !pr.attached {
                continue;
            }
            let tl = rel_angle(frame.rot, p.world.body_state(pl.body).rot, 0);
            let tr = rel_angle(frame.rot, p.world.body_state(pr.body).rot, 0);
            let torque = k * (tl - tr);
            p.world.apply_torque(pl.body, axis * -torque);
            p.world.apply_torque(pr.body, axis * torque);
        }
    }
    // Every vehicle's tyre springs, cast again each substep (FATE-113).
    p.world.set_ray_springs(&springs);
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
            apply_vehicle_controls.in_set(PreStep::Vehicles),
            (impact_boost, impact_breakage, detach_broken_parts)
                .chain()
                .in_set(PostStep::Impacts),
        )
            .in_set(fate_core::FixedUpdate),
    );
}
