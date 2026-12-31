//! LOD tiers (spec Phase 1 §20), by distance to the nearest player.
//!
//! - **Tier 0**: a vehicle a player is in. Full simulation.
//! - **Tier 1**: other vehicles within `near_m` (150 m). Full simulation:
//!   every part body, joint, tyre and the drivetrain, exactly as tier 0.
//! - **Tier 2**: out to `chassis_m` (600 m). One chassis body on ray wheels:
//!   the frame carries the whole vehicle's mass, each corner is a ray spring
//!   (FATE-113's, from the corner) with brush-model tyre forces. The other
//!   part bodies are disabled and follow the frame.
//! - **Tier 3**: beyond. Its pose only: every body disabled, velocities kept.
//!
//! Switching keeps the pose and the velocities. Parts are never despawned:
//! their entities, [`crate::vehicle::PartHealth`] and dents stay, and their
//! bodies keep their handles (a disabled body still answers
//! `body_state`), so nothing that holds a part's body needs to know.
//! [`LodRest`] keeps each attached part's pose relative to the frame when it
//! leaves tier 1, and the frame puts them back there on the way up.
//!
//! The tiers are decided from simulation state only, in [`Vehicles`] order,
//! so they are deterministic. A scene opts in with [`install`].

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{App, Tick, Transform, Vec3};
use fate_sim::tire;
use fate_sim::vehicle::{Surface, iso_inv, iso_mul};
use fate_sim::{
    BodyState, CollisionGroups, Isometry, JointKind, PhysicsWorld, QueryFilter, RapierWorld,
    RayHit, RaySpring, groups,
};
use serde::Deserialize;

use crate::physics::{Physics, PostStep, PreStep, SimBody};
use crate::vehicle::{self, GroundSurfaces, TireModel, VehicleController, VehicleEntry, Vehicles};

/// `data/lod.ron`, compiled in.
pub const LOD: (&str, &str) = ("data/lod.ron", include_str!("../../../data/lod.ron"));

/// The tier rules (`data/lod.ron`).
#[derive(Resource, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LodRules {
    /// Format version (1).
    pub version: u32,
    /// Tier 1 within this of the nearest player, m.
    pub near_m: f32,
    /// Tier 2 within this, tier 3 beyond, m.
    pub chassis_m: f32,
    /// Up a tier this far inside a boundary, down a tier this far outside, m.
    pub hysteresis_m: f32,
    /// Ticks at a tier before moving down again.
    pub dwell_ticks: u32,
    /// The player's own vehicle stays at tier 1 or better while the player
    /// is within this of it, m.
    pub home_keep_m: f32,
    /// A tier 3 vehicle moves up once ground is within this below it, m.
    pub ground_probe_m: f32,
    /// Tier 2 ray start above each wheel centre, m.
    pub ray_lift_m: f32,
}

impl LodRules {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if !(r.near_m > 2.0 * r.hysteresis_m && r.chassis_m > r.near_m + 2.0 * r.hysteresis_m) {
            return Err(
                "need near_m > 2 hysteresis_m and chassis_m > near_m + 2 hysteresis_m".into(),
            );
        }
        if !(r.hysteresis_m >= 0.0 && r.ground_probe_m > 0.0 && r.ray_lift_m >= 0.0) {
            return Err("hysteresis_m ≥ 0, ground_probe_m > 0 and ray_lift_m ≥ 0".into());
        }
        Ok(r)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<LodRules> = OnceLock::new();
        R.get_or_init(|| Self::parse(LOD.1).expect("data/lod.ron"))
    }

    /// The tier a vehicle at tier `now`, `d` metres from the nearest player, moves
    /// to: one boundary at a time, with the hysteresis, until it settles
    /// (a teleport can cross both).
    pub fn next_tier(&self, now: u8, d: f32) -> u8 {
        let h = self.hysteresis_m;
        let mut t = now.max(1);
        loop {
            let n = match t {
                1 if d > self.near_m + h => 2,
                2 if d < self.near_m - h => 1,
                2 if d > self.chassis_m + h => 3,
                3 if d < self.chassis_m - h => 2,
                _ => t,
            };
            if n == t {
                return t;
            }
            t = n;
        }
    }
}

