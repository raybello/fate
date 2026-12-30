//! Getting a rolled-over vehicle back on its wheels (owner's rule,
//! 2026-12-30), in every mission and activity.
//!
//! The driver holds [`BUTTON_SELF_RIGHT`] for `hold_s` while the vehicle lies
//! upside down or on its side. It is then put back on its wheels where it
//! lies, along the ground, facing the way it did, at rest; for `cooldown_s`
//! it cannot do it again. The numbers are `data/self_right.ron`.
//!
//! It runs in the fixed step from the tick's input alone, so the server
//! decides and a predicting client agrees: [`SelfRight`] is part of
//! [`crate::rewind`]'s state. Nothing is written until a vehicle is righted,
//! so a match in which nobody does it steps exactly as before.
//!
//! **No damage.** Every attached part goes to its rest pose with no velocity,
//! [`SelfRightRules::clearance_m`] above the ground, so there is no fall to
//! take damage from. A wall or another vehicle in the way moves the spot
//! aside; with no room anywhere near, the hold waits at full until there is.

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{CurrentInputs, Quat, Tick, Vec3};
use fate_sim::vehicle::{iso_inv, iso_mul};
use fate_sim::{CollisionGroups, Isometry, PhysicsWorld, QueryFilter, Shape, groups};
use serde::Deserialize;

use crate::damage::Wrecked;
use crate::physics::Physics;
use crate::tow::Couplings;
use crate::vehicle::{DriverInput, VehicleEntry, Vehicles};

/// `InputFrame::buttons` bit: put the vehicle back on its wheels (hold).
pub const BUTTON_SELF_RIGHT: u32 = 1 << 16;

/// `data/self_right.ron`, compiled in.
pub const SELF_RIGHT: &str = include_str!("../../../data/self_right.ron");

/// `data/self_right.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SelfRightRules {
    /// Format version (1).
    pub version: u32,
    /// The up axis' world y at or below which it is rolled over.
    pub up_y: f32,
    /// It must move slower than this, m/s.
    pub max_mps: f32,
    /// Hold time, s.
    pub hold_s: f32,
    /// Time until the next, s.
    pub cooldown_s: f32,
    /// How far above the ground the wheels are put, m.
    pub clearance_m: f32,
    /// How far aside it may go for room, m, nearest first.
    pub aside_m: Vec<f32>,
}

impl SelfRightRules {
    /// Parses and checks `data/self_right.ron`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if !(-1.0..1.0).contains(&r.up_y) || r.hold_s <= 0.0 || r.cooldown_s < 0.0 {
            return Err("up_y from -1 to below 1, a hold time, a cooldown of 0 or more".into());
        }
        if r.max_mps <= 0.0 || r.clearance_m < 0.0 || r.aside_m.iter().any(|d| *d <= 0.0) {
            return Err("a speed, a clearance of 0 or more, distances above 0".into());
        }
        Ok(r)
    }

    /// The compiled-in rules.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<SelfRightRules> = OnceLock::new();
        R.get_or_init(|| Self::parse(SELF_RIGHT).expect("data/self_right.ron"))
    }

    /// Ticks to hold.
    pub fn hold_ticks(&self) -> u32 {
        crate::ai::ticks(self.hold_s).max(1)
    }

    /// Ticks between two.
    pub fn cooldown_ticks(&self) -> u32 {
        crate::ai::ticks(self.cooldown_s)
    }
}

/// A vehicle's progress ([`VehicleEntry::self_right`]).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct SelfRight {
    /// Ticks the button has been held while rolled over.
    pub held: u32,
    /// The first tick it may be righted again.
    pub ready_tick: u32,
    /// Times it was righted.
    pub count: u32,
}

/// What the HUD shows ([`status`]).
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct SelfRightStatus {
    /// It lies on its side or its roof.
    pub rolled_over: bool,
    /// The hold, 0 to 1.
    pub progress: f32,
    /// Cooldown left, s.
    pub cooldown_s: f32,
    /// Cooldown left as a share of the whole.
    pub cooldown_frac: f32,
}

/// The pose of `e`'s vehicle space now, from its frame.
fn vehicle_pose(p: &Physics, e: &VehicleEntry) -> Isometry {
    let s = p.world.body_state(e.assembly.root);
    let frame = Isometry {
        pos: s.pos,
        rot: s.rot,
    };
    iso_mul(&frame, &iso_inv(&e.assembly.parts[0].pose_vs))
}

