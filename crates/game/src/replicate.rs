//! What a server replicates (FATE-157): a stable [`NetId`] for each vehicle,
//! drone and cargo item, and a read-only view of its state for snapshots
//! (FATE-54).
//!
//! The registry sits beside the simulation. [`NetIds::update`] compares the
//! world with the last call, so spawn code knows nothing about it, scenes
//! without it run exactly as before, and its result is the spawn and despawn
//! list for the clients. Nothing here writes to simulated state or enters
//! the state hash.
//!
//! An [`Entity`] or an index into [`Vehicles`] is not an identity on the
//! network: entities differ between processes, and indices move up when a
//! vehicle despawns. A `NetId` is never reused within a match.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::prelude::*;
use fate_core::{Quat, Transform, Vec3, WorldOrigin, WorldPos};
use fate_sim::vehicle::iso_mul;
use fate_sim::{BodyHandle, Isometry, PhysicsWorld};

use crate::ai::{Drone, HollowBrain};
use crate::cargo::{CargoFollow, CargoItem};
use crate::physics::{Physics, SimBody};
use crate::vehicle::{DriverInput, PartHealth, Vehicle, VehicleEntry, Vehicles};

/// A replicated object's identity on the network.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NetId(pub u32);

/// What a replicated object is.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum NetKind {
    /// An assembled vehicle ([`Vehicle`]).
    Vehicle,
    /// A Hollow drone ([`Drone`]).
    Drone,
    /// A cargo item ([`CargoItem`]), loose or welded into a bed.
    Cargo,
}

/// What changed between two [`NetIds::update`] calls, in id order.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NetChanges {
    /// New objects.
    pub spawned: Vec<NetId>,
    /// Objects that are gone.
    pub despawned: Vec<NetId>,
}

/// The ids given out so far. A server adds it; clients map the ids they
/// receive to their own entities.
#[derive(Resource, Clone, Debug, Default)]
pub struct NetIds {
    next: u32,
    by_entity: BTreeMap<Entity, NetId>,
    live: BTreeMap<NetId, (Entity, NetKind)>,
}

impl NetIds {
    /// Gives an id to every replicated object that has none and drops those
    /// that are gone. Call it after a tick. New objects are numbered
    /// vehicles first (in [`Vehicles`] order), then drones by spawn serial,
    /// then cargo in entity order, so a replay numbers them the same way.
    pub fn update(world: &mut World) -> NetChanges {
        let mut now: Vec<(Entity, NetKind)> = world
            .get_resource::<Vehicles>()
            .map(|vs| vs.0.iter().map(|v| (v.entity, NetKind::Vehicle)).collect())
            .unwrap_or_default();
        let mut drones: Vec<(u32, Entity)> = world
            .query::<(Entity, &Drone)>()
            .iter(world)
            .map(|(e, d)| (d.id, e))
            .collect();
        drones.sort_unstable();
        now.extend(drones.into_iter().map(|(_, e)| (e, NetKind::Drone)));
        let mut cargo: Vec<Entity> = world
            .query_filtered::<Entity, With<CargoItem>>()
            .iter(world)
            .collect();
        cargo.sort_unstable();
        now.extend(cargo.into_iter().map(|e| (e, NetKind::Cargo)));

        world.init_resource::<NetIds>();
        world.resource_mut::<NetIds>().apply(&now)
    }

    fn apply(&mut self, now: &[(Entity, NetKind)]) -> NetChanges {
        let present: BTreeSet<Entity> = now.iter().map(|(e, _)| *e).collect();
        let despawned: Vec<NetId> = self
            .live
            .iter()
            .filter(|(_, (e, _))| !present.contains(e))
            .map(|(id, _)| *id)
            .collect();
        for id in &despawned {
            if let Some((e, _)) = self.live.remove(id) {
                self.by_entity.remove(&e);
            }
        }
        let mut spawned = Vec::new();
        for (e, kind) in now {
            if self.by_entity.contains_key(e) {
                continue;
            }
            let id = NetId(self.next);
            self.next += 1;
            self.by_entity.insert(*e, id);
            self.live.insert(id, (*e, *kind));
            spawned.push(id);
        }
        NetChanges { spawned, despawned }
    }