/// What a vehicle below tier 1 keeps to come back up (§20).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodRest {
    /// Each attached part's pose relative to the frame body when it left
    /// tier 1, by assembly index (`None` for the frame and for debris).
    pub local: Vec<Option<Isometry>>,
    /// Each wheel's spin about its axle, rad/s, `assembly.wheels` order.
    pub spin: Vec<f32>,
    /// The joints taken out of the physics world, by index into
    /// `assembly.joints`, to add back.
    pub joints: Vec<usize>,
    /// The frame's velocities when it went to tier 3 (linear, angular).
    pub frozen: Option<(Vec3, Vec3)>,
    /// Tier 2 corners, `assembly.wheels` order.
    pub corners: Vec<Corner>,
    /// The frame body's own mass and centre-of-mass overrides, to put back.
    pub frame_mass: (Option<f32>, Option<Vec3>),
    /// Index of the first corner's ray spring in last tick's output.
    pub ray_at: Option<usize>,
    /// The chassis body's position and rotation a tick ago, with the
    /// origin they were taken in: its motion over the tick.
    pub prev: Option<(Vec3, fate_core::Quat, fate_core::WorldOrigin)>,
}

/// One tier 2 corner: a ray spring from above the wheel centre.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Corner {
    /// Ray start in the frame body's space.
    pub origin: Vec3,
    /// Free length, m.
    pub length: f32,
    /// Stiffness, N/m.
    pub stiffness: f32,
    /// Damping, N·s/m.
    pub damping: f32,
    /// The tyre model's low-speed bristle (slip displacement, m), along
    /// and across the wheel.
    pub bristle: (f32, f32),
    /// Its tyre's load when it left tier 1, N: the first tick's.
    pub load0: f32,
}

/// Per-vehicle tier bookkeeping, by vehicle entity.
#[derive(Resource, Default)]
pub struct LodState {
    /// (tier, tick of the last switch, what it keeps below tier 1).
    pub by_vehicle: BTreeMap<Entity, (u8, u32, LodRest)>,
}

/// Where a player is.
struct PlayerAt {
    /// What it inhabits: a vehicle, or a machine.
    host: Entity,
    /// Its host's body position.
    at: Vec3,
    /// The vehicle it calls home, with that vehicle's frame position.
    home: Option<(Entity, Vec3)>,
}

/// Where the players are. A player with possession is at its host's body, and
/// has a home vehicle. Then everyone else driving a vehicle, in [`Vehicles`]
/// order.
fn players(world: &World) -> Vec<PlayerAt> {
    let Some(vs) = world.get_resource::<Vehicles>() else {
        return Vec::new();
    };
    let p = &world.resource::<Physics>().world;
    let frame_of = |e: Entity| vs.0.iter().find(|v| v.entity == e).map(|v| v.assembly.root);
    let possession = world.get_resource::<crate::possess::Possession>();
    let inhabiting = possession.into_iter().flat_map(|p| p.players());
    let inhabiting = inhabiting.filter_map(|pos| {
        let b = world
            .get::<crate::possess::Possessable>(pos.host)
            .map(|m| m.body)
            .or_else(|| frame_of(pos.host))?;
        Some(PlayerAt {
            host: pos.host,
            at: p.body_state(b).pos,
            home: frame_of(pos.home).map(|b| (pos.home, p.body_state(b).pos)),
        })
    });
    let driving =
        vs.0.iter()
            .filter(|v| {
                world
                    .get::<vehicle::DriverInput>(v.entity)
                    .is_some_and(|d| possession.is_none_or(|p| p.of(d.0).is_none()))
            })
            .map(|v| {
                let at = p.body_state(v.assembly.root).pos;
                PlayerAt {
                    host: v.entity,
                    at,
                    home: Some((v.entity, at)),
                }
            });
    inhabiting.chain(driving).collect()
}

/// The highest tier a vehicle may take whatever its distance: 1 while it
/// tows or is towed, carries cargo, or is the crane (their joints and
/// welded items hang off its part bodies).
fn ceiling(world: &World, e: &VehicleEntry) -> u8 {
    let towing = world
        .get_resource::<crate::tow::Couplings>()
        .is_some_and(|c| {
            c.0.iter()
                .any(|k| k.tractor == e.entity || k.trailer == e.entity)
        });
    let cargo = e
        .cargo
        .as_ref()
        .is_some_and(|c| !c.items.is_empty() || c.welded_mass > 0.0);
    if towing || cargo || crate::crane::is_crane(world, e.entity) {
        1
    } else {
        3
    }
}

/// Whether ground is within `probe` metres below `at`.
fn ground_below(world: &RapierWorld, at: Vec3, probe: f32) -> bool {
    world
        .raycast(
            at,
            Vec3::NEG_Y,
            probe,
            QueryFilter {
                groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
                exclude_body: None,
                exclude_sensors: true,
                exclude_fixed: false,
            },
        )
        .is_some()
}