/// Whether `e` lies on its side or its roof, all but still.
pub fn rolled_over(rules: &SelfRightRules, p: &Physics, e: &VehicleEntry) -> bool {
    p.world.body_exists(e.assembly.root)
        && (vehicle_pose(p, e).rot * Vec3::Y).y <= rules.up_y
        && p.world.body_state(e.assembly.root).lin_vel.length() < rules.max_mps
}

/// How the vehicle driven from input `slot` stands with it.
pub fn status(world: &World, slot: usize) -> Option<SelfRightStatus> {
    let rules = SelfRightRules::builtin();
    let p = world.get_resource::<Physics>()?;
    let now = world.get_resource::<Tick>()?.0;
    let e = world.get_resource::<Vehicles>()?.0.iter().find(|e| {
        world.get::<DriverInput>(e.entity) == Some(&DriverInput(slot))
            && world.get::<Wrecked>(e.entity).is_none()
    })?;
    let left = e.self_right.ready_tick.saturating_sub(now);
    Some(SelfRightStatus {
        rolled_over: e.lod_tier < 2 && rolled_over(rules, p, e),
        progress: (e.self_right.held as f32 / rules.hold_ticks() as f32).min(1.0),
        cooldown_s: left as f32 / fate_core::TICK_HZ as f32,
        cooldown_frac: (left as f32 / rules.cooldown_ticks().max(1) as f32).min(1.0),
    })
}

/// A box in vehicle space.
#[derive(Copy, Clone, Debug, PartialEq)]
struct Bounds {
    lo: Vec3,
    hi: Vec3,
}

impl Bounds {
    const NONE: Self = Self {
        lo: Vec3::INFINITY,
        hi: Vec3::NEG_INFINITY,
    };

    fn add(&mut self, p: Vec3) {
        self.lo = self.lo.min(p);
        self.hi = self.hi.max(p);
    }

    fn add_box(&mut self, at: &Isometry, half: Vec3) {
        for i in 0..8 {
            let s = |bit: u32| if i & bit == 0 { -1.0 } else { 1.0 };
            self.add(at.pos + at.rot * (half * Vec3::new(s(1), s(2), s(4))));
        }
    }

    fn add_shape(&mut self, at: &Isometry, shape: &Shape) {
        match shape {
            Shape::Ball(r) => self.add_box(at, Vec3::splat(*r)),
            Shape::Cuboid(h) => self.add_box(at, *h),
            Shape::Capsule { half_h, r } => self.add_box(at, Vec3::new(*r, half_h + r, *r)),
            Shape::Cylinder { half_h, r } => self.add_box(at, Vec3::new(*r, *half_h, *r)),
            Shape::ConvexHull(points) | Shape::TriMesh { verts: points, .. } => {
                for v in points {
                    self.add(at.pos + at.rot * *v);
                }
            }
            Shape::HeightField { .. } => {}
        }
    }
}

/// The attached parts' box.
fn bounds(e: &VehicleEntry) -> Bounds {
    let mut b = Bounds::NONE;
    for part in e.assembly.parts.iter().filter(|p| p.attached) {
        for (shape, at) in &part.shapes {
            b.add_shape(&iso_mul(&part.pose_vs, at), shape);
        }
    }
    b
}

/// What stands still: terrain, buildings, walls.
fn ground() -> QueryFilter {
    QueryFilter {
        groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
        ..QueryFilter::default()
    }
}

/// The turn that takes +Y to the unit vector `n` (not −Y) the short way.
fn up_to(n: Vec3) -> Quat {
    let c = Vec3::Y.cross(n);
    Quat::from_xyzw(c.x, c.y, c.z, 1.0 + n.y).normalize()
}

/// The upright turn that faces along `f`'s ground direction (−Z is forward).
fn facing(f: Vec3) -> Quat {
    let d = Vec3::new(f.x, 0.0, f.z).normalize_or(Vec3::NEG_Z);
    // Half the turn about Y from −Z to `d`, without trigonometry.
    if d.z > 0.9999 {
        return Quat::from_xyzw(0.0, 1.0, 0.0, 0.0);
    }
    Quat::from_xyzw(0.0, -d.x, 0.0, 1.0 - d.z).normalize()
}

