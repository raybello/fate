//! Rewinding a simulation exactly, for client prediction (FATE-57, spec 07b
//! §4, ADR 0013): the physics world's full snapshot (bodies, joints,
//! multibody coordinates, contacts and solver caches) plus every vehicle's
//! per-tick state outside physics (tyres, drivetrain, suspension, torque).
//!
//! A [`RewindState`] taken at tick S and loaded later puts the world back at
//! S, so stepping the same inputs again gives the same state, bit for bit.
//! It only reads and writes; nothing here runs in a normal tick, and it is
//! not in the state hash.

use bevy_ecs::prelude::*;
use fate_core::{Tick, Vec3};
use fate_sim::PhysicsWorld;
use fate_sim::drivetrain::{Drivetrain, DrivetrainTelemetry};
use fate_world::colliders::SavedColliders;

use crate::physics::Physics;
use crate::sim_host::SimHost;
use crate::terrain::{Clump, Terrain};
use crate::vehicle::{ControlState, SuspensionTelemetry, Vehicles, WheelTire};

/// One vehicle's state outside physics that changes from tick to tick.
#[derive(Clone, Debug)]
struct VehicleDyn {
    entity: Entity,
    control: Option<ControlState>,
    tires: Vec<WheelTire>,
    drivetrain: Option<Drivetrain>,
    drive_telemetry: DrivetrainTelemetry,
    wheel_torque: Vec<f32>,
    boost_left: u32,
    prev_vel: Vec3,
    susp: Vec<SuspensionTelemetry>,
    anti_roll_rate: Vec<(usize, usize, f32)>,
    ride_compression: Vec<f32>,
    steer_geometry: (f32, f32),
    lod_tier: u8,
    self_right: crate::self_right::SelfRight,
}

/// A world's state at one tick, to go back to.
#[derive(Clone, Debug)]
pub struct RewindState {
    /// Completed ticks.
    pub tick: Tick,
    physics: Option<fate_sim::RapierRewind>,
    /// Which of its bodies are the terrain's colliders.
    terrain: Option<SavedColliders>,
    /// The soil clumps, for how long each has lain still and lived.
    clumps: Vec<Clump>,
    vehicles: Vec<VehicleDyn>,
    /// [`structure`] then.
    structure: u64,
}

impl RewindState {
    /// Whether `world` can go back to this state: no entity got or lost a
    /// physics body since (a respawn, a husk or a pickup cleared, debris).
    /// A load brings back bodies, not entities, so an entity made since
    /// would point at a body that is not there, or is another's.
    pub fn fits(&self, world: &World) -> bool {
        self.structure == structure(world)
    }
}

/// Which entity has which physics body, as one number. The order of the
/// entities does not matter. Terrain colliders are not entities. Neither is
/// the body of a soil clump that has just settled, but it counts: a load
/// would bring it back after the terrain has let go of it.
fn structure(world: &World) -> u64 {
    let one = |e: Entity, b: fate_sim::BodyHandle| {
        let mut h = fate_core::hash::StateHasher::new();
        h.u64(e.to_bits()).u32(b.0);
        h.finish()
    };
    let vehicles = world
        .get_resource::<Vehicles>()
        .into_iter()
        .flat_map(|vs| &vs.0)
        .map(|v| one(v.entity, v.assembly.root));
    let settled = world
        .get_resource::<Terrain>()
        .into_iter()
        .flat_map(Terrain::dead)
        .map(|b| one(Entity::PLACEHOLDER, *b));
    let sum = vehicles.chain(settled).fold(0u64, u64::wrapping_add);
    let Some(mut q) = world.try_query::<(Entity, &crate::physics::SimBody)>() else {
        return sum;
    };
    q.iter(world)
        .map(|(e, b)| one(e, b.0))
        .fold(sum, u64::wrapping_add)
}

impl RewindState {
    /// Approximate heap bytes owned by this snapshot (excluding shared
    /// `SharedShape` / terrain `TriMesh` geometry held by `Arc`).
    pub fn bytes(&self) -> usize {
        self.physics.as_ref().map_or(0, |p| p.approx_bytes())
            + self
                .vehicles
                .iter()
                .map(|v| 64 + 48 * v.tires.len())
                .sum::<usize>()
    }
}