/// Decides every vehicle's tier for this tick and switches those that
/// change, before the vehicle systems run.
pub fn decide_tiers(world: &mut World) {
    // A networked client simulates only its own vehicle; remote vehicles are
    // held at tier 3 by `NetPlay` (ADR 0013).
    if world
        .get_resource::<crate::damage::ServerAuthority>()
        .is_some()
    {
        return;
    }
    let players = players(world);
    if players.is_empty() {
        return;
    }
    let rules = world.resource::<LodRules>().clone();
    let tick = world.resource::<Tick>().0;
    let n = world.resource::<Vehicles>().0.len();
    // Forget vehicles that are gone (a wreck's respawn).
    let live: Vec<Entity> = world
        .resource::<Vehicles>()
        .0
        .iter()
        .map(|v| v.entity)
        .collect();
    world
        .resource_mut::<LodState>()
        .by_vehicle
        .retain(|e, _| live.contains(e));
    for i in 0..n {
        let (entity, root, now, cap) = {
            let v = &world.resource::<Vehicles>().0[i];
            (v.entity, v.assembly.root, v.lod_tier, ceiling(world, v))
        };
        let p = &world.resource::<Physics>().world;
        if !p.body_exists(root) {
            continue;
        }
        let frame = p.body_state(root).pos;
        let mut want = if players.iter().any(|q| q.host == entity) {
            0
        } else {
            let nearest = players
                .iter()
                .map(|q| frame.distance(q.at))
                .fold(f32::INFINITY, f32::min);
            let mut t = rules.next_tier(now, nearest).min(cap);
            let kept_home = players.iter().any(|q| {
                q.home
                    .is_some_and(|(h, hp)| h == entity && hp.distance(q.at) < rules.home_keep_m)
            });
            if kept_home {
                t = t.min(1);
            }
            t
        };
        // A vehicle first seen now starts its dwell now: it settles on its
        // suspension at full simulation before it may move down.
        let since = world
            .resource_mut::<LodState>()
            .by_vehicle
            .entry(entity)
            .or_insert((now, tick, LodRest::default()))
            .1;
        // Down only after the dwell; up at once.
        if want > now.max(1) && tick.saturating_sub(since) < rules.dwell_ticks {
            want = now.max(1);
        }
        let p = &world.resource::<Physics>().world;
        // Up from tier 3 only onto ground that is there.
        if now == 3 && want < 3 && !ground_below(p, frame, rules.ground_probe_m) {
            want = 3;
        }
        if want == now {
            continue;
        }
        switch(world, i, now, want, &rules);
        let mut st = world.resource_mut::<LodState>();
        let e = st
            .by_vehicle
            .entry(entity)
            .or_insert((now, tick, LodRest::default()));
        e.0 = want;
        e.1 = tick;
        world.resource_mut::<Vehicles>().0[i].lod_tier = want;
    }
}

/// Moves vehicle `i` from tier `from` to `to`, one tier at a time.
fn switch(world: &mut World, i: usize, from: u8, to: u8, rules: &LodRules) {
    let mut t = from.max(1);
    let to = to.max(1);
    while t != to {
        if t < to {
            match t {
                1 => to_chassis(world, i, rules),
                _ => to_pose(world, i),
            }
            t += 1;
        } else {
            match t {
                3 => from_pose(world, i),
                _ => from_chassis(world, i),
            }
            t -= 1;
        }
    }
}

fn rest_of(world: &mut World, e: Entity) -> &mut LodRest {
    &mut world
        .resource_mut::<LodState>()
        .into_inner()
        .by_vehicle
        .entry(e)
        .or_insert((1, 0, LodRest::default()))
        .2
}