    /// Gives `new` the id of `old`, which it replaces: a vehicle rebuilt as
    /// another ([`crate::match_vehicle`]) stays the same object to clients.
    pub fn rehome(&mut self, old: Entity, new: Entity) {
        if let Some(id) = self.by_entity.remove(&old) {
            self.by_entity.insert(new, id);
            if let Some(l) = self.live.get_mut(&id) {
                l.0 = new;
            }
        }
    }

    /// The id of `entity`.
    pub fn id(&self, entity: Entity) -> Option<NetId> {
        self.by_entity.get(&entity).copied()
    }

    /// The entity with `id`.
    pub fn entity(&self, id: NetId) -> Option<Entity> {
        self.live.get(&id).map(|(e, _)| *e)
    }

    /// Every live object, in id order.
    pub fn iter(&self) -> impl Iterator<Item = (NetId, Entity, NetKind)> + '_ {
        self.live.iter().map(|(id, (e, k))| (*id, *e, *k))
    }
}

/// Where an object is and how it moves. The position is absolute, so it does
/// not depend on the server's floating origin.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Motion {
    /// Position.
    pub pos: WorldPos,
    /// Orientation.
    pub rot: Quat,
    /// Linear velocity, m/s.
    pub lin_vel: Vec3,
    /// Angular velocity, rad/s.
    pub ang_vel: Vec3,
}

/// One wheel, relative to its vehicle.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct WheelState {
    /// Rotation about vehicle +Y from straight ahead, rad (positive is left).
    pub steer: f32,
    /// Rotation about its axle, rad in −π..=π, positive about vehicle +X
    /// (rolling forward counts down).
    pub spin: f32,
    /// Spring compression from its rest length, m.
    pub compression_m: f32,
}

/// One part of a vehicle, in assembly order.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PartState {
    /// Still on the vehicle.
    pub attached: bool,
    /// Health as a share of its maximum, 0 to 1.
    pub health: f32,
}

/// A vehicle beyond its chassis motion.
#[derive(Clone, Debug, PartialEq)]
pub struct VehicleState {
    /// `data/vehicles` id.
    pub def_id: String,
    /// The player slot driving it.
    pub driver: Option<usize>,
    /// Simulation LOD tier ([`crate::lod`]).
    pub lod_tier: u8,
    /// Wheels, `assembly.wheels` order.
    pub wheels: Vec<WheelState>,
    /// Parts, `assembly.parts` order.
    pub parts: Vec<PartState>,
    /// Engine speed, rpm (0 without a drivetrain).
    pub rpm: f32,
    /// Gear: −1 reverse, 0 neutral, 1.. forward.
    pub gear: i8,
}

/// What an object is beyond its motion.
#[derive(Clone, Debug, PartialEq)]
pub enum Detail {
    /// A vehicle; the motion is its frame's.
    Vehicle(VehicleState),
    /// A drone. It has no rotation of its own: the motion's rotation turns
    /// −Z to its heading.
    Drone {
        /// Index into the Hollow file's kinds.
        kind: usize,
        /// Hit points left.
        hp: f32,
        /// What it is doing.
        brain: HollowBrain,
    },
    /// A cargo item.
    Cargo {
        /// Prefab id.
        item_id: String,
        /// While welded into a bed: that vehicle and the item's pose on the
        /// cargo part. Its motion then follows the vehicle's.
        welded: Option<(NetId, Isometry)>,
    },
}

/// One replicated object's state after a tick.
#[derive(Clone, Debug, PartialEq)]
pub struct Replica {
    /// Its id.
    pub id: NetId,
    /// Where it is.
    pub motion: Motion,
    /// The rest.
    pub detail: Detail,
}

/// Ticks between snapshots: 30 Hz (07b §1).
pub const SNAPSHOT_EVERY: u32 = 2;

