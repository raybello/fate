//! The crawler excavator (FATE-52, Mission 2 "Running Water"): a machine
//! the alien possesses to dig the channel. Its rig is five kinematic bodies
//! (`data/excavator.ron`), one per node of
//! `assets/props/excavator/excavator.glb`:
//!
//! - the **undercarriage** follows the ground on its tracks: Drive turns it
//!   on the spot and moves it along its heading, and it pitches and rolls
//!   with the ground under the four track ends;
//! - the **house** slews on the ring (`BUTTON_VERB_C` / `BUTTON_VERB_D`,
//!   verbs 3 and 4);
//! - the **boom** luffs (`BUTTON_VERB_A` / `BUTTON_VERB_B`, verbs 1 and 2);
//! - the **stick** and **bucket** run a dig stroke while Interact is held:
//!   the stick pulls in and the bucket curls, and they return when it is
//!   let go. While the stroke advances with the teeth in the ground, the
//!   teeth remove a sphere of terrain every few ticks.
//!
//! **The hydraulic stall.** Every part collides with vehicles, cargo and
//! debris, but a kinematic body pushes with unlimited force, so the rig
//! never moves into one: each tick every part is swept along its motion
//! against those groups, and if any would hit, nothing moves that tick.
//! A body already touching may move away from it.

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedUpdate, Quat, Tick, Vec3, WorldOrigin};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld,
    QueryFilter, Shape, groups,
};
use fate_world::{Edit, EditOp, Material, WorldData};
use serde::Deserialize;

use crate::crane::{BUTTON_VERB_C, BUTTON_VERB_D};
use crate::physics::Physics;
use crate::possess::{BUTTON_VERB_A, BUTTON_VERB_B, Possessable, Possession};
use crate::scavenge::BUTTON_INTERACT;
use crate::terrain::{EditSource, Terrain};

/// `data/excavator.ron`.
pub const EXCAVATOR: (&str, &str) = (
    "data/excavator.ron",
    include_str!("../../../data/excavator.ron"),
);

/// The rig's parts, root first: (node, index into [`Excavator::bodies`]).
pub const PARTS: [&str; 5] = ["excavator", "house", "boom", "stick", "bucket"];

/// A collision box in a part's frame.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hull {
    /// Half extents, m.
    pub half: (f32, f32, f32),
    /// Centre, m.
    pub centre: (f32, f32, f32),
}

/// A box per part.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Hulls {
    /// The undercarriage.
    pub base: Hull,
    /// The house.
    pub house: Hull,
    /// The boom.
    pub boom: Hull,
    /// The stick.
    pub stick: Hull,
    /// The bucket.
    pub bucket: Hull,
}

impl Hulls {
    /// In [`PARTS`] order.
    pub fn all(&self) -> [Hull; 5] {
        [self.base, self.house, self.boom, self.stick, self.bucket]
    }
}

/// How a machine's treads look as they run (FATE-135): drawn by the
/// client as a belt of grooves around each tread mesh's loop, which the
/// renderer takes from the mesh's bounds, so a new tracked machine needs
/// only this.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TreadLook {
    /// The glb nodes that are treads, left then right (they follow the
    /// left and right track speeds).
    pub nodes: Vec<String>,
    /// Groove spacing along the belt, m.
    pub pitch_m: f32,
    /// How much a groove darkens the tread, 0..1.
    pub groove: f32,
    /// How far the tread's texture gives way to plain worn-steel links,
    /// 0..1.
    pub flatten: f32,
    /// The links' worn-steel grey (linear albedo).
    pub plate: f32,
    /// The loop's axis in the mesh's space (0 = x, 2 = z) when it is not
    /// the longer of the two.
    #[serde(default)]
    pub axis: Option<u8>,
    /// Per tread, the glb nodes that turn with it (road wheels, idler,
    /// sprocket, top rollers), each about its own x axis at its origin, by
    /// the track's distance over the node's largest radius about that axis.
    #[serde(default)]
    pub wheels: Vec<Vec<String>>,
}