/// Tier 1 → 2: keeps each attached part's pose relative to the frame, takes
/// the joints out, disables the part bodies, gives the frame the vehicle's
/// mass and sets up the ray-spring corners.
fn to_chassis(world: &mut World, i: usize, rules: &LodRules) {
    let world_cell = world;
    let (entity, rest, com) = {
        let vs = world_cell.resource::<Vehicles>();
        let v = &vs.0[i];
        let p = &world_cell.resource::<Physics>().world;
        let a = &v.assembly;
        let frame = p.body_state(a.root);
        let fi = Isometry {
            pos: frame.pos,
            rot: frame.rot,
        };
        let inv = iso_inv(&fi);
        let local: Vec<Option<Isometry>> = a
            .parts
            .iter()
            .enumerate()
            .map(|(k, pt)| {
                (k > 0 && pt.attached).then(|| {
                    let s = p.body_state(pt.body);
                    iso_mul(
                        &inv,
                        &Isometry {
                            pos: s.pos,
                            rot: s.rot,
                        },
                    )
                })
            })
            .collect();
        let spin: Vec<f32> = a
            .wheels
            .iter()
            .map(|w| {
                // `w.body` is stale once the wheel has come off.
                let pt = &a.parts[w.part];
                if !pt.attached {
                    return 0.0;
                }
                let s = p.body_state(pt.body);
                (s.ang_vel - frame.ang_vel).dot(s.rot * Vec3::X)
            })
            .collect();
        let joints: Vec<usize> = a
            .joints
            .iter()
            .enumerate()
            .filter(|(_, j)| j.alive && p.joint_exists(j.joint))
            .map(|(k, _)| k)
            .collect();
        // The vehicle's up in the frame body's space.
        let up_local = a.parts[0].pose_vs.rot.inverse() * Vec3::Y;
        let corner_mass = a.attached_mass() / a.wheels.len().max(1) as f32;
        let corners = a
            .wheels
            .iter()
            .enumerate()
            .map(|(w, wr)| {
                let centre = local[wr.part].map_or(Vec3::ZERO, |l| l.pos);
                let origin = centre + up_local * rules.ray_lift_m;
                let wt = &v.tires[w];
                // The corner spring in series with the tyre's own, when it has one.
                let (mut k, mut c) = wt
                    .spring
                    .and_then(|(ji, _, _)| match a.joints.get(ji).map(|j| j.desc.kind) {
                        Some(JointKind::Spring {
                            stiffness, damping, ..
                        }) => Some((stiffness, damping)),
                        _ => None,
                    })
                    .unwrap_or((corner_mass * 9.81 / 0.1, 0.0));
                if let Some(v) = wt.tire.as_ref().and_then(|t| t.vertical) {
                    k = k * v.stiffness_n_m / (k + v.stiffness_n_m);
                }
                if c <= 0.0 {
                    c = (k * corner_mass).sqrt();
                }
                let load = if wt.telemetry.fz > 0.0 {
                    wt.telemetry.fz
                } else {
                    corner_mass * 9.81
                };
                // Free length so the frame rides where it is now.
                let start = frame.pos + frame.rot * origin;
                let down = frame.rot * -up_local;
                let to_ground = p
                    .raycast(
                        start,
                        down,
                        rules.ray_lift_m + wr.radius + 1.0,
                        QueryFilter {
                            groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
                            exclude_body: Some(a.root),
                            exclude_sensors: true,
                            exclude_fixed: false,
                        },
                    )
                    .map_or(rules.ray_lift_m + wr.radius, |h| h.toi);
                Corner {
                    origin,
                    length: to_ground + load / k.max(1.0),
                    stiffness: k,
                    damping: c,
                    // The full tyre's hold carries over, so a parked
                    // vehicle does not slip while the bristle builds up.
                    bristle: (wt.state.bristle_x, wt.state.bristle_y),
                    load0: load,
                }
            })
            .collect();
        // The whole attached vehicle's centre of mass, in the frame body's
        // space: where the chassis carries it at tier 2.
        let (mut ms, mut mc) = (0.0f32, Vec3::ZERO);
        for pt in a.parts.iter().filter(|pt| pt.attached) {
            let c = fi.rot.inverse() * (p.body_com(pt.body) - fi.pos);
            ms += pt.mass;
            mc += c * pt.mass;
        }
        let com = mc / ms.max(1e-6);
        (
            v.entity,
            LodRest {
                local,
                spin,
                joints,
                frozen: None,
                corners,
                frame_mass: p.body_mass_com(a.root),
                ray_at: None,
                prev: None,
            },
            com,
        )
    };
    {
        let vs = world_cell.resource::<Vehicles>();
        let a = &vs.0[i].assembly;
        let parts: Vec<_> = a
            .parts
            .iter()
            .enumerate()
            .filter(|(k, pt)| *k > 0 && pt.attached)
            .map(|(_, pt)| pt.body)
            .collect();
        let joints: Vec<_> = rest.joints.iter().map(|&k| a.joints[k].joint).collect();
        let (root, mass) = (a.root, a.attached_mass());
        let mut p = world_cell.resource_mut::<Physics>();
        for j in joints {
            p.world.remove_joint(j);
        }
        for b in parts {
            p.world.set_body_enabled(b, false);
        }
        p.world.set_body_mass_com(root, Some(mass), Some(com));
    }
    *rest_of(world_cell, entity) = rest;
}