/// The pose of `e`'s vehicle space on its wheels with its middle over `at`,
/// on the ground found there; `None` without ground under every wheel.
fn stand(
    rules: &SelfRightRules,
    p: &Physics,
    e: &VehicleEntry,
    yaw: Quat,
    at: Vec3,
) -> Option<Isometry> {
    let feet: Vec<Vec3> = e
        .assembly
        .wheels
        .iter()
        .map(|w| e.assembly.parts[w.part].pose_vs.pos - Vec3::Y * w.radius)
        .collect();
    let mid = feet.iter().copied().sum::<Vec3>() / feet.len().max(1) as f32;
    let (mut floor, mut n) = (Vec::new(), Vec3::ZERO);
    for f in &feet {
        let off = yaw * Vec3::new(f.x - mid.x, 0.0, f.z - mid.z);
        let hit = p
            .world
            .raycast(at + off + Vec3::Y * 1.5, Vec3::NEG_Y, 8.0, ground())
            .filter(|h| h.toi > 0.01)?;
        floor.push(hit.point);
        n += hit.normal;
    }
    if floor.is_empty() {
        return None;
    }
    let n = n.normalize_or(Vec3::Y);
    // Too steep to stand on: put it level instead of along a wall.
    let n = if n.y > 0.7 { n } else { Vec3::Y };
    let rot = (up_to(n) * yaw).normalize();
    let pos = at - rot * mid;
    let up = feet
        .iter()
        .zip(&floor)
        .map(|(f, g)| (*g - (pos + rot * *f)).dot(n))
        .fold(f32::NEG_INFINITY, f32::max);
    Some(Isometry {
        pos: pos + n * (up + rules.clearance_m),
        rot,
    })
}

/// Whether `e` fits at `at`: no wall in its box, and no vehicle but those in
/// `rig`.
fn fits(p: &Physics, vs: &[VehicleEntry], rig: &[usize], e: &VehicleEntry, at: &Isometry) -> bool {
    let mut b = bounds(e);
    // From the wheels' centres up: the ground may be uneven under them.
    let axle = e
        .assembly
        .wheels
        .iter()
        .map(|w| e.assembly.parts[w.part].pose_vs.pos.y)
        .fold(b.lo.y, f32::max);
    b.lo.y = axle.min(b.hi.y - 0.1);
    let half = (b.hi - b.lo) * 0.5;
    let centre = iso_mul(at, &Isometry::from_pos((b.hi + b.lo) * 0.5));
    let shape = Shape::Cuboid(half);
    if p.world
        .shape_cast(&shape, centre.pos, centre.rot, Vec3::Y, 0.02, ground())
        .is_some()
    {
        return false;
    }
    let mut mine = Bounds::NONE;
    mine.add_box(&centre, half);
    !vs.iter().enumerate().any(|(i, v)| {
        !rig.contains(&i)
            && p.world.body_exists(v.assembly.root)
            && p.world
                .body_bounds(v.assembly.root)
                .is_some_and(|(lo, hi)| lo.cmplt(mine.hi).all() && mine.lo.cmplt(hi).all())
    })
}

/// Where the vehicles in `rig` (the driven one, then what it tows) go.
fn spot(
    rules: &SelfRightRules,
    p: &Physics,
    vs: &[VehicleEntry],
    rig: &[usize],
) -> Option<Vec<Isometry>> {
    let e = &vs[rig[0]];
    let now = vehicle_pose(p, e);
    // Standing on its nose or tail it has no heading: its roof's will do.
    let nose = now.rot * Vec3::NEG_Z;
    let yaw = facing(if nose.y.abs() < 0.95 {
        nose
    } else {
        now.rot * Vec3::Y
    });
    let b = bounds(e);
    let mut middle = now.pos + now.rot * ((b.hi + b.lo) * 0.5);
    middle.y = p.world.body_state(e.assembly.root).pos.y;
    let d = std::f32::consts::FRAC_1_SQRT_2;
    let ways = [
        (1.0, 0.0),
        (-1.0, 0.0),
        (0.0, 1.0),
        (0.0, -1.0),
        (d, d),
        (-d, d),
        (d, -d),
        (-d, -d),
    ];
    let aside = rules
        .aside_m
        .iter()
        .flat_map(|m| ways.map(|(x, z)| Vec3::new(x * m, 0.0, z * m)));
    std::iter::once(Vec3::ZERO).chain(aside).find_map(|off| {
        let mut out = vec![stand(rules, p, e, yaw, middle + yaw * off)?];
        for pair in rig.windows(2) {
            // A trailer straight behind, its kingpin on the hitch.
            let (t, r) = (&vs[pair[0]], &vs[pair[1]]);
            let (i, hitch, _) = t.hitch.as_ref()?;
            let hitch = iso_mul(&t.assembly.parts[*i].pose_vs, hitch);
            let pin = iso_mul(&r.assembly.parts[0].pose_vs, r.kingpin.as_ref()?);
            let at = iso_mul(out.last()?, &Isometry::from_pos(hitch.pos - pin.pos));
            out.push(at);
        }
        rig.iter()
            .zip(&out)
            .all(|(i, at)| fits(p, vs, rig, &vs[*i], at))
            .then_some(out)
    })
}