/// Local pose of one remote vehicle part relative to its chassis root, used
/// to update render transforms directly once child physics bodies are removed.
#[derive(Copy, Clone, Debug)]
pub struct RemotePartOffset {
    /// Part index in `VehicleEntry::assembly.parts`.
    pub index: usize,
    /// ECS entity holding the part's render `Transform`.
    pub entity: Entity,
    /// Position in chassis-local space.
    pub pos: fate_core::Vec3,
    /// Rotation in chassis-local space.
    pub rot: fate_core::Quat,
}

/// Freezes every vehicle other than `own` on a networked client (ADR 0013):
/// removes their physics joints and child part bodies (keeping only the
/// disabled chassis body as an optional contact proxy), marks them LOD tier 3,
/// and returns each remote vehicle's chassis-relative part offsets for direct
/// render-transform updates.
pub fn freeze_remote_vehicles(
    world: &mut World,
    own: Entity,
) -> std::collections::BTreeMap<Entity, Vec<RemotePartOffset>> {
    if let Some(mut vs) = world.get_resource_mut::<Vehicles>() {
        for v in vs.0.iter_mut().filter(|v| v.entity == own) {
            v.lod_tier = 0;
        }
    }
    freeze_vehicles(world, |e| e != own)
}

/// [`freeze_remote_vehicles`] for the vehicles `which` picks, none of them
/// frozen already: after a respawn, a player's fresh vehicle, or the wreck
/// this client no longer drives. Parts that came off are debris and stay.
pub fn freeze_vehicles(
    world: &mut World,
    which: impl Fn(Entity) -> bool,
) -> std::collections::BTreeMap<Entity, Vec<RemotePartOffset>> {
    let mut offsets = std::collections::BTreeMap::new();
    let (joints, child_bodies, roots, proxy_colliders) = {
        let Some(p) = world.get_resource::<Physics>() else {
            return offsets;
        };
        let Some(vs) = world.get_resource::<Vehicles>() else {
            return offsets;
        };
        let mut joints = Vec::new();
        let mut child_bodies = Vec::new();
        let mut roots = Vec::new();
        let mut proxy_colliders = Vec::new();
        for v in &vs.0 {
            if !which(v.entity) {
                continue;
            }
            for j in &v.assembly.joints {
                if j.alive {
                    joints.push(j.joint);
                }
            }
            let root = v.assembly.root;
            if p.world.body_exists(root) {
                let r = p.world.body_state(root);
                let inv_rot = r.rot.inverse();
                let mut list = Vec::with_capacity(v.assembly.parts.len());
                let (mut ms, mut mc) = (0.0f32, Vec3::ZERO);
                for (i, pt) in v.assembly.parts.iter().enumerate() {
                    if !pt.attached {
                        continue;
                    }
                    let (lpos, lrot) = if pt.body == root || !p.world.body_exists(pt.body) {
                        (fate_core::Vec3::ZERO, fate_core::Quat::IDENTITY)
                    } else {
                        let s = p.world.body_state(pt.body);
                        (inv_rot * (s.pos - r.pos), (inv_rot * s.rot).normalize())
                    };
                    if p.world.body_exists(pt.body) {
                        let c = inv_rot * (p.world.body_com(pt.body) - r.pos);
                        ms += pt.mass;
                        mc += c * pt.mass;
                    }
                    if let Some(&pe) = v.parts.get(i) {
                        list.push(RemotePartOffset {
                            index: i,
                            entity: pe,
                            pos: lpos,
                            rot: lrot,
                        });
                        if pt.body != root
                            && let Some(bs) = world.get::<crate::physics::BodyShapes>(pe)
                        {
                            for (shape, iso) in &bs.shapes {
                                let mut desc = fate_sim::ColliderDesc::new(shape.clone());
                                desc.offset = lpos + lrot * iso.pos;
                                desc.rot = (lrot * iso.rot).normalize();
                                desc.groups = fate_sim::CollisionGroups::new(
                                    fate_sim::groups::VEHICLE,
                                    fate_sim::groups::ALL,
                                );
                                desc.friction = 0.8;
                                proxy_colliders.push((root, desc));
                            }
                        }
                    }
                    if pt.body != root {
                        child_bodies.push(pt.body);
                    }
                }
                let com = mc / ms.max(1e-6);
                roots.push((root, ms, com));
                offsets.insert(v.entity, list);
            }
        }
        (joints, child_bodies, roots, proxy_colliders)
    };
    if let Some(mut vs) = world.get_resource_mut::<Vehicles>() {
        for v in vs.0.iter_mut().filter(|v| which(v.entity)) {
            v.lod_tier = 3;
        }
    }
    if let Some(mut p) = world.get_resource_mut::<Physics>() {
        for j in joints {
            if p.world.joint_exists(j) {
                p.world.remove_joint(j);
            }
        }
        for b in child_bodies {
            if p.world.body_exists(b) {
                p.world.remove_body(b);
            }
        }
        for (root, desc) in proxy_colliders {
            if p.world.body_exists(root) {
                p.world.add_collider(root, &desc);
            }
        }
        for (root, ms, com) in roots {
            if p.world.body_exists(root) {
                if ms > 0.0 {
                    p.world.set_body_mass_com(root, Some(ms), Some(com));
                }
                p.world.set_body_enabled(root, false);
            }
        }
    }
    offsets
}

