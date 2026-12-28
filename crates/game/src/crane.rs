//! The mobile crane (FATE-125): a utility vehicle whose rig is three parts
//! in its vehicle data (`data/vehicles/crane_k51.ron`):
//!
//! - the **turntable** on a motorised hinge about the vertical (slew);
//! - the **boom** on a motorised, limited hinge (luff);
//! - the **hook** with its magnet on a ball joint at the boom tip, so gravity
//!   swings it: a pendulum that follows the boom, the slew and the truck.
//!
//! [`crane_control`] runs before the physics step. For the crane that holds
//! the player's [`DriverInput`] it turns the input into motor speeds:
//! `BUTTON_VERB_A` / `BUTTON_VERB_B` (1 / 2) raise and lower the boom,
//! `BUTTON_VERB_C` / `BUTTON_VERB_D` (3 / 4) slew left and right. A crane
//! nobody drives holds its pose. Interact works the magnet: a press with an
//! item under the magnet ([`magnet_target`]) pulls it onto the magnet face
//! and fixes it there, so it hangs and swings with the hook; holding
//! Interact for `drop_hold_s` with an item on lets it go. Tuning is in
//! `data/crane.ron`.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, Quat, Vec3};
use fate_sim::{BodyHandle, Isometry, JointDesc, JointHandle, JointKind, PhysicsWorld, Shape};
use serde::Deserialize;

use crate::physics::{BodyShapes, Physics, SimBody};
use crate::possess::{BUTTON_VERB_A, BUTTON_VERB_B};
use crate::scavenge::BUTTON_INTERACT;
use crate::vehicle::{DriverInput, PartOf, Vehicles};

/// `InputFrame::buttons` bit: a possessed machine's third verb (3; the crane
/// slews left).
pub const BUTTON_VERB_C: u32 = 1 << 9;
/// `InputFrame::buttons` bit: the fourth verb (4; the crane slews right).
pub const BUTTON_VERB_D: u32 = 1 << 10;

/// The crane parts, by part id.
pub const TURNTABLE: &str = "crane_k51.turntable";
/// The boom part.
pub const BOOM: &str = "crane_k51.boom";
/// The hook (with the magnet) part.
pub const HOOK: &str = "crane_k51.hook";

/// `data/crane.ron`.
pub const CRANE: (&str, &str) = ("data/crane.ron", include_str!("../../../data/crane.ron"));

/// Crane tuning (`data/crane.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CraneRules {
    /// Format version (1).
    pub version: u32,
    /// Slew speed, rad/s.
    pub slew_rad_s: f32,
    /// Slew acceleration, rad/s².
    pub slew_accel_rad_s2: f32,
    /// Slew stiffness, N·m/rad.
    pub slew_kp: f32,
    /// Slew damping, N·m·s/rad.
    pub slew_kd: f32,
    /// Slew torque limit, N·m.
    pub slew_max_torque_nm: f32,
    /// Luff speed, rad/s.
    pub luff_rad_s: f32,
    /// Luff acceleration, rad/s².
    pub luff_accel_rad_s2: f32,
    /// Luff target range from the stowed angle, rad.
    pub luff_limits: (f32, f32),
    /// Luff stiffness, N·m/rad.
    pub luff_kp: f32,
    /// Luff damping, N·m·s/rad.
    pub luff_kd: f32,
    /// Luff torque limit, N·m.
    pub luff_max_torque_nm: f32,
    /// Drag on the hook's swing relative to the boom tip, N·s/m.
    pub sway_damping_n_s_m: f32,
    /// The magnet face below the hook body's origin, m.
    pub magnet_face_m: f32,
    /// Horizontal reach of the magnet from its face's centre, m.
    pub magnet_radius_m: f32,
    /// How far below the face an item's top may be, m.
    pub magnet_reach_m: f32,
    /// Heaviest item it lifts, kg.
    pub magnet_max_kg: f32,
    /// Hold Interact this long to drop, s.
    pub drop_hold_s: f32,
}

impl CraneRules {
    /// Parses `data/crane.ron`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported crane rules version {}", r.version));
        }
        Ok(r)
    }

    /// The compiled-in rules.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<CraneRules> = OnceLock::new();
        R.get_or_init(|| Self::parse(CRANE.1).expect("data/crane.ron"))
    }
}