/// Excavator tuning (`data/excavator.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ExcavatorRules {
    /// Format version (1).
    pub version: u32,
    /// The rig's glb (streamed for drawing; the sim reads only this file).
    pub model: String,
    /// Track speed, m/s.
    pub drive_mps: f32,
    /// Turn rate on the spot, rad/s.
    pub turn_rad_s: f32,
    /// Track centre lines apart, m.
    pub track_gauge_m: f32,
    /// Ground length each track touches, m.
    pub track_length_m: f32,
    /// Slew rate, rad/s.
    pub slew_rad_s: f32,
    /// Boom rate, rad/s.
    pub boom_rad_s: f32,
    /// Boom limits, degrees.
    pub boom_deg: (f32, f32),
    /// Boom angle when placed, degrees.
    pub rest_boom_deg: f32,
    /// Stick angle at stroke 0 and 1, degrees.
    pub stick_deg: (f32, f32),
    /// Bucket angle at stroke 0 and 1, degrees.
    pub bucket_deg: (f32, f32),
    /// Full stroke time, s.
    pub stroke_s: f32,
    /// Return time, s.
    pub return_s: f32,
    /// Dig sphere radius, m.
    pub dig_radius_m: f32,
    /// Ticks between digs.
    pub dig_every_ticks: u32,
    /// Slew ring height above the ground, m.
    pub ring_height_m: f32,
    /// Boom foot in the house frame, m.
    pub boom_foot: (f32, f32, f32),
    /// Boom foot to tip, m.
    pub boom_m: f32,
    /// Stick pivot to tip, m.
    pub stick_m: f32,
    /// Bucket pivot to teeth, m.
    pub bucket_m: f32,
    /// Collision boxes.
    pub hulls: Hulls,
    /// The treads' look (FATE-135; drawing only).
    pub treads: TreadLook,
}

impl ExcavatorRules {
    /// Parses and checks `data/excavator.ron`.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if r.boom_deg.0 >= r.boom_deg.1 {
            return Err("boom_deg must be (min, max)".into());
        }
        if r.stroke_s <= 0.0 || r.return_s <= 0.0 || r.dig_every_ticks == 0 {
            return Err("stroke_s, return_s and dig_every_ticks must be positive".into());
        }
        Ok(r)
    }

    /// The built-in rules.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<ExcavatorRules> = OnceLock::new();
        R.get_or_init(|| Self::parse(EXCAVATOR.1).expect("data/excavator.ron"))
    }

    /// Stick and bucket angles (rad) at `stroke`.
    pub fn stroke_angles(&self, stroke: f32) -> (f32, f32) {
        let s = stroke.clamp(0.0, 1.0);
        let lerp = |(a, b): (f32, f32)| (a + (b - a) * s).to_radians();
        (lerp(self.stick_deg), lerp(self.bucket_deg))
    }

    /// Every part's pose, root first, for the undercarriage at `base` and
    /// the joint state.
    pub fn poses(&self, base: Isometry, slew: f32, boom: f32, stroke: f32) -> [Isometry; 5] {
        let (stick, bucket) = self.stroke_angles(stroke);
        let then = |a: Isometry, pos: Vec3, rot: Quat| Isometry {
            pos: a.pos + a.rot * pos,
            rot: a.rot * rot,
        };
        let house = then(
            base,
            Vec3::new(0.0, self.ring_height_m, 0.0),
            Quat::from_rotation_y(slew),
        );
        let boom_p = then(
            house,
            Vec3::from(self.boom_foot),
            Quat::from_rotation_x(boom),
        );
        let stick_p = then(
            boom_p,
            Vec3::new(0.0, 0.0, -self.boom_m),
            Quat::from_rotation_x(stick),
        );
        let bucket_p = then(
            stick_p,
            Vec3::new(0.0, 0.0, -self.stick_m),
            Quat::from_rotation_x(bucket),
        );
        [base, house, boom_p, stick_p, bucket_p]
    }

    /// The bucket's teeth for a bucket pose.
    pub fn teeth(&self, bucket: &Isometry) -> Vec3 {
        bucket.pos + bucket.rot * Vec3::new(0.0, 0.0, -self.bucket_m)
    }
}

/// An excavator's state.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Excavator {
    /// One kinematic body per part, in [`PARTS`] order.
    pub bodies: [BodyHandle; 5],
    /// Heading about +Y, rad (0 faces −Z).
    pub yaw: f32,
    /// House slew relative to the undercarriage, rad.
    pub slew: f32,
    /// Boom angle, rad.
    pub boom: f32,
    /// Dig stroke, 0 (open) to 1 (curled).
    pub stroke: f32,
    /// Left and right track speeds, m/s (for the tread's motion).
    pub tracks: [f32; 2],
    /// Digs so far.
    pub digs: u32,
    /// Ticks the stall held the rig.
    pub stalls: u32,
}