/// Enables or disables a remote vehicle's chassis body as a contact stand-in
/// when it enters or leaves the own vehicle's contact radius.
pub fn set_vehicle_proxy_enabled(world: &mut World, e: Entity, enabled: bool) {
    let root = world
        .get_resource::<Vehicles>()
        .and_then(|vs| vs.0.iter().find(|v| v.entity == e))
        .map(|v| v.assembly.root);
    let Some(root) = root else { return };
    if let Some(mut p) = world.get_resource_mut::<Physics>()
        && p.world.body_exists(root)
    {
        p.world.set_body_enabled(root, enabled);
    }
}

/// The state of `world` now.
pub fn save(world: &World) -> RewindState {
    let physics = world
        .get_resource::<Physics>()
        .map(|p| p.world.rewind_save());
    let client_only = world
        .get_resource::<crate::damage::ServerAuthority>()
        .is_some();
    let vehicles = world
        .get_resource::<Vehicles>()
        .map(|vs| {
            vs.0.iter()
                .filter(|v| !client_only || v.full_sim())
                .map(|v| VehicleDyn {
                    entity: v.entity,
                    control: world.get::<ControlState>(v.entity).copied(),
                    tires: v.tires.clone(),
                    drivetrain: v.drivetrain.as_ref().map(|(_, d)| d.clone()),
                    drive_telemetry: v.drive_telemetry,
                    wheel_torque: v.wheel_torque.clone(),
                    boost_left: v.boost_left,
                    prev_vel: v.prev_vel,
                    susp: v.susp.clone(),
                    anti_roll_rate: v.anti_roll_rate.clone(),
                    ride_compression: v.ride_compression.clone(),
                    steer_geometry: v.steer_geometry,
                    lod_tier: v.lod_tier,
                    self_right: v.self_right,
                })
                .collect()
        })
        .unwrap_or_default();
    RewindState {
        tick: world.get_resource::<Tick>().copied().unwrap_or_default(),
        physics,
        terrain: world.get_resource::<Terrain>().map(|t| t.colliders.save()),
        clumps: world
            .get_resource::<Terrain>()
            .map(|t| t.clumps.clone())
            .unwrap_or_default(),
        vehicles,
        structure: structure(world),
    }
}

/// Puts `world` back to `s`. Vehicles spawned since keep their state;
/// those gone since are not brought back. If the world's entities may have
/// changed since, ask [`RewindState::fits`] first.
pub fn load(world: &mut World, s: &RewindState) {
    load_physics(world, s);
    if let Some(mut t) = world.get_resource_mut::<Terrain>() {
        t.clumps.clone_from(&s.clumps);
    }
    if let Some(mut vs) = world.get_resource_mut::<Vehicles>() {
        for d in &s.vehicles {
            let Some(v) = vs.0.iter_mut().find(|v| v.entity == d.entity) else {
                continue;
            };
            v.tires.clone_from(&d.tires);
            if let (Some((_, dt)), Some(saved)) = (v.drivetrain.as_mut(), d.drivetrain.as_ref()) {
                dt.clone_from(saved);
            }
            v.drive_telemetry = d.drive_telemetry;
            v.wheel_torque.clone_from(&d.wheel_torque);
            v.boost_left = d.boost_left;
            v.prev_vel = d.prev_vel;
            v.susp.clone_from(&d.susp);
            v.anti_roll_rate.clone_from(&d.anti_roll_rate);
            v.ride_compression.clone_from(&d.ride_compression);
            v.steer_geometry = d.steer_geometry;
            v.lod_tier = d.lod_tier;
            v.self_right = d.self_right;
        }
    }
    for d in &s.vehicles {
        if let Some(saved) = d.control
            && let Some(mut control) = world.get_mut::<ControlState>(d.entity)
        {
            *control = saved;
        }
    }
    world.insert_resource(s.tick);
}