/// One crane's rig, found in [`Vehicles`] by part id.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rig {
    /// Index in [`Vehicles`].
    pub vehicle: usize,
    /// The vehicle entity.
    pub entity: Entity,
    /// Frame, turntable, boom and hook bodies.
    pub frame: BodyHandle,
    /// The turntable.
    pub turntable: BodyHandle,
    /// The boom.
    pub boom: BodyHandle,
    /// The hook with the magnet.
    pub hook: BodyHandle,
    /// The slew and luff joints.
    pub slew: JointHandle,
    /// The luff joint.
    pub luff: JointHandle,
    /// The rope's top on the boom (boom-local) and its end on the hook
    /// (hook-local).
    pub rope: (Vec3, Vec3),
}

/// Every crane in [`Vehicles`] with its rig attached.
pub fn rigs(world: &World) -> Vec<Rig> {
    let Some(vs) = world.get_resource::<Vehicles>() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for (vi, v) in vs.0.iter().enumerate() {
        let a = &v.assembly;
        let find = |id: &str| a.parts.iter().find(|p| p.part_id == id && p.attached);
        let (Some(t), Some(b), Some(h)) = (find(TURNTABLE), find(BOOM), find(HOOK)) else {
            continue;
        };
        let (Some(slew), Some(luff)) = (t.joint, b.joint) else {
            continue;
        };
        let rope = a
            .joints
            .iter()
            .find(|j| j.b == h.body)
            .map_or((Vec3::ZERO, Vec3::ZERO), |j| (j.anchor_a, j.anchor_b));
        out.push(Rig {
            vehicle: vi,
            entity: v.entity,
            frame: a.root,
            turntable: t.body,
            boom: b.body,
            hook: h.body,
            slew,
            luff,
            rope,
        });
    }
    out
}

/// Whether vehicle `e` is a crane (has the rig's turntable).
pub fn is_crane(world: &World, e: Entity) -> bool {
    world.get_resource::<Vehicles>().is_some_and(|vs| {
        vs.0.iter().any(|v| {
            v.entity == e
                && v.assembly
                    .parts
                    .iter()
                    .any(|p| p.part_id == TURNTABLE && p.attached)
        })
    })
}

/// An item on a crane's magnet.
#[derive(Clone, Debug, PartialEq)]
pub struct Held {
    /// The item's body.
    pub body: BodyHandle,
    /// Its entity.
    pub entity: Entity,
    /// The fixing joint.
    pub joint: JointHandle,
}

/// Magnet state per crane (by vehicle entity).
#[derive(Resource, Clone, Debug, Default)]
pub struct Magnets {
    /// What each crane holds.
    pub held: BTreeMap<Entity, Held>,
    /// Ticks Interact has been held, per crane.
    pub interact_ticks: BTreeMap<Entity, u32>,
    /// Interact must be released before the next press counts.
    pub needs_release: BTreeMap<Entity, bool>,
    /// Target (slew, luff) angles per crane, rad.
    pub targets: BTreeMap<Entity, (f32, f32)>,
    /// How fast those targets move now (slew, luff), rad/s: they ramp up and
    /// down at the rules' accelerations.
    pub rates: BTreeMap<Entity, (f32, f32)>,
}

/// What the magnet did, for missions and the HUD.
#[derive(Clone, Debug, PartialEq)]
pub enum MagnetEvent {
    /// An item stuck to the magnet.
    Attached {
        /// The crane.
        crane: Entity,
        /// The item's entity.
        item: Entity,
        /// Its body.
        body: BodyHandle,
        /// The cargo prefab id, if it was lifted out of a bed.
        from_cargo: Option<String>,
    },
    /// An item was let go.
    Dropped {
        /// The crane.
        crane: Entity,
        /// The item's entity.
        item: Entity,
    },
}

/// Magnet events. Cleared every tick unless `keep` is set.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct MagnetEvents {
    /// Events, oldest first.
    pub events: Vec<MagnetEvent>,
    /// Keep them across ticks.
    pub keep: bool,
}

/// The crane systems.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct CraneSet;

/// Schedules the crane systems. Call after [`crate::vehicle::install`].
pub fn install(app: &mut App) {
    app.world.init_resource::<Magnets>();
    app.world.init_resource::<MagnetEvents>();
    app.fixed.add_systems(
        crane_control
            .in_set(CraneSet)
            .in_set(crate::physics::PreStep::Machines)
            .after(crate::possess::drive_machines)
            .in_set(FixedUpdate),
    );
}