/// Tier 2 → 1: puts each part back at its pose on the frame, moving with
/// it, re-enables the bodies and adds the joints back.
fn from_chassis(world: &mut World, i: usize) {
    let entity = world.resource::<Vehicles>().0[i].entity;
    let rest = std::mem::take(rest_of(world, entity));
    let world_cell = world;
    let mut new_joints = Vec::new();
    {
        let vehicles = world_cell.resource::<Vehicles>();
        let a = &vehicles.0[i].assembly;
        let frame_mass = rest.frame_mass;
        let root = a.root;
        let placements: Vec<(fate_sim::BodyHandle, BodyState)> = {
            let p = &world_cell.resource::<Physics>().world;
            let f = p.body_state(root);
            let com = p.body_com(root);
            let fi = Isometry {
                pos: f.pos,
                rot: f.rot,
            };
            a.parts
                .iter()
                .enumerate()
                .filter_map(|(k, pt)| {
                    let l = rest.local.get(k).copied().flatten()?;
                    if !pt.attached {
                        return None;
                    }
                    let w = iso_mul(&fi, &l);
                    let mut ang = f.ang_vel;
                    if let Some(wi) = a.wheels.iter().position(|wr| wr.part == k) {
                        ang += w.rot * Vec3::X * rest.spin.get(wi).copied().unwrap_or(0.0);
                    }
                    Some((
                        pt.body,
                        BodyState {
                            pos: w.pos,
                            rot: w.rot,
                            lin_vel: f.lin_vel + f.ang_vel.cross(w.pos - com),
                            ang_vel: ang,
                            sleeping: false,
                        },
                    ))
                })
                .collect()
        };
        let descs: Vec<(usize, fate_sim::JointDesc)> = rest
            .joints
            .iter()
            .filter(|&&k| {
                let j = &a.joints[k];
                j.alive && j.child.is_none_or(|c| a.parts[c].attached)
            })
            .map(|&k| (k, a.joints[k].desc.clone()))
            .collect();
        let mut p = world_cell.resource_mut::<Physics>();
        p.world.set_body_mass_com(root, frame_mass.0, frame_mass.1);
        for (b, s) in &placements {
            p.world.set_body_enabled(*b, true);
            p.world.set_body_state(*b, s);
        }
        for (k, d) in descs {
            if p.world.body_exists(d.a) && p.world.body_exists(d.b) {
                new_joints.push((k, p.world.add_joint(&d)));
            }
        }
    }
    let mut vehicles = world_cell.resource_mut::<Vehicles>();
    let a = &mut vehicles.0[i].assembly;
    for (k, h) in new_joints {
        let old = a.joints[k].joint;
        a.joints[k].joint = h;
        for pt in a.parts.iter_mut().filter(|pt| pt.joint == Some(old)) {
            pt.joint = Some(h);
        }
        for w in a.wheels.iter_mut().filter(|w| w.joint == old) {
            w.joint = h;
        }
    }
}

/// Tier 2 → 3: keeps the frame's velocities and disables it.
fn to_pose(world: &mut World, i: usize) {
    let (entity, root) = {
        let v = &world.resource::<Vehicles>().0[i];
        (v.entity, v.assembly.root)
    };
    let s = world.resource::<Physics>().world.body_state(root);
    rest_of(world, entity).frozen = Some((s.lin_vel, s.ang_vel));
    world
        .resource_mut::<Physics>()
        .world
        .set_body_enabled(root, false);
}

/// Tier 3 → 2: enables the frame with the velocities it had.
fn from_pose(world: &mut World, i: usize) {
    let (entity, root) = {
        let v = &world.resource::<Vehicles>().0[i];
        (v.entity, v.assembly.root)
    };
    let frozen = rest_of(world, entity).frozen.take();
    let mut p = world.resource_mut::<Physics>();
    p.world.set_body_enabled(root, true);
    let mut s = p.world.body_state(root);
    if let Some((l, a)) = frozen {
        s.lin_vel = l;
        s.ang_vel = a;
    }
    s.sleeping = false;
    p.world.set_body_state(root, &s);
}