/// One hash per replicated object (net id, hash), in id order: what a match
/// replay stores every 60 ticks so a divergence names the object (FATE-64).
/// It covers everything [`replicas`] reports, bit for bit.
pub fn replica_hashes(world: &World) -> Vec<(u32, u64)> {
    replicas(world)
        .iter()
        .map(|r| {
            let mut h = fate_core::hash::StateHasher::new();
            let m = &r.motion;
            for c in m.pos.chunk.to_array() {
                h.u64(c as u64);
            }
            h.vec3(m.pos.local)
                .quat(m.rot)
                .vec3(m.lin_vel)
                .vec3(m.ang_vel);
            match &r.detail {
                Detail::Vehicle(v) => {
                    h.u32(0).bytes(v.def_id.as_bytes());
                    h.u64(v.driver.map_or(u64::MAX, |d| d as u64));
                    h.u32(u32::from(v.lod_tier)).f32(v.rpm).u32(v.gear as u32);
                    for w in &v.wheels {
                        h.f32(w.steer).f32(w.spin).f32(w.compression_m);
                    }
                    for p in &v.parts {
                        h.u32(u32::from(p.attached)).f32(p.health);
                    }
                }
                Detail::Drone { kind, hp, brain } => {
                    h.u32(1).u64(*kind as u64).f32(*hp);
                    h.bytes(format!("{brain:?}").as_bytes());
                }
                Detail::Cargo { item_id, welded } => {
                    h.u32(2).bytes(item_id.as_bytes());
                    if let Some((on, iso)) = welded {
                        h.u32(on.0).vec3(iso.pos).quat(iso.rot);
                    }
                }
            }
            (r.id.0, h.finish())
        })
        .collect()
}

/// The state of every object [`NetIds`] knows, in id order. Only reads.
pub fn replicas(world: &World) -> Vec<Replica> {
    let Some(ids) = world.get_resource::<NetIds>() else {
        return Vec::new();
    };
    ids.iter()
        .filter_map(|(id, e, kind)| {
            let (motion, detail) = match kind {
                NetKind::Vehicle => vehicle(world, e),
                NetKind::Drone => drone(world, e),
                NetKind::Cargo => cargo(world, ids, e),
            }?;
            Some(Replica { id, motion, detail })
        })
        .collect()
}

fn origin(world: &World) -> WorldOrigin {
    world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default()
}

fn body_motion(world: &World, body: BodyHandle) -> Option<Motion> {
    let p = &world.get_resource::<Physics>()?.world;
    if !p.body_exists(body) {
        return None;
    }
    let s = p.body_state(body);
    Some(Motion {
        pos: origin(world).to_world(s.pos),
        rot: s.rot,
        lin_vel: s.lin_vel,
        ang_vel: s.ang_vel,
    })
}

fn vehicle(world: &World, e: Entity) -> Option<(Motion, Detail)> {
    let v = world
        .get_resource::<Vehicles>()?
        .0
        .iter()
        .find(|v| v.entity == e)?;
    let motion = body_motion(world, v.assembly.root)?;
    let parts = v
        .assembly
        .parts
        .iter()
        .zip(&v.parts)
        .map(|(p, pe)| PartState {
            attached: p.attached,
            health: world
                .get::<PartHealth>(*pe)
                .filter(|h| h.max > 0.0)
                .map_or(0.0, |h| (h.current / h.max).clamp(0.0, 1.0)),
        })
        .collect();
    let state = VehicleState {
        def_id: world.get::<Vehicle>(e)?.id.clone(),
        driver: world.get::<DriverInput>(e).map(|d| d.0),
        lod_tier: v.lod_tier,
        wheels: wheels(world, v, motion.rot),
        parts,
        rpm: v.drivetrain.as_ref().map_or(0.0, |(_, d)| d.rpm),
        gear: v.drivetrain.as_ref().map_or(0, |(_, d)| d.gear),
    };
    Some((motion, Detail::Vehicle(state)))
}

fn wheels(world: &World, v: &VehicleEntry, frame: Quat) -> Vec<WheelState> {
    let p = &world.resource::<Physics>().world;
    let a = &v.assembly;
    let vehicle = frame * a.parts[0].pose_vs.rot.inverse();
    a.wheels
        .iter()
        .enumerate()
        .map(|(i, w)| {
            let part = &a.parts[w.part];
            if !part.attached || !p.body_exists(part.body) {
                return WheelState::default();
            }
            let turned =
                vehicle.inverse() * p.body_state(part.body).rot * part.pose_vs.rot.inverse();
            let (steer, spin) = steer_and_spin(turned);
            WheelState {
                steer,
                spin,
                compression_m: v.susp.get(i).map_or(0.0, |s| s.compression_m),
            }
        })
        .collect()
}