/// The magnet face's centre and the hook's down axis, in local coordinates.
pub fn magnet_face(world: &World, rig: &Rig) -> (Vec3, Vec3) {
    let s = world.resource::<Physics>().world.body_state(rig.hook);
    let down = s.rot * Vec3::NEG_Y;
    (s.pos + down * CraneRules::builtin().magnet_face_m, down)
}

/// The rope's two ends (boom tip, hook), local coordinates: what the client
/// draws.
pub fn rope_ends(world: &World, rig: &Rig) -> (Vec3, Vec3) {
    let p = &world.resource::<Physics>().world;
    let b = p.body_state(rig.boom);
    let h = p.body_state(rig.hook);
    (b.pos + b.rot * rig.rope.0, h.pos + h.rot * rig.rope.1)
}

/// What the client draws for one crane: its rope, and the magnet's target
/// (centre and half-extents) while nothing is held.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Overlay {
    /// The crane's vehicle entity.
    pub crane: Entity,
    /// The rope's two ends (boom tip, hook).
    pub rope: (Vec3, Vec3),
    /// The item E would pick up now.
    pub target: Option<(Vec3, Vec3)>,
    /// An item is on the magnet.
    pub holding: bool,
}

/// [`Overlay`] for every crane.
pub fn overlays(world: &World) -> Vec<Overlay> {
    if world.get_resource::<Physics>().is_none() {
        return Vec::new();
    }
    rigs(world)
        .iter()
        .map(|rig| {
            let holding = world
                .get_resource::<Magnets>()
                .is_some_and(|m| m.held.contains_key(&rig.entity));
            Overlay {
                crane: rig.entity,
                rope: rope_ends(world, rig),
                target: if holding {
                    None
                } else {
                    magnet_target(world, rig).map(|(_, _, c, h)| (c, h))
                },
                holding,
            }
        })
        .collect()
}

/// The slew angle (turntable about the frame's up axis) and the luff angle
/// (boom about its pivot, positive raised), radians.
pub fn angles(world: &World, rig: &Rig) -> (f32, f32) {
    let p = &world.resource::<Physics>().world;
    let f = p.body_state(rig.frame).rot;
    let t = p.body_state(rig.turntable).rot;
    let b = p.body_state(rig.boom).rot;
    let rel_t = f.inverse() * t;
    let fwd = rel_t * Vec3::NEG_Z;
    let slew = libm::atan2f(-fwd.x, -fwd.z);
    let rel_b = t.inverse() * b;
    let bf = rel_b * Vec3::NEG_Z;
    let luff = libm::atan2f(bf.y, -bf.z);
    (slew, luff)
}

/// Half-extents of a body's first cuboid shape, or a 0.3 m box.
fn half_of(shapes: &BodyShapes) -> Vec3 {
    shapes
        .shapes
        .iter()
        .find_map(|(s, _)| match s {
            Shape::Cuboid(h) => Some(*h),
            _ => None,
        })
        .unwrap_or(Vec3::splat(0.3))
}

/// The item the crane's magnet would pick up now: a loose dynamic body
/// that is not a vehicle part, or cargo in a bed (welded to it or not),
/// whose top is under the magnet face, within reach. Returns its entity,
/// its body (`None` for welded cargo, which has none until it is taken),
/// its centre and its half-extents.
pub fn magnet_target(world: &World, rig: &Rig) -> Option<(Entity, Option<BodyHandle>, Vec3, Vec3)> {
    let r = CraneRules::builtin();
    let (face, _) = magnet_face(world, rig);
    let p = &world.resource::<Physics>().world;
    let mut best: Option<(f32, Entity, Option<BodyHandle>, Vec3, Vec3)> = None;
    for e in world.iter_entities() {
        let Some(shapes) = e.get::<BodyShapes>() else {
            continue;
        };
        if shapes.kind != fate_sim::BodyKind::Dynamic || e.contains::<PartOf>() {
            continue;
        }
        let (body, pos) = match (e.get::<SimBody>(), e.get::<crate::cargo::CargoFollow>()) {
            (Some(sb), _) if p.body_exists(sb.0) && sb.0 != rig.hook => {
                (Some(sb.0), p.body_state(sb.0).pos)
            }
            (None, Some(_)) if e.contains::<crate::cargo::CargoItem>() => {
                let Some(t) = e.get::<fate_core::Transform>() else {
                    continue;
                };
                (None, t.pos)
            }
            _ => continue,
        };
        let half = half_of(shapes);
        if 8.0 * half.x * half.y * half.z * 1000.0 > r.magnet_max_kg {
            // A crude mass check: a box of water-dense material.
            continue;
        }
        let top = pos + Vec3::new(0.0, half.y, 0.0);
        let horiz = Vec3::new(top.x - face.x, 0.0, top.z - face.z).length();
        let below = face.y - top.y;
        if horiz > r.magnet_radius_m || !(-0.3..=r.magnet_reach_m).contains(&below) {
            continue;
        }
        let score = horiz + 0.5 * below.max(0.0);
        if best.is_none_or(|b| score < b.0) {
            best = Some((score, e.id(), body, pos, half));
        }
    }
    best.map(|(_, e, b, pos, half)| (e, b, pos, half))
}