/// Tier 2 forces, after the vehicle systems set this tick's tyre springs:
/// each corner's ray spring, brush-model tyre forces at its contact, and
/// drag on the centreline.
#[allow(clippy::too_many_arguments)]
pub fn chassis_forces(
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    mut state: ResMut<LodState>,
    model: Option<Res<TireModel>>,
    surfaces: Option<Res<GroundSurfaces>>,
    terrain: Option<Res<crate::terrain::Terrain>>,
    origin: Option<Res<fate_core::WorldOrigin>>,
    controls: Query<&VehicleController>,
) {
    let (Some(mut vehicles), Some(model)) = (vehicles, model) else {
        return;
    };
    let dt = p.cfg.dt;
    let origin = origin.map(|o| *o).unwrap_or_default();
    let surface_of = |h: &RayHit| -> Surface {
        if let Some(t) = &terrain
            && t.colliders.owns(h.body)
        {
            let (_, m) = t
                .world
                .sample_exact(origin.to_world(h.point - h.normal * 0.05));
            if let Some(props) = fate_world::MaterialTable::builtin().get(m) {
                return vehicle::surface_from_world(props.surface);
            }
        }
        surfaces.as_ref().map_or(Surface::Asphalt, |s| s.at(h))
    };
    let ground = QueryFilter {
        groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
        exclude_body: None,
        exclude_sensors: true,
        exclude_fixed: false,
    };
    for v in vehicles.0.iter_mut().filter(|v| v.lod_tier == 2) {
        let Some((_, _, rest)) = state.by_vehicle.get_mut(&v.entity) else {
            continue;
        };
        let a = &v.assembly;
        let mut f = p.world.body_state(a.root);
        let com = p.world.body_com(a.root);
        // The motion over the last tick, from the change in pose: the tyre
        // forces act for a whole tick while the corner springs act each
        // substep, so the velocity at the end of the step is not the
        // tick's (and reading it made a parked chassis creep).
        // Measured at the body's origin, which does not move when the
        // centre of mass is reset at the switch.
        if let Some((p0, r0, o0)) = rest.prev
            && o0 == origin
        {
            let (axis, angle) = (f.rot * r0.inverse()).to_axis_angle();
            let angle = if angle > std::f32::consts::PI {
                angle - std::f32::consts::TAU
            } else {
                angle
            };
            f.ang_vel = axis * angle / dt;
            f.lin_vel = (f.pos - p0) / dt + f.ang_vel.cross(com - f.pos);
        }
        rest.prev = Some((f.pos, f.rot, origin));
        let up = f.rot * (a.parts[0].pose_vs.rot.inverse() * Vec3::Y);
        let fwd = f.rot * (a.parts[0].pose_vs.rot.inverse() * Vec3::NEG_Z);
        let ctl = controls.get(v.entity).copied().unwrap_or_default();
        let corner_mass = a.attached_mass() / a.wheels.len().max(1) as f32;
        let m = a.attached_mass();
        let last: Vec<f32> = match rest.ray_at {
            Some(at) => (0..rest.corners.len())
                .map(|k| {
                    p.world
                        .ray_spring_out()
                        .get(at + k)
                        .map_or(0.0, |o| o.force)
                })
                .collect(),
            None => rest.corners.iter().map(|c| c.load0).collect(),
        };
        let springs: Vec<RaySpring> = rest
            .corners
            .iter()
            .map(|c| RaySpring {
                body: a.root,
                origin: c.origin,
                dir: -up,
                length: c.length,
                max_compression: c.length,
                stiffness: c.stiffness,
                damping: c.damping,
                filter: QueryFilter {
                    exclude_body: Some(a.root),
                    ..ground
                },
            })
            .collect();
        rest.ray_at = Some(p.world.add_ray_springs(&springs));
        // The wheels spin down with the vehicle, so a longitudinal force
        // slows the full vehicle by m / m_eff, m_eff = m + Σ J_w / r². (With
        // the engine's inertia through the gears too it coasts farther than
        // the full vehicle: the clutch does not hold it all the way down.)
        let r_mean = a.wheels.iter().map(|w| w.radius).sum::<f32>() / a.wheels.len().max(1) as f32;
        let r2 = r_mean.max(0.05) * r_mean.max(0.05);
        let wheels_j: f32 = v.tires.iter().map(|t| t.spin_inertia).sum();
        let k_long = m / (m + wheels_j / r2);
        // The drivetrain runs as at tier 1, on the virtual wheels' speeds
        // (rolling with the ground, or held by the brakes): its gear, clutch
        // and engine braking stay its own, and it carries on when the
        // vehicle comes back.
        let fwd_speed = f.lin_vel.dot(fwd);
        let braked_wheel =
            |w: &fate_sim::vehicle::WheelRef| ctl.brake > 0.0 || (ctl.handbrake && w.axle != 'f');
        let drive: Vec<f32> = match &mut v.drivetrain {
            Some((def, st)) => {
                let omegas: Vec<f32> = a
                    .wheels
                    .iter()
                    .map(|w| {
                        if braked_wheel(w) {
                            0.0
                        } else {
                            fwd_speed / w.radius.max(0.05)
                        }
                    })
                    .collect();
                let input = fate_sim::drivetrain::DriveInput {
                    throttle: ctl.throttle,
                    reverse: ctl.reverse,
                    forward_mps: fwd_speed,
                    manual: ctl.manual,
                    shift_up: ctl.shift_up,
                    shift_down: ctl.shift_down,
                    low_range: ctl.low_range,
                    ability_kw: 0.0,
                };
                let t = st.step(def, dt, &omegas, &input);
                a.wheels
                    .iter()
                    .enumerate()
                    .map(|(k, w)| t.get(k).copied().unwrap_or(0.0) / w.radius.max(0.05))
                    .collect()
            }
            None => vec![0.0; a.wheels.len()],
        };
        for (k, (c, wr)) in rest.corners.iter_mut().zip(&a.wheels).enumerate() {
            let load = last[k];
            if load <= 0.0 || !a.parts[wr.part].attached {
                c.bristle = (0.0, 0.0);
                continue;
            }
            let Some(stats) = v.tires.get(k).and_then(|t| t.tire.as_ref()) else {
                continue;
            };
            let start = f.pos + f.rot * c.origin;
            let Some(hit) = p.world.raycast(
                start,
                -up,
                c.length,
                QueryFilter {
                    exclude_body: Some(a.root),
                    ..ground
                },
            ) else {
                c.bristle = (0.0, 0.0);
                continue;
            };
            let Some(grip) = stats.surfaces.get(&surface_of(&hit)) else {
                continue;
            };
            let at = hit.point;
            let vel = f.lin_vel + f.ang_vel.cross(at - com);
            let lat_axis = fwd.cross(up).normalize_or_zero();
            let (vx, vy) = (vel.dot(fwd), vel.dot(lat_axis));
            let braked = ctl.brake > 0.0 || (ctl.handbrake && wr.axle != 'f');
            // The tyre model (`fate_sim::tire`), on a virtual wheel: a free
            // wheel rolls with the ground (no longitudinal slip), a braked one
            // is locked (its tread still, the ground sliding under it).
            let def = &model.0;
            let vmin = def.slip_min_speed_mps;
            let slip_x = if braked { -vx } else { 0.0 };
            let kappa = slip_x / vx.abs().max(vmin);
            let tan_alpha = vy / (vx.abs() + vmin);
            let slide = (slip_x * slip_x + vy * vy).sqrt();
            let (mut fx, mut fy, mu) = tire::brush_force(def, grip, kappa, tan_alpha, load, slide);
            // Dead-beat limits, as the model's: never more than stops the
            // slip within the tick (a locked wheel moves with its corner).
            let m_c = corner_mass.max(1.0);
            let lim_x = def.deadbeat * m_c * slip_x.abs() / dt;
            let lim_y = def.deadbeat * m_c * vy.abs() / dt;
            fx = fx.clamp(-lim_x, lim_x);
            fy = fy.clamp(-lim_y, lim_y);
            // Low speed: the model's bristle, a spring on the integrated slip
            // plus a damper within μ Fz, so a parked chassis holds as the
            // full vehicle's tyres hold it.
            let wgt = (1.0 - vx.abs() / def.static_speed_mps).clamp(0.0, 1.0);
            if wgt > 0.0 {
                c.bristle.0 += slip_x * dt;
                c.bristle.1 += vy * dt;
                let k = def.bristle_stiffness * m_c / (dt * dt);
                let d = def.bristle_damping * m_c / dt;
                let mut bx = k * c.bristle.0 + d * slip_x;
                let mut by = -(k * c.bristle.1 + d * vy);
                let cap = mu * load;
                let mag = (bx * bx + by * by).sqrt();
                if mag > cap && mag > 0.0 {
                    let s = cap / mag;
                    bx *= s;
                    by *= s;
                    c.bristle.0 = (bx - d * slip_x) / k;
                    c.bristle.1 = -(by + d * vy) / k;
                }
                fx = fx * (1.0 - wgt) + bx * wgt;
                fy = fy * (1.0 - wgt) + by * wgt;
            } else {
                c.bristle = (0.0, 0.0);
            }
            // The drivetrain's torque at a rolling wheel, within its grip.
            if !braked {
                fx += (drive[k] * k_long).clamp(-mu * load, mu * load);
            }
            p.world.apply_force_at(a.root, fwd * fx + lat_axis * fy, at);
        }
        if let Some(aero) = &v.aero {
            let speed = f.lin_vel.length();
            if speed > 1e-3 {
                let creep = (speed / 0.1).min(1.0);
                let drag = 0.5 * aero.air_density * aero.cd_a_m2 * speed * speed
                    + aero.rolling * a.attached_mass() * 9.81 * creep;
                let off = a.parts[0].pose_vs.pos.x;
                let at = f.pos + f.rot * Vec3::new(-off, 0.0, 0.0);
                p.world
                    .apply_force_at(a.root, -f.lin_vel / speed * drag * k_long, at);
            }
        }
        // Spin with the ground while it rolls.
        let rolling: Vec<f32> = a
            .wheels
            .iter()
            .map(|w| f.lin_vel.dot(fwd) / w.radius.max(0.05))
            .collect();
        rest.spin = rolling;
    }
}