/// Puts every attached part of `e` at its rest pose with `e`'s vehicle space
/// at `at`, all at rest.
pub fn place(p: &mut Physics, e: &mut VehicleEntry, at: &Isometry) {
    for part in e.assembly.parts.iter().filter(|p| p.attached) {
        if !p.world.body_exists(part.body) {
            continue;
        }
        let to = iso_mul(at, &part.pose_vs);
        let mut s = p.world.body_state(part.body);
        (s.pos, s.rot) = (to.pos, to.rot);
        (s.lin_vel, s.ang_vel) = (Vec3::ZERO, Vec3::ZERO);
        s.sleeping = false;
        p.world.set_body_state(part.body, &s);
    }
    // The impact check compares velocities across a tick.
    e.prev_vel = Vec3::ZERO;
}

/// Counts the hold and rights the vehicle when it is long enough.
pub fn self_right(
    tick: Option<Res<Tick>>,
    inputs: Option<Res<CurrentInputs>>,
    couplings: Option<Res<Couplings>>,
    drivers: Query<&DriverInput, Without<Wrecked>>,
    mut p: ResMut<Physics>,
    mut vehicles: ResMut<Vehicles>,
) {
    let rules = SelfRightRules::builtin();
    let now = tick.map_or(0, |t| t.0);
    let Some(inputs) = inputs else { return };
    for i in 0..vehicles.0.len() {
        let e = &vehicles.0[i];
        let pressed = drivers
            .get(e.entity)
            .ok()
            .and_then(|d| inputs.0.get(d.0))
            .is_some_and(|f| f.buttons & BUTTON_SELF_RIGHT != 0);
        // Tiers 2 and 3 have set their parts aside ([`crate::lod`]).
        let counts = pressed
            && e.lod_tier < 2
            && now >= e.self_right.ready_tick
            && rolled_over(rules, &p, e);
        if !counts {
            if e.self_right.held > 0 {
                vehicles.0[i].self_right.held = 0;
            }
            continue;
        }
        let held = (e.self_right.held + 1).min(rules.hold_ticks());
        vehicles.0[i].self_right.held = held;
        if held < rules.hold_ticks() {
            continue;
        }
        let mut rig = vec![i];
        while let Some(next) = couplings.as_ref().and_then(|c| {
            let last = vehicles.0[*rig.last()?].entity;
            let c =
                c.0.iter()
                    .find(|c| c.tractor == last && p.world.joint_exists(c.joint))?;
            vehicles.0.iter().position(|v| v.entity == c.trailer)
        }) && !rig.contains(&next)
        {
            rig.push(next);
        }
        let Some(places) = spot(rules, &p, &vehicles.0, &rig) else {
            continue;
        };
        for (v, at) in rig.iter().zip(&places) {
            place(&mut p, &mut vehicles.0[*v], at);
        }
        let s = &mut vehicles.0[i].self_right;
        s.held = 0;
        s.ready_tick = now + rules.cooldown_ticks();
        s.count += 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_are_the_owners() {
        let r = SelfRightRules::builtin();
        assert_eq!((r.hold_ticks(), r.cooldown_ticks()), (120, 600));
        assert!(SelfRightRules::parse("(version: 2)").is_err());
    }

    #[test]
    fn facing_keeps_the_heading_and_stands_up() {
        for f in [
            Vec3::NEG_Z,
            Vec3::Z,
            Vec3::X,
            Vec3::NEG_X,
            Vec3::new(0.6, 0.5, -0.8),
            Vec3::new(-0.3, -0.2, 0.9),
        ] {
            let q = facing(f);
            let want = Vec3::new(f.x, 0.0, f.z).normalize();
            assert!(
                (q * Vec3::NEG_Z - want).length() < 1e-2,
                "{f}: {}",
                q * Vec3::NEG_Z
            );
            assert!((q * Vec3::Y - Vec3::Y).length() < 1e-5);
        }
        let n = Vec3::new(0.3, 0.9, -0.2).normalize();
        assert!((up_to(n) * Vec3::Y - n).length() < 1e-5);
    }
}