fn press(world: &mut World, rig: &Rig, interact: bool) {
    let r = CraneRules::builtin();
    let mut m = world.resource::<Magnets>().clone();
    let e = rig.entity;
    let ticks = m.interact_ticks.entry(e).or_insert(0);
    let needs = m.needs_release.entry(e).or_insert(false);
    if !interact {
        *ticks = 0;
        *needs = false;
        *world.resource_mut::<Magnets>() = m;
        return;
    }
    if *needs {
        *world.resource_mut::<Magnets>() = m;
        return;
    }
    *ticks += 1;
    let drop_ticks = (r.drop_hold_s * fate_core::TICK_HZ as f32).round() as u32;
    let mut events = Vec::new();
    if let Some(h) = m.held.get(&e).cloned() {
        if *ticks >= drop_ticks.max(1) {
            let mut p = world.resource_mut::<Physics>();
            if p.world.joint_exists(h.joint) {
                p.world.remove_joint(h.joint);
            }
            m.held.remove(&e);
            *m.needs_release.get_mut(&e).expect("set") = true;
            events.push(MagnetEvent::Dropped {
                crane: e,
                item: h.entity,
            });
        }
    } else if *ticks == 1
        && let Some((item, body, _, half)) = magnet_target(world, rig)
        && let Some((body, from_cargo)) = match body {
            // Cargo comes out of its bed's manifest as a loose body first.
            _ if world.get::<crate::cargo::CargoItem>(item).is_some() => {
                crate::cargo::take_item(world, item).map(|(b, id)| (b, Some(id)))
            }
            Some(b) => Some((b, None)),
            None => None,
        }
    {
        // Pull the item onto the face, then fix it there.
        let (face, down) = magnet_face(world, rig);
        let hook_rot = world.resource::<Physics>().world.body_state(rig.hook).rot;
        let mut p = world.resource_mut::<Physics>();
        let mut s = p.world.body_state(body);
        s.pos = face + down * (half.y + 0.01);
        s.rot = hook_rot;
        s.lin_vel = p.world.body_state(rig.hook).lin_vel;
        s.ang_vel = Vec3::ZERO;
        s.sleeping = false;
        p.world.set_body_state(body, &s);
        let mut d = JointDesc::new(
            rig.hook,
            body,
            Isometry {
                pos: Vec3::new(0.0, -r.magnet_face_m, 0.0),
                rot: Quat::IDENTITY,
            },
            Isometry {
                pos: Vec3::new(0.0, half.y + 0.01, 0.0),
                rot: Quat::IDENTITY,
            },
            JointKind::Fixed,
        );
        d.break_impulse = None;
        let joint = p.world.add_joint(&d);
        m.held.insert(
            e,
            Held {
                body,
                entity: item,
                joint,
            },
        );
        *m.needs_release.get_mut(&e).expect("set") = true;
        events.push(MagnetEvent::Attached {
            crane: e,
            item,
            body,
            from_cargo,
        });
    }
    *world.resource_mut::<Magnets>() = m;
    world.resource_mut::<MagnetEvents>().events.extend(events);
}