fn load_physics(world: &mut World, s: &RewindState) {
    if let (Some(mut p), Some(phys)) = (world.get_resource_mut::<Physics>(), s.physics.as_ref()) {
        p.world.rewind_restore(phys);
    }
    restore_colliders(world, s.terrain.as_ref());
    world.insert_resource(s.tick);
}

/// The terrain's colliders, after the physics world they are in.
fn restore_colliders(world: &mut World, saved: Option<&SavedColliders>) {
    if let (Some(mut t), Some(saved)) = (world.get_resource_mut::<Terrain>(), saved) {
        let t = &mut *t;
        t.colliders.restore(saved, &t.world);
    }
}

impl SimHost {
    /// The state now, to [`SimHost::load_rewind`] later.
    pub fn save_rewind(&self) -> RewindState {
        save(&self.app.world)
    }

    /// Goes back to a saved state.
    pub fn load_rewind(&mut self, s: &RewindState) {
        load(&mut self.app.world, s);
    }
}

/// The world as a late joiner needs it (FATE-57): the tick, the physics
/// world, every vehicle's parts (attached, health share) in spawn order, and
/// the terrain's edit log.
#[derive(serde::Serialize, serde::Deserialize)]
struct WorldCapture {
    tick: u32,
    physics: Vec<u8>,
    parts: Vec<Vec<(bool, f32)>>,
    terrain_edits: Vec<(u32, fate_world::edit::Edit)>,
    /// Which of `physics`'s bodies are the terrain's colliders.
    terrain_colliders: Option<SavedColliders>,
    /// Which are soil clumps. The joiner drops them: it throws its own when
    /// it replays the edits, and has no entities for these.
    clump_bodies: Vec<u32>,
}

fn bincode_cfg() -> impl bincode::config::Config {
    bincode::config::standard()
}

/// Captures `world` for a client joining a match under way.
pub fn capture_world(world: &World) -> Vec<u8> {
    let c = WorldCapture {
        tick: world.get_resource::<Tick>().map_or(0, |t| t.0),
        physics: world
            .get_resource::<Physics>()
            .map(|p| p.world.snapshot())
            .unwrap_or_default(),
        parts: world
            .get_resource::<Vehicles>()
            .map(|vs| {
                vs.0.iter()
                    .map(|v| {
                        v.assembly
                            .parts
                            .iter()
                            .map(|p| {
                                (
                                    p.attached,
                                    if p.max_health > 0.0 {
                                        p.health / p.max_health
                                    } else {
                                        0.0
                                    },
                                )
                            })
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default(),
        terrain_edits: world
            .get_resource::<Terrain>()
            .map(|t| t.log.clone())
            .unwrap_or_default(),
        terrain_colliders: world.get_resource::<Terrain>().map(|t| t.colliders.save()),
        clump_bodies: world
            .get_resource::<Terrain>()
            .into_iter()
            .flat_map(|t| t.clumps.iter().map(|c| &c.body).chain(t.dead()))
            .map(|b| b.0)
            .collect(),
    };
    bincode::serde::encode_to_vec(&c, bincode_cfg()).expect("a world capture serialises")
}

/// Loads a [`capture_world`] into a client's world, built from the same
/// scene: parts first (so the vehicles' structure matches the server's),
/// then the terrain edits, then the physics world and the tick. Returns the
/// tick it is at.
pub fn load_world(world: &mut World, bytes: &[u8]) -> Result<u32, String> {
    let (c, _): (WorldCapture, usize) =
        bincode::serde::decode_from_slice(bytes, bincode_cfg()).map_err(|e| e.to_string())?;
    let vehicles: Vec<Entity> = world
        .get_resource::<Vehicles>()
        .map(|vs| vs.0.iter().map(|v| v.entity).collect())
        .unwrap_or_default();
    for (e, parts) in vehicles.iter().zip(&c.parts) {
        for (i, &(attached, health)) in parts.iter().enumerate() {
            crate::damage::set_part_state(world, *e, i, health, attached);
        }
    }
    if let Some(mut t) = world.get_resource_mut::<Terrain>() {
        for (_, e) in &c.terrain_edits {
            t.pending.push(*e);
        }
    }
    if let Some(mut p) = world.get_resource_mut::<Physics>() {
        p.world.restore(&c.physics);
        for b in &c.clump_bodies {
            p.world.remove_body(fate_sim::BodyHandle(*b));
        }
    }
    restore_colliders(world, c.terrain_colliders.as_ref());
    world.insert_resource(Tick(c.tick));
    Ok(c.tick)
}