/// Splits a wheel's rotation from its rest pose, in vehicle space, into
/// steering about +Y and spin about the steered axle.
fn steer_and_spin(q: Quat) -> (f32, f32) {
    let axle = q * Vec3::X;
    let steer = libm::atan2f(-axle.z, axle.x);
    let (s, c) = (libm::sinf(-0.5 * steer), libm::cosf(-0.5 * steer));
    let r = Quat::from_xyzw(0.0, s, 0.0, c) * q;
    // The same rotation has two quaternions; take the one within a half turn.
    let sign = if r.w < 0.0 { -1.0 } else { 1.0 };
    (steer, 2.0 * libm::atan2f(sign * r.x, sign * r.w))
}

fn drone(world: &World, e: Entity) -> Option<(Motion, Detail)> {
    let d = world.get::<Drone>(e)?;
    let yaw = libm::atan2f(-d.facing.x, -d.facing.z);
    let motion = Motion {
        pos: origin(world).to_world(d.pos),
        rot: Quat::from_xyzw(0.0, libm::sinf(0.5 * yaw), 0.0, libm::cosf(0.5 * yaw)),
        lin_vel: d.vel,
        ang_vel: Vec3::ZERO,
    };
    Some((
        motion,
        Detail::Drone {
            kind: d.kind,
            hp: d.hp,
            brain: d.brain,
        },
    ))
}

fn cargo(world: &World, ids: &NetIds, e: Entity) -> Option<(Motion, Detail)> {
    let item_id = world.get::<CargoItem>(e)?.item_id.clone();
    if let Some(f) = world.get::<CargoFollow>(e) {
        let bed = body_motion(world, f.body)?;
        let bed_pose = Isometry {
            pos: bed.pos.local,
            rot: bed.rot,
        };
        let pose = iso_mul(&bed_pose, &f.local);
        let motion = Motion {
            pos: WorldPos::new(bed.pos.chunk, pose.pos),
            rot: pose.rot,
            lin_vel: bed.lin_vel + bed.ang_vel.cross(pose.pos - bed_pose.pos),
            ang_vel: bed.ang_vel,
        };
        let carrier = world
            .get_resource::<Vehicles>()?
            .0
            .iter()
            .find(|v| v.assembly.parts.iter().any(|p| p.body == f.body))
            .and_then(|v| ids.id(v.entity));
        return Some((
            motion,
            Detail::Cargo {
                item_id,
                welded: carrier.map(|v| (v, f.local)),
            },
        ));
    }
    let motion = match world.get::<SimBody>(e) {
        Some(b) => body_motion(world, b.0)?,
        None => {
            let t = world.get::<Transform>(e)?;
            Motion {
                pos: origin(world).to_world(t.pos),
                rot: t.rot,
                lin_vel: Vec3::ZERO,
                ang_vel: Vec3::ZERO,
            }
        }
    };
    Some((
        motion,
        Detail::Cargo {
            item_id,
            welded: None,
        },
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entities(n: usize) -> Vec<Entity> {
        let mut w = World::new();
        (0..n).map(|_| w.spawn_empty().id()).collect()
    }

    #[test]
    fn ids_stay_with_their_entity_and_are_never_reused() {
        let e = entities(3);
        let v = NetKind::Vehicle;
        let mut ids = NetIds::default();
        let first = ids.apply(&[(e[0], v), (e[1], v)]);
        assert_eq!(first.spawned, [NetId(0), NetId(1)]);
        // The first vehicle despawns, so the second moves up an index.
        let second = ids.apply(&[(e[1], v), (e[2], NetKind::Drone)]);
        assert_eq!(second.despawned, [NetId(0)]);
        assert_eq!(second.spawned, [NetId(2)]);
        assert_eq!(ids.id(e[1]), Some(NetId(1)));
        assert_eq!(ids.entity(NetId(0)), None);
        assert_eq!(
            ids.apply(&[(e[1], v), (e[2], NetKind::Drone)]),
            NetChanges::default()
        );
    }

    #[test]
    fn a_wheels_rotation_splits_into_steer_and_spin() {
        for (steer, spin) in [(0.0, 0.0), (0.4, 1.2), (-0.5, -2.9), (0.3, 3.0)] {
            let q = Quat::from_rotation_y(steer) * Quat::from_rotation_x(spin);
            for q in [q, -q] {
                let (a, b) = steer_and_spin(q);
                assert!((a - steer).abs() < 1e-4, "steer {steer} read as {a}");
                assert!((b - spin).abs() < 1e-4, "spin {spin} read as {b}");
            }
        }
    }
}