/// Before the physics step: crane motors from the driver's input, and the
/// magnet. See the module docs.
pub fn crane_control(world: &mut World) {
    {
        let mut ev = world.resource_mut::<MagnetEvents>();
        if !ev.keep {
            ev.events.clear();
        }
    }
    let r = CraneRules::builtin().clone();
    // Items whose body went away (loaded as cargo, despawned) are let go.
    {
        let mut m = world.resource::<Magnets>().clone();
        let p = &world.resource::<Physics>().world;
        m.held
            .retain(|_, h| p.body_exists(h.body) && p.joint_exists(h.joint));
        *world.resource_mut::<Magnets>() = m;
    }
    for rig in rigs(world) {
        let input = world.get::<DriverInput>(rig.entity).and_then(|d| {
            world
                .get_resource::<CurrentInputs>()
                .and_then(|i| i.0.get(d.0).copied())
        });
        let (luff, slew, interact) = match input {
            Some(f) => {
                let on = |b: u32| f32::from(u8::from(f.buttons & b != 0));
                (
                    on(BUTTON_VERB_A) - on(BUTTON_VERB_B),
                    on(BUTTON_VERB_C) - on(BUTTON_VERB_D),
                    f.buttons & BUTTON_INTERACT != 0,
                )
            }
            None => (0.0, 0.0, false),
        };
        let dt = fate_core::DT;
        let (slew_now, luff_now) = angles(world, &rig);
        let ((mut slew_t, mut luff_t), (mut slew_w, mut luff_w)) = {
            let m = world.resource::<Magnets>();
            (
                m.targets
                    .get(&rig.entity)
                    .copied()
                    .unwrap_or((slew_now, luff_now)),
                m.rates.get(&rig.entity).copied().unwrap_or((0.0, 0.0)),
            )
        };
        let ramp = |w: f32, want: f32, accel: f32| w + (want - w).clamp(-accel * dt, accel * dt);
        slew_w = ramp(slew_w, slew * r.slew_rad_s, r.slew_accel_rad_s2);
        luff_w = ramp(luff_w, luff * r.luff_rad_s, r.luff_accel_rad_s2);
        slew_t += slew_w * dt;
        let luff_free = luff_t + luff_w * dt;
        luff_t = luff_free.clamp(r.luff_limits.0, r.luff_limits.1);
        if luff_t != luff_free {
            luff_w = 0.0;
        }
        {
            let mut m = world.resource_mut::<Magnets>();
            m.targets.insert(rig.entity, (slew_t, luff_t));
            m.rates.insert(rig.entity, (slew_w, luff_w));
        }
        let (tip, _) = rope_ends(world, &rig);
        let p = &mut world.resource_mut::<Physics>().world;
        let f = p.body_state(rig.frame);
        let t = p.body_state(rig.turntable);
        let b = p.body_state(rig.boom);
        // Slew: about the frame's up axis; the error wraps round.
        let up = f.rot * Vec3::Y;
        let mut e = slew_t - slew_now;
        e = e - core::f32::consts::TAU * libm::roundf(e / core::f32::consts::TAU);
        let w = (t.ang_vel - f.ang_vel).dot(up);
        let tau =
            (r.slew_kp * e - r.slew_kd * w).clamp(-r.slew_max_torque_nm, r.slew_max_torque_nm);
        p.apply_torque(rig.turntable, up * tau);
        p.apply_torque(rig.frame, -up * tau);
        // Luff: about the turntable's cross axis (+X raises the boom).
        let cross = t.rot * Vec3::X;
        let e = luff_t - luff_now;
        let w = (b.ang_vel - t.ang_vel).dot(cross);
        let tau =
            (r.luff_kp * e - r.luff_kd * w).clamp(-r.luff_max_torque_nm, r.luff_max_torque_nm);
        p.apply_torque(rig.boom, cross * tau);
        p.apply_torque(rig.turntable, -cross * tau);
        // Sway damping: drag on the hook's horizontal speed relative to the
        // boom tip, reacting on the boom.
        let h = p.body_state(rig.hook);
        let tip_v = b.lin_vel + b.ang_vel.cross(tip - b.pos);
        let rel = h.lin_vel - tip_v;
        let drag = -Vec3::new(rel.x, 0.0, rel.z) * r.sway_damping_n_s_m;
        p.apply_force_at(rig.hook, drag, h.pos);
        p.apply_force_at(rig.boom, -drag, tip);
        // The joint motors stay off: the torques above do the work.
        p.set_motor(rig.luff, 0.0, 0.0);
        p.set_motor(rig.slew, 0.0, 0.0);
        if input.is_some() {
            press(world, &rig, interact);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_parse() {
        let r = CraneRules::builtin();
        assert!(r.slew_rad_s > 0.0 && r.luff_rad_s > 0.0 && r.magnet_face_m > 1.0);
        assert!(CraneRules::parse(&CRANE.1.replace("version: 1", "version: 2")).is_err());
    }
}