/// The ground height under `(x, z)` (local), searched within 4 m of
/// `hint`: the zero of the terrain's signed distance, by bisection. `None`
/// where the terrain is not loaded (it reads as air).
pub fn ground_y(world: &WorldData, origin: &WorldOrigin, x: f32, z: f32, hint: f32) -> Option<f32> {
    let d = |y: f32| world.sample_exact(origin.to_world(Vec3::new(x, y, z))).0;
    let (mut lo, mut hi) = (hint - 4.0, hint + 4.0);
    if d(lo) >= 0.0 || d(hi) <= 0.0 {
        return None;
    }
    for _ in 0..18 {
        let mid = 0.5 * (lo + hi);
        if d(mid) < 0.0 {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

/// The undercarriage's pose on the ground at `(x, z)` facing `yaw`: its
/// height is the mean of the ground under the four track ends, and it
/// pitches and rolls with them. Where the ground is not loaded it keeps
/// `prev`'s height and tilt.
fn ground_pose(
    r: &ExcavatorRules,
    world: &WorldData,
    origin: &WorldOrigin,
    x: f32,
    z: f32,
    yaw: f32,
    prev: &Isometry,
) -> Isometry {
    let heading = Quat::from_rotation_y(yaw);
    let (hx, hz) = (0.5 * r.track_gauge_m, 0.5 * r.track_length_m);
    let corner = |sx: f32, sz: f32| {
        let p = Vec3::new(x, 0.0, z) + heading * Vec3::new(sx * hx, 0.0, sz * hz);
        ground_y(world, origin, p.x, p.z, prev.pos.y)
    };
    let (Some(fl), Some(fr), Some(bl), Some(br)) = (
        corner(-1.0, -1.0),
        corner(1.0, -1.0),
        corner(-1.0, 1.0),
        corner(1.0, 1.0),
    ) else {
        return Isometry {
            pos: Vec3::new(x, prev.pos.y, z),
            rot: prev.rot,
        };
    };
    let y = 0.25 * (fl + fr + bl + br);
    // Front higher pitches the nose up (about +X); left higher rolls about −Z.
    let pitch = libm::atan2f(0.5 * ((fl + fr) - (bl + br)), r.track_length_m);
    let roll = libm::atan2f(0.5 * ((fl + bl) - (fr + br)), r.track_gauge_m);
    Isometry {
        pos: Vec3::new(x, y, z),
        rot: heading * Quat::from_rotation_x(pitch) * Quat::from_rotation_z(-roll),
    }
}

/// The groups the rig never pushes into.
const PUSHED: u32 = groups::VEHICLE | groups::CARGO | groups::DEBRIS;

/// Spawns an excavator on the ground at `pos` (local) facing `yaw`, boom
/// at its rest angle and the stroke open. Returns its entity, a [`Possessable`]
/// (`possess.excavator`).
pub fn spawn_in(world: &mut World, pos: Vec3, yaw: f32) -> Entity {
    let r = ExcavatorRules::builtin();
    let base = Isometry {
        pos,
        rot: Quat::from_rotation_y(yaw),
    };
    let boom = r.rest_boom_deg.to_radians();
    let poses = r.poses(base, 0.0, boom, 0.0);
    let mut bodies = [BodyHandle(0); 5];
    let mut entities = Vec::with_capacity(5);
    for (i, (hull, pose)) in r.hulls.all().iter().zip(poses).enumerate() {
        let shape = Shape::Cuboid(Vec3::from(hull.half));
        let local = Isometry {
            pos: Vec3::from(hull.centre),
            rot: Quat::IDENTITY,
        };
        let body = {
            let mut p = world.resource_mut::<Physics>();
            let b = p.world.add_body(&BodyDesc {
                kind: BodyKind::Kinematic,
                pos: pose.pos,
                rot: pose.rot,
                ..Default::default()
            });
            let mut c = ColliderDesc::new(shape.clone());
            c.offset = local.pos;
            c.friction = 1.0;
            // Like world geometry: it holds cargo and blocks vehicles.
            c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
            p.world.add_collider(b, &c);
            b
        };
        bodies[i] = body;
        let e = crate::physics::track_in(world, body, BodyKind::Kinematic, vec![(shape, local)]);
        world
            .entity_mut(e)
            .insert(crate::structure::StructureModel {
                model: r.model.clone(),
                node: PARTS[i].into(),
                local: Isometry::IDENTITY,
            });
        entities.push(e);
    }
    let root = entities[0];
    world.entity_mut(root).insert((
        Possessable {
            def: "possess.excavator".into(),
            body: bodies[0],
            radius: 2.6,
        },
        Excavator {
            bodies,
            yaw,
            slew: 0.0,
            boom,
            stroke: 0.0,
            tracks: [0.0; 2],
            digs: 0,
            stalls: 0,
        },
    ));
    root
}

/// Whether moving every part from `from` to `to` would push into a vehicle,
/// cargo or debris: each part's box is swept along its centre's motion.
fn would_push(
    world: &dyn PhysicsWorld,
    r: &ExcavatorRules,
    from: &[Isometry; 5],
    to: &[Isometry; 5],
) -> bool {
    // Terrain chunks belong to every group, so fixed bodies are left out
    // explicitly; the rig's own parts are TERRAIN-only, so the groups leave
    // them out.
    let filter = QueryFilter {
        groups: CollisionGroups::new(groups::ALL, PUSHED),
        exclude_fixed: true,
        ..Default::default()
    };
    for (i, hull) in r.hulls.all().iter().enumerate() {
        let c = Vec3::from(hull.centre);
        let a = from[i].pos + from[i].rot * c;
        let b = to[i].pos + to[i].rot * c;
        let d = b - a;
        let len = d.length();
        if len < 1e-6 {
            continue;
        }
        let dir = d / len;
        let shape = Shape::Cuboid(Vec3::from(hull.half));
        if let Some(hit) = world.shape_cast(&shape, a, to[i].rot, dir, len, filter) {
            // Already touching and moving away from it: allowed.
            let leaving = hit.toi <= 1e-3 && dir.dot(hit.normal) >= 0.0;
            if !leaving {
                return true;
            }
        }
    }
    false
}

/// Drives every excavator: the one the alien possesses from its input, the
/// others hold still. Runs before the physics step.
#[allow(clippy::too_many_arguments)]
pub fn excavator_control(
    tick: Res<Tick>,
    possession: Option<Res<Possession>>,
    inputs: Option<Res<CurrentInputs>>,
    origin: Option<Res<WorldOrigin>>,
    mut terrain: Option<ResMut<Terrain>>,
    mut physics: ResMut<Physics>,
    mut q: Query<(Entity, &mut Excavator)>,
) {
    let r = ExcavatorRules::builtin();
    let dt = physics.cfg.dt;
    let origin = origin.map(|o| *o).unwrap_or_default();
    for (e, mut x) in &mut q {
        let player = possession.as_ref().and_then(|p| p.in_machine(e));
        let ours = player.is_some();
        let input = inputs
            .as_ref()
            .zip(player)
            .map(|(i, p)| i.slot(p.slot))
            .unwrap_or_default();
        let held = |bit: u32| ours && input.buttons & bit != 0;
        let axis = |a: bool, b: bool| f32::from(u8::from(a)) - f32::from(u8::from(b));
        let (throttle, steer) = if ours {
            (input.throttle_f32(), input.steer_f32())
        } else {
            (0.0, 0.0)
        };
        let from: [Isometry; 5] = x.bodies.map(|b| {
            let s = physics.world.body_state(b);
            Isometry {
                pos: s.pos,
                rot: s.rot,
            }
        });
        // The tracks.
        let w = -steer * r.turn_rad_s;
        let yaw = x.yaw + w * dt;
        let v = throttle * r.drive_mps;
        let ahead = Quat::from_rotation_y(yaw) * Vec3::new(0.0, 0.0, -v * dt);
        let (nx, nz) = (from[0].pos.x + ahead.x, from[0].pos.z + ahead.z);
        let base = match terrain.as_deref() {
            Some(t) => ground_pose(r, &t.world, &origin, nx, nz, yaw, &from[0]),
            None => Isometry {
                pos: Vec3::new(nx, from[0].pos.y, nz),
                rot: Quat::from_rotation_y(yaw),
            },
        };
        // The arm.
        let slew = x.slew + axis(held(BUTTON_VERB_C), held(BUTTON_VERB_D)) * r.slew_rad_s * dt;
        let boom = (x.boom + axis(held(BUTTON_VERB_A), held(BUTTON_VERB_B)) * r.boom_rad_s * dt)
            .clamp(r.boom_deg.0.to_radians(), r.boom_deg.1.to_radians());
        let stroke = if held(BUTTON_INTERACT) {
            (x.stroke + dt / r.stroke_s).min(1.0)
        } else {
            (x.stroke - dt / r.return_s).max(0.0)
        };
        let to = r.poses(base, slew, boom, stroke);
        let moved = (0..5).any(|i| {
            from[i].pos.distance_squared(to[i].pos) > 1e-12
                || from[i].rot.dot(to[i].rot).abs() < 1.0 - 1e-9
        });
        if moved && would_push(&physics.world, r, &from, &to) {
            // The stall: nothing moves this tick.
            x.stalls += 1;
            x.tracks = [0.0; 2];
            for b in x.bodies {
                let mut s = physics.world.body_state(b);
                s.lin_vel = Vec3::ZERO;
                s.ang_vel = Vec3::ZERO;
                s.sleeping = false;
                physics.world.set_body_state(b, &s);
            }
            continue;
        }
        let digging = stroke > x.stroke;
        x.tracks = [v - w * 0.5 * r.track_gauge_m, v + w * 0.5 * r.track_gauge_m];
        x.yaw = yaw;
        x.slew = slew;
        x.boom = boom;
        x.stroke = stroke;
        for (i, b) in x.bodies.iter().enumerate() {
            let mut s = physics.world.body_state(*b);
            s.lin_vel = (to[i].pos - from[i].pos) / dt;
            let dq = to[i].rot * from[i].rot.inverse();
            let (axis, angle) = dq.to_axis_angle();
            let angle = if angle > std::f32::consts::PI {
                angle - std::f32::consts::TAU
            } else {
                angle
            };
            s.ang_vel = axis * (angle / dt);
            s.pos = to[i].pos;
            s.rot = to[i].rot;
            // A body copied at rest reads `sleeping`; passing that back would
            // put it to sleep again every tick.
            s.sleeping = false;
            physics.world.set_body_state(*b, &s);
        }
        // The teeth dig while the stroke advances in the ground. A replay
        // feeds the recorded edits instead.
        if digging
            && tick.0.is_multiple_of(r.dig_every_ticks)
            && let Some(t) = terrain.as_deref_mut()
            && t.source == EditSource::Live
        {
            let teeth = r.teeth(&to[4]);
            let at = origin.to_world(teeth);
            if t.world.sample_exact(at).0 < 0.0 {
                t.pending.push(Edit::sphere(
                    at,
                    r.dig_radius_m,
                    EditOp::Remove,
                    Material::Air,
                ));
                x.digs += 1;
            }
        }
    }
}

/// Adds [`excavator_control`] to the fixed step, before the physics step.
pub fn install(app: &mut App) {
    app.fixed.add_systems(
        excavator_control
            .in_set(FixedUpdate)
            .in_set(crate::physics::PreStep::Machines)
            .after(crate::possess::drive_machines)
            .after(crate::crane::CraneSet),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rules_parse_and_the_stroke_reaches_below_the_tracks() {
        let r = ExcavatorRules::builtin();
        let base = Isometry {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
        };
        // Boom level, stroke open: the teeth are far ahead.
        let open = r.poses(base, 0.0, 0.0, 0.0);
        let t0 = r.teeth(&open[4]);
        assert!(t0.z < -6.0, "{t0}");
        // Boom down, stroke curled: the teeth reach below the ground.
        let low = r.poses(base, 0.0, r.boom_deg.0.to_radians(), 0.5);
        let t1 = r.teeth(&low[4]);
        assert!(t1.y < 0.0, "{t1}");
        // Slew turns the arm about the ring.
        let side = r.poses(base, std::f32::consts::FRAC_PI_2, 0.0, 0.0);
        assert!(r.teeth(&side[4]).x < -6.0, "{}", r.teeth(&side[4]));
    }
}