/// After the step: a tier 2 vehicle's disabled part bodies (and their
/// entities' transforms) follow the frame, so whatever reads them sees the
/// vehicle where it is.
pub fn follow_frame(
    mut p: ResMut<Physics>,
    vehicles: Option<Res<Vehicles>>,
    state: Res<LodState>,
    mut transforms: Query<(&SimBody, &mut Transform)>,
) {
    let Some(vehicles) = vehicles else { return };
    for v in vehicles.0.iter().filter(|v| v.lod_tier == 2) {
        let Some((_, _, rest)) = state.by_vehicle.get(&v.entity) else {
            continue;
        };
        let a = &v.assembly;
        let f = p.world.body_state(a.root);
        let com = p.world.body_com(a.root);
        let fi = Isometry {
            pos: f.pos,
            rot: f.rot,
        };
        for (k, pt) in a.parts.iter().enumerate() {
            let Some(l) = rest.local.get(k).copied().flatten() else {
                continue;
            };
            if !pt.attached {
                continue;
            }
            let w = iso_mul(&fi, &l);
            p.world.set_body_state(
                pt.body,
                &BodyState {
                    pos: w.pos,
                    rot: w.rot,
                    lin_vel: f.lin_vel + f.ang_vel.cross(w.pos - com),
                    ang_vel: f.ang_vel,
                    sleeping: false,
                },
            );
            if let Ok((_, mut t)) = transforms.get_mut(v.parts[k]) {
                t.pos = w.pos;
                t.rot = w.rot;
            }
        }
    }
}

/// Switches LOD tiers on for a scene.
pub fn install(app: &mut App) {
    if app.world.contains_resource::<LodRules>() {
        return;
    }
    app.world.insert_resource(LodRules::builtin().clone());
    app.world.init_resource::<LodState>();
    app.fixed.add_systems(
        (
            decide_tiers
                .in_set(PreStep::Input)
                .before(vehicle::read_driver_input),
            chassis_forces
                .in_set(PreStep::Vehicles)
                .after(vehicle::apply_vehicle_controls),
            follow_frame.in_set(PostStep::Follow),
        )
            .in_set(fate_core::FixedUpdate),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_parses() {
        let r = LodRules::builtin();
        assert_eq!((r.near_m, r.chassis_m), (150.0, 600.0));
    }

    #[test]
    fn tiers_have_hysteresis_and_settle_across_both_boundaries() {
        let r = LodRules::builtin();
        assert_eq!(r.next_tier(1, 155.0), 1);
        assert_eq!(r.next_tier(1, 161.0), 2);
        assert_eq!(r.next_tier(2, 145.0), 2);
        assert_eq!(r.next_tier(2, 139.0), 1);
        assert_eq!(r.next_tier(2, 611.0), 3);
        assert_eq!(r.next_tier(3, 595.0), 3);
        assert_eq!(r.next_tier(3, 589.0), 2);
        // A teleport crosses both.
        assert_eq!(r.next_tier(1, 2000.0), 3);
        assert_eq!(r.next_tier(3, 10.0), 1);
    }
}
