//! Cargo in a vehicle's bed (FATE-32, spec 06b §11).
//!
//! Items are rigid bodies in the bed, optionally strapped to the bed's
//! tie-down anchors. An item that stops moving relative to the bed **welds**:
//! its body goes away and its collider joins the bed's body, which takes on
//! its mass, so a settled load costs almost nothing to step. The weld lets go
//! on a hard contact, a crash, or when the bed's apparent gravity tilts past
//! the item's friction angle ([`fate_sim::cargo::apparent_gravity_releases`]),
//! and the item is a body again: loose cargo still slides under braking and
//! in turns, and bounces over bumps.
//!
//! Each vehicle keeps a [`Manifest`]. A vehicle parked for 30 s, or far from
//! the [`CargoFocus`], stows its items into the manifest and respawns them,
//! welded, when it moves again. Items that leave the cargo volume become
//! [`crate::scavenge::Pickup`]s (the same pickups as scavenged debris).
//!
//! Load items with [`CargoQueue`]: tests and scenarios place them at exact
//! spots, and the client's debug key drops one onto the lowest free spot.

use bevy_ecs::prelude::*;
use fate_core::{App, PrevTransform, Transform, Vec3};
use fate_sim::cargo::{
    CargoDef, CargoEntry, CargoLibrary, CargoRules, Manifest, apparent_gravity_releases,
};
use fate_sim::vehicle::{CargoAreaDef, PartLibrary, VehicleAssembly, iso_inv, iso_mul};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, ColliderHandle, CollisionGroups, FrictionCombine,
    Isometry, JointDesc, JointHandle, JointKind, PhysicsEvent, PhysicsWorld, QueryFilter, groups,
};

use crate::physics::{BodyShapes, Physics, PostStep, PreStep, SimBody};
use crate::vehicle::Vehicles;

/// The cargo prefabs and tuning (`data/cargo`).
#[derive(Resource, Clone, Debug)]
pub struct CargoContent {
    /// Prefabs by id.
    pub lib: CargoLibrary,
    /// Tuning.
    pub rules: CargoRules,
}

/// Where the player is, for stowing far-away cargo. Without it only the
/// parked rule stows.
#[derive(Resource, Copy, Clone, Debug, Default)]
pub struct CargoFocus(pub Option<Vec3>);

/// A cargo item's entity.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct CargoItem {
    /// Prefab id.
    pub item_id: String,
}

/// A welded item's entity follows its bed: its transform is the bed's pose
/// times `local`.
#[derive(Component, Copy, Clone, Debug, PartialEq)]
pub struct CargoFollow {
    /// The bed body.
    pub body: BodyHandle,
    /// The item's pose in the bed's frame.
    pub local: Isometry,
}

/// One load request.
#[derive(Clone, Debug, PartialEq)]
pub struct LoadCargo {
    /// Index into [`Vehicles`].
    pub vehicle: usize,
    /// Prefab id.
    pub item_id: String,
    /// Pose in the cargo part's frame; `None` drops the item onto the lowest
    /// free spot in the load volume.
    pub at: Option<Isometry>,
    /// Strap it to the nearest tie-down anchors.
    pub strapped: bool,
}

/// Load requests, served before the next physics step.
#[derive(Resource, Clone, Debug, Default)]
pub struct CargoQueue(pub Vec<LoadCargo>);

/// One strap: from a tie-down anchor (bed frame) to a point on the item (item
/// frame), at most `len` long.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Strap {
    /// Tie-down anchor in the bed's frame.
    pub tie: Vec3,
    /// Point on the item, in its frame.
    pub on_item: Vec3,
    /// Longest length, m (the length when strapped plus the slack).
    pub len: f32,
}

/// An item that broke (FATE-52): its prefab id and where it was, local.
#[derive(Clone, Debug, PartialEq)]
pub struct CargoBreak {
    /// Cargo prefab id.
    pub item_id: String,
    /// The vehicle it was in (index into `Vehicles`).
    pub vehicle: usize,
    /// Where it broke, local.
    pub pos: Vec3,
}

/// Items broken by hard hits, oldest first; a mission drains them.
#[derive(Resource, Clone, Debug, Default)]
pub struct CargoBreaks {
    /// The breaks not yet taken.
    pub events: Vec<CargoBreak>,
    /// Bodies of broken items, removed at the start of the next tick:
    /// their entities are despawned by a deferred command first.
    dead: Vec<BodyHandle>,
}

/// A live item in a vehicle's bed.
#[derive(Clone, Debug)]
pub struct LiveItem {
    /// Its entity.
    pub entity: Entity,
    /// Its body; `None` while welded.
    pub body: Option<BodyHandle>,
    /// Its collider: on its body, or on the bed while welded.
    pub collider: ColliderHandle,
    /// Its straps that have not broken.
    pub strap_specs: Vec<Strap>,
    /// The strap joints, one per spec, while it is a body.
    pub straps: Vec<JointHandle>,
    /// Pose in the bed's frame while welded.
    pub local: Isometry,
    /// Ticks it has been still relative to the bed.
    pub still_ticks: u32,
    /// Mass, kg.
    pub mass: f32,
    /// Friction μ against the bed.
    pub friction: f32,
    /// Broken by a hard hit (FATE-52): removed once it is a body.
    pub broken: bool,
}

impl LiveItem {
    /// Whether it is welded to the bed.
    pub fn welded(&self) -> bool {
        self.body.is_none()
    }
}

/// A vehicle's cargo: its area, manifest and live items.
#[derive(Clone, Debug)]
pub struct VehicleCargo {
    /// The cargo area from the vehicle file.
    pub area: CargoAreaDef,
    /// Index of the cargo part in the assembly.
    pub part: usize,
    /// The cargo part's own mass, kg.
    pub part_mass: f32,
    /// Mass of the welded items, kg, carried by the cargo part's body.
    pub welded_mass: f32,
    /// Tie-down anchors in the cargo part's frame.
    pub ties: Vec<Vec3>,
    /// What the vehicle carries; `items[i]` is `manifest.entries[i]` while live.
    pub manifest: Manifest,
    /// The live items (empty while stowed).
    pub items: Vec<LiveItem>,
    /// The items are only in the manifest.
    pub stowed: bool,
    /// Ticks the vehicle has been parked.
    pub parked_ticks: u32,
    /// Cargo-part velocity after the last step, for its acceleration.
    pub prev_vel: Option<Vec3>,
    /// The cargo part's acceleration, low-pass filtered, m/s².
    pub accel: Vec3,
    /// Items that fell out so far.
    pub fallen: u32,
    /// Items broken by hard hits so far (FATE-52).
    pub broken: u32,
    /// Weld releases so far by cause: apparent gravity, contact on the item,
    /// contact on the bed, crash.
    pub releases: [u32; 4],
}

impl VehicleCargo {
    /// The cargo state for a freshly assembled vehicle, or `None` without a
    /// cargo area.
    pub fn new(
        a: &VehicleAssembly,
        area: Option<&CargoAreaDef>,
        lib: &PartLibrary,
    ) -> Option<Self> {
        let area = area?.clone();
        let part = a.cargo_part?;
        let pdef = lib.part(&a.parts[part].part_id)?;
        let ties = area
            .ties
            .iter()
            .filter_map(|n| pdef.anchors.iter().find(|x| &x.name == n))
            .map(|x| Vec3::from(x.pos))
            .collect();
        Some(Self {
            area,
            part,
            part_mass: a.parts[part].mass,
            welded_mass: 0.0,
            ties,
            manifest: Manifest::default(),
            items: Vec::new(),
            stowed: false,
            parked_ticks: 0,
            prev_vel: None,
            accel: Vec3::ZERO,
            fallen: 0,
            broken: 0,
            releases: [0; 4],
        })
    }

    /// Live items currently welded.
    pub fn welded(&self) -> usize {
        self.items.iter().filter(|i| i.welded()).count()
    }

    /// The load volume in the cargo part's frame (centre, half-extents).
    fn volume_local(&self, part_pose_vs: &Isometry) -> (Vec3, Vec3) {
        let (c, h) = self.area.volume;
        (
            part_pose_vs.rot.inverse() * (Vec3::from(c) - part_pose_vs.pos),
            Vec3::from(h),
        )
    }
}

fn body_iso(world: &fate_sim::RapierWorld, b: BodyHandle) -> Isometry {
    let s = world.body_state(b);
    Isometry {
        pos: s.pos,
        rot: s.rot,
    }
}

/// Velocity of a body's point `p` (world space).
fn point_vel(s: &fate_sim::BodyState, p: Vec3) -> Vec3 {
    s.lin_vel + s.ang_vel.cross(p - s.pos)
}

/// The item's collider at `at` on its body (or on the bed while welded).
fn collider_desc(def: &CargoDef, rules: &CargoRules, at: Isometry) -> ColliderDesc {
    let (shape, srot) = def.shape.physics();
    let mut cd = ColliderDesc::new(shape);
    cd.offset = at.pos;
    cd.rot = at.rot * srot;
    cd.friction = def.friction;
    // The bed's load surfaces have μ 1, so the item's own μ decides.
    cd.friction_combine = FrictionCombine::Min;
    cd.restitution = def.restitution;
    // Massless: a body's mass is set explicitly, and the bed's is updated
    // when the item welds.
    cd.density = 0.0;
    cd.groups = CollisionGroups::new(
        groups::CARGO,
        groups::TERRAIN | groups::VEHICLE | groups::CARGO | groups::DEBRIS,
    );
    cd.contact_event_impulse = Some(rules.release_impulse_ns);
    cd
}

/// Straps over the item's top edges, from the two ties on each side that
/// bracket it along the bed.
fn plan_straps(rules: &CargoRules, def: &CargoDef, ties: &[Vec3], local: Isometry) -> Vec<Strap> {
    let he = def.shape.half_extents();
    let mut out = Vec::new();
    for side in [-1.0_f32, 1.0] {
        let mut on_side: Vec<Vec3> = ties.iter().copied().filter(|t| t.x * side > 0.0).collect();
        on_side.sort_by(|a, b| {
            (a.z - local.pos.z)
                .abs()
                .partial_cmp(&(b.z - local.pos.z).abs())
                .expect("finite")
        });
        for tie in on_side.into_iter().take(2) {
            let along = (tie.z - local.pos.z).clamp(-he.z, he.z) * 0.8;
            let on_item = Vec3::new(side * he.x * 0.9, he.y, along);
            let len = (local.pos + local.rot * on_item).distance(tie) + rules.strap_slack_m;
            out.push(Strap { tie, on_item, len });
        }
    }
    out
}

fn add_straps(
    world: &mut fate_sim::RapierWorld,
    rules: &CargoRules,
    bed: BodyHandle,
    body: BodyHandle,
    specs: &[Strap],
) -> Vec<JointHandle> {
    specs
        .iter()
        .map(|s| {
            let mut j = JointDesc::new(
                bed,
                body,
                Isometry::from_pos(s.tie),
                Isometry::from_pos(s.on_item),
                JointKind::Distance {
                    min: 0.0,
                    max: s.len,
                },
            );
            j.break_impulse = Some(rules.strap_break_impulse_ns);
            // The crate still rests on the bed it is strapped to.
            j.contacts = true;
            world.add_joint(&j)
        })
        .collect()
}

/// A body for the item at `local` in the bed's frame, moving with the bed.
fn add_item_body(
    world: &mut fate_sim::RapierWorld,
    rules: &CargoRules,
    def: &CargoDef,
    bed: BodyHandle,
    local: Isometry,
) -> (BodyHandle, ColliderHandle) {
    let bs = world.body_state(bed);
    let w = iso_mul(
        &Isometry {
            pos: bs.pos,
            rot: bs.rot,
        },
        &local,
    );
    let body = world.add_body(&BodyDesc {
        kind: BodyKind::Dynamic,
        pos: w.pos,
        rot: w.rot,
        lin_vel: point_vel(&bs, w.pos),
        ang_vel: bs.ang_vel,
        mass: Some(def.mass_kg),
        ..Default::default()
    });
    let collider = world.add_collider(body, &collider_desc(def, rules, Isometry::IDENTITY));
    (body, collider)
}

/// Spawns cargo item `item_id` at `at` (local) as a pickup: driving within
/// the pickup radius collects it into the inventory, and a mission loads it
/// into the bed (FATE-52: the pipe sections at the depot). A `fixed` one
/// rests where it is placed (a mission's depot, which may be far from the
/// terrain colliders around the player); otherwise it is a loose body.
/// Returns its entity and body, or `None` for an unknown item.
pub fn spawn_pickup_in(
    world: &mut World,
    item_id: &str,
    at: Isometry,
    fixed: bool,
) -> Option<(Entity, BodyHandle)> {
    let (def, rules) = {
        let c = world.get_resource::<CargoContent>()?;
        (c.lib.get(item_id)?.clone(), c.rules.clone())
    };
    let (body, pickup) = {
        let mut p = world.resource_mut::<Physics>();
        let kind = if fixed {
            BodyKind::Fixed
        } else {
            BodyKind::Dynamic
        };
        let body = p.world.add_body(&BodyDesc {
            kind,
            pos: at.pos,
            rot: at.rot,
            mass: Some(def.mass_kg),
            ..Default::default()
        });
        p.world
            .add_collider(body, &collider_desc(&def, &rules, Isometry::IDENTITY));
        let pickup = crate::scavenge::Pickup::cargo(&mut p.world, item_id, body);
        (body, pickup)
    };
    let (shape, srot) = def.shape.physics();
    let e = crate::physics::track_in(
        world,
        body,
        if fixed {
            BodyKind::Fixed
        } else {
            BodyKind::Dynamic
        },
        vec![(
            shape,
            Isometry {
                pos: Vec3::ZERO,
                rot: srot,
            },
        )],
    );
    world.entity_mut(e).insert(pickup);
    if let Some((glb, node)) = &def.model {
        world
            .entity_mut(e)
            .insert(crate::structure::StructureModel {
                model: glb.clone(),
                node: node.clone(),
                local: Isometry::IDENTITY,
            });
    }
    Some((e, body))
}

/// Spawns one item and its entity: as a body (with its straps), or welded.
#[allow(clippy::too_many_arguments)]
fn spawn_item(
    world: &mut fate_sim::RapierWorld,
    commands: &mut Commands,
    rules: &CargoRules,
    def: &CargoDef,
    cargo: &mut VehicleCargo,
    bed: BodyHandle,
    local: Isometry,
    strapped: bool,
    weld: bool,
) -> LiveItem {
    let strap_specs = if strapped {
        plan_straps(rules, def, &cargo.ties, local)
    } else {
        Vec::new()
    };
    let (shape, srot) = def.shape.physics();
    let shapes = BodyShapes {
        shapes: vec![(
            shape,
            Isometry {
                pos: Vec3::ZERO,
                rot: srot,
            },
        )],
        kind: BodyKind::Dynamic,
    };
    let w = iso_mul(&body_iso(world, bed), &local);
    let t = Transform {
        pos: w.pos,
        rot: w.rot,
    };
    let tag = CargoItem {
        item_id: def.id.clone(),
    };
    // Its model, drawn as a structure's is (FATE-52: the pipe sections).
    let model = def
        .model
        .as_ref()
        .map(|(glb, node)| crate::structure::StructureModel {
            model: glb.clone(),
            node: node.clone(),
            local: Isometry::IDENTITY,
        });
    if weld {
        let collider = world.add_collider(bed, &collider_desc(def, rules, local));
        cargo.welded_mass += def.mass_kg;
        world.set_body_mass(bed, cargo.part_mass + cargo.welded_mass);
        let entity = commands
            .spawn((
                CargoFollow { body: bed, local },
                shapes,
                t,
                PrevTransform(t),
                tag,
            ))
            .id();
        if let Some(m) = model {
            commands.entity(entity).insert(m);
        }
        return LiveItem {
            entity,
            body: None,
            collider,
            strap_specs,
            straps: Vec::new(),
            local,
            still_ticks: 0,
            mass: def.mass_kg,
            friction: def.friction,
            broken: false,
        };
    }
    let (body, collider) = add_item_body(world, rules, def, bed, local);
    let straps = add_straps(world, rules, bed, body, &strap_specs);
    let entity = commands
        .spawn((SimBody(body), shapes, t, PrevTransform(t), tag))
        .id();
    if let Some(m) = model {
        commands.entity(entity).insert(m);
    }
    LiveItem {
        entity,
        body: Some(body),
        collider,
        strap_specs,
        straps,
        local,
        still_ticks: 0,
        mass: def.mass_kg,
        friction: def.friction,
        broken: false,
    }
}

/// Welds item `k` where it is: its body (and straps) go, its collider joins
/// the bed, and the bed takes its mass.
fn weld_item(
    world: &mut fate_sim::RapierWorld,
    commands: &mut Commands,
    rules: &CargoRules,
    def: &CargoDef,
    cargo: &mut VehicleCargo,
    bed: BodyHandle,
    k: usize,
) {
    let item = &mut cargo.items[k];
    let Some(body) = item.body.take() else {
        return;
    };
    let local = iso_mul(&iso_inv(&body_iso(world, bed)), &body_iso(world, body));
    // Removing the body removes its collider and strap joints too.
    world.remove_body(body);
    item.straps.clear();
    item.local = local;
    item.collider = world.add_collider(bed, &collider_desc(def, rules, local));
    let entity = item.entity;
    cargo.welded_mass += item.mass;
    world.set_body_mass(bed, cargo.part_mass + cargo.welded_mass);
    commands
        .entity(entity)
        .remove::<SimBody>()
        .insert(CargoFollow { body: bed, local });
}

/// Releases item `k`'s weld: it is a body again, moving with the bed, with
/// its straps back.
fn release_item(
    world: &mut fate_sim::RapierWorld,
    commands: &mut Commands,
    rules: &CargoRules,
    def: &CargoDef,
    cargo: &mut VehicleCargo,
    bed: BodyHandle,
    k: usize,
) {
    let item = &mut cargo.items[k];
    if !item.welded() {
        return;
    }
    world.remove_collider(item.collider);
    let (body, collider) = add_item_body(world, rules, def, bed, item.local);
    item.body = Some(body);
    item.collider = collider;
    item.straps = add_straps(world, rules, bed, body, &item.strap_specs);
    item.still_ticks = 0;
    let (entity, mass) = (item.entity, item.mass);
    cargo.welded_mass = (cargo.welded_mass - mass).max(0.0);
    world.set_body_mass(bed, cargo.part_mass + cargo.welded_mass);
    commands
        .entity(entity)
        .remove::<CargoFollow>()
        .insert(SimBody(body));
}

/// Takes a live item out of whatever vehicle carries it (FATE-125: the
/// crane's magnet lifts cargo back out of a bed): it leaves the manifest
/// and is a plain loose body again, where it was, with no straps. Returns
/// its body and prefab id, or `None` if `entity` is not live cargo.
pub fn take_item(world: &mut World, entity: Entity) -> Option<(BodyHandle, String)> {
    let content = world.get_resource::<CargoContent>()?.clone();
    let taken = world.resource_scope(|world, mut vs: Mut<Vehicles>| {
        let mut p = world.resource_mut::<Physics>();
        for v in vs.0.iter_mut() {
            let bed = v.cargo.as_ref().map(|c| v.assembly.parts[c.part].body);
            let (Some(cargo), Some(bed)) = (v.cargo.as_mut(), bed) else {
                continue;
            };
            let Some(k) = cargo.items.iter().position(|i| i.entity == entity) else {
                continue;
            };
            let item = cargo.items.remove(k);
            let id = cargo.manifest.entries.remove(k).item_id;
            let def = content.lib.get(&id)?;
            let body = match item.body {
                Some(b) => {
                    for j in item.straps {
                        if p.world.joint_exists(j) {
                            p.world.remove_joint(j);
                        }
                    }
                    b
                }
                None => {
                    p.world.remove_collider(item.collider);
                    cargo.welded_mass = (cargo.welded_mass - item.mass).max(0.0);
                    p.world
                        .set_body_mass(bed, cargo.part_mass + cargo.welded_mass);
                    add_item_body(&mut p.world, &content.rules, def, bed, item.local).0
                }
            };
            return Some((body, id));
        }
        None
    })?;
    world
        .entity_mut(entity)
        .remove::<(CargoFollow, CargoItem)>()
        .insert(SimBody(taken.0));
    Some(taken)
}

/// The lowest free spot for `def` in the load volume, in the cargo part's
/// frame: the item is swept down from above at points on a grid, and the
/// one that comes to rest lowest wins (so items fill the floor, then stack).
fn free_spot(
    world: &fate_sim::RapierWorld,
    cargo: &VehicleCargo,
    part_pose_vs: &Isometry,
    bed: BodyHandle,
    def: &CargoDef,
) -> Option<Isometry> {
    let (c, h) = cargo.volume_local(part_pose_vs);
    let he = def.shape.half_extents();
    let bed_iso = body_iso(world, bed);
    let (shape, srot) = def.shape.physics();
    let filter = QueryFilter {
        groups: CollisionGroups::new(groups::CARGO, groups::VEHICLE | groups::CARGO),
        exclude_body: None,
        exclude_sensors: true,
        exclude_fixed: false,
    };
    let mut best: Option<(f32, Vec3)> = None;
    // A fine grid for round items (FATE-52): pipes pack edge to edge on the
    // floor and the next layer settles into the grooves between them. On a
    // 0.2 m grid a lying pipe could only perch on another's curve, and the
    // ride rolled it over the side.
    let step = match def.shape {
        fate_sim::cargo::CargoShape::Cylinder { .. } => 0.05,
        _ => 0.2,
    };
    let nx = ((2.0 * (h.x - he.x)) / step).floor().max(0.0) as i32;
    let nz = ((2.0 * (h.z - he.z)) / step).floor().max(0.0) as i32;
    for iz in 0..=nz {
        for ix in 0..=nx {
            let x = c.x - (h.x - he.x) + step * ix as f32;
            let z = c.z - (h.z - he.z) + step * iz as f32;
            let top = Vec3::new(x, c.y + h.y + he.y + 0.3, z);
            let wpos = bed_iso.pos + bed_iso.rot * top;
            let down = bed_iso.rot * Vec3::NEG_Y;
            let max = 2.0 * h.y + 0.6;
            let Some(hit) = world.shape_cast(&shape, wpos, bed_iso.rot * srot, down, max, filter)
            else {
                continue;
            };
            let rest = top - Vec3::Y * (hit.toi - 0.01);
            if rest.y + he.y > c.y + h.y + 0.3 {
                continue;
            }
            if best.is_none_or(|(y, _)| rest.y < y - 1e-3) {
                best = Some((rest.y, rest));
            }
        }
    }
    best.map(|(_, p)| Isometry::from_pos(p))
}

/// Serves [`CargoQueue`] before the physics step.
pub fn load_cargo(
    mut commands: Commands,
    mut p: ResMut<Physics>,
    content: Option<Res<CargoContent>>,
    queue: Option<ResMut<CargoQueue>>,
    vehicles: Option<ResMut<Vehicles>>,
    breaks: Option<ResMut<CargoBreaks>>,
) {
    // Broken items' bodies (FATE-52): their entities went last tick.
    if let Some(mut b) = breaks {
        for body in std::mem::take(&mut b.dead) {
            if p.world.body_exists(body) {
                p.world.remove_body(body);
            }
        }
    }
    let (Some(content), Some(mut queue), Some(mut vehicles)) = (content, queue, vehicles) else {
        return;
    };
    for req in std::mem::take(&mut queue.0) {
        let Some(entry) = vehicles.0.get_mut(req.vehicle) else {
            continue;
        };
        let Some(def) = content.lib.get(&req.item_id) else {
            continue;
        };
        let a = &entry.assembly;
        let Some(cargo) = entry.cargo.as_mut() else {
            continue;
        };
        if cargo.stowed {
            continue;
        }
        let part = &a.parts[cargo.part];
        if !part.attached {
            continue;
        }
        let bed = part.body;
        let local = match req.at {
            Some(at) => at,
            None => match free_spot(&p.world, cargo, &part.pose_vs, bed, def) {
                Some(at) => at,
                None => continue,
            },
        };
        let item = spawn_item(
            &mut p.world,
            &mut commands,
            &content.rules,
            def,
            cargo,
            bed,
            local,
            req.strapped,
            false,
        );
        cargo.manifest.entries.push(CargoEntry {
            item_id: req.item_id.clone(),
            local_pos: local.pos,
            local_rot: local.rot,
            strapped: req.strapped,
        });
        cargo.items.push(item);
    }
}

/// After the physics step: weld, release, fall-out, the manifest, and stowing.
pub fn update_cargo(
    mut commands: Commands,
    mut p: ResMut<Physics>,
    content: Option<Res<CargoContent>>,
    focus: Option<Res<CargoFocus>>,
    vehicles: Option<ResMut<Vehicles>>,
    mut breaks: Option<ResMut<CargoBreaks>>,
) {
    let (Some(content), Some(mut vehicles)) = (content, vehicles) else {
        return;
    };
    let rules = &content.rules;
    let dt = p.cfg.dt;
    let settle = (rules.weld_settle_s / dt).round() as u32;
    let p = &mut *p;
    for (vi, entry) in vehicles.0.iter_mut().enumerate() {
        let a = &entry.assembly;
        let Some(cargo) = entry.cargo.as_mut() else {
            continue;
        };
        let part = &a.parts[cargo.part];
        if !part.attached || !p.world.body_exists(part.body) {
            continue;
        }
        let bed = part.body;
        let bs = p.world.body_state(bed);
        let bed_iso = Isometry {
            pos: bs.pos,
            rot: bs.rot,
        };
        let raw = cargo.prev_vel.map_or(Vec3::ZERO, |v| (bs.lin_vel - v) / dt);
        let alpha = dt / (rules.accel_filter_s + dt);
        cargo.accel += (raw - cargo.accel) * alpha;
        let accel = cargo.accel;
        let crash = cargo
            .prev_vel
            .is_some_and(|v| (bs.lin_vel - v).length() > rules.release_delta_v_mps);
        cargo.prev_vel = Some(bs.lin_vel);
        let up = bs.rot * Vec3::Y;

        // Stow when parked long enough or far from the focus; respawn, welded,
        // when the vehicle moves again.
        let speed = p.world.body_state(a.root).lin_vel.length();
        if speed < rules.parked_mps {
            cargo.parked_ticks = cargo.parked_ticks.saturating_add(1);
        } else {
            cargo.parked_ticks = 0;
        }
        let far = focus
            .as_ref()
            .and_then(|f| f.0)
            .is_some_and(|f| f.distance(bs.pos) > rules.stow_far_m);
        let parked_long = cargo.parked_ticks as f32 * dt >= rules.stow_parked_s;
        if !cargo.stowed && (parked_long || far) && !cargo.items.is_empty() {
            for item in cargo.items.drain(..) {
                match item.body {
                    Some(b) => p.world.remove_body(b),
                    None => p.world.remove_collider(item.collider),
                }
                commands.entity(item.entity).despawn();
            }
            cargo.welded_mass = 0.0;
            p.world.set_body_mass(bed, cargo.part_mass);
            cargo.stowed = true;
            continue;
        }
        if cargo.stowed {
            if parked_long || far {
                continue;
            }
            let entries = cargo.manifest.entries.clone();
            for e in &entries {
                let Some(def) = content.lib.get(&e.item_id) else {
                    continue;
                };
                let local = Isometry {
                    pos: e.local_pos,
                    rot: e.local_rot,
                };
                let item = spawn_item(
                    &mut p.world,
                    &mut commands,
                    rules,
                    def,
                    cargo,
                    bed,
                    local,
                    e.strapped,
                    true,
                );
                cargo.items.push(item);
            }
            cargo.stowed = false;
            continue;
        }

        // Releases from hard contacts on the items or the bed.
        let bed_colliders = &part.colliders;
        let mut hit = vec![false; cargo.items.len()];
        let mut peak = vec![0.0_f32; cargo.items.len()];
        let mut bed_hit = false;
        for ev in &p.events {
            match ev {
                PhysicsEvent::Contact { a, b, impulse, .. }
                    if *impulse > rules.release_impulse_ns =>
                {
                    for (k, item) in cargo.items.iter().enumerate() {
                        if item.collider == *a || item.collider == *b {
                            hit[k] = true;
                            peak[k] = peak[k].max(*impulse);
                        }
                    }
                    if bed_colliders.contains(a) || bed_colliders.contains(b) {
                        bed_hit = true;
                    }
                }
                PhysicsEvent::JointBroken { joint, .. } => {
                    for (k, item) in cargo.items.iter_mut().enumerate() {
                        if let Some(i) = item.straps.iter().position(|j| j == joint) {
                            item.straps.remove(i);
                            item.strap_specs.remove(i);
                            if item.strap_specs.is_empty() {
                                cargo.manifest.entries[k].strapped = false;
                            }
                        }
                    }
                }
                _ => {}
            }
        }

        // A hit over an item's break impulse breaks it (FATE-52); the hit
        // also releases a welded item, and it goes once it is a body.
        for (k, item) in cargo.items.iter_mut().enumerate() {
            let breaks_at = content
                .lib
                .get(&cargo.manifest.entries[k].item_id)
                .and_then(|d| d.break_impulse_ns);
            if breaks_at.is_some_and(|b| peak[k] > b) {
                item.broken = true;
            }
        }
        let (vc, vh) = cargo.volume_local(&part.pose_vs);
        let margin = Vec3::splat(rules.fall_out_margin_m);
        let mut k = 0;
        while k < cargo.items.len() {
            let Some(def) = content.lib.get(&cargo.manifest.entries[k].item_id) else {
                k += 1;
                continue;
            };
            let causes = [
                apparent_gravity_releases(
                    accel,
                    up,
                    cargo.items[k].friction,
                    rules.release_min_normal_g,
                ),
                hit[k],
                bed_hit,
                crash,
            ];
            let release = causes.iter().any(|&c| c);
            match cargo.items[k].body {
                None => {
                    if release {
                        for (n, c) in cargo.releases.iter_mut().zip(causes) {
                            *n += c as u32;
                        }
                        release_item(&mut p.world, &mut commands, rules, def, cargo, bed, k);
                    }
                }
                Some(body) if cargo.items[k].broken => {
                    let s = p.world.body_state(body);
                    let id = cargo.manifest.entries.remove(k).item_id;
                    let item = cargo.items.remove(k);
                    for j in item.straps {
                        if p.world.joint_exists(j) {
                            p.world.remove_joint(j);
                        }
                    }
                    commands.entity(item.entity).despawn();
                    // `install` adds CargoBreaks with the cargo systems.
                    if let Some(b) = breaks.as_deref_mut() {
                        b.dead.push(body);
                        b.events.push(CargoBreak {
                            item_id: id,
                            vehicle: vi,
                            pos: s.pos,
                        });
                    }
                    cargo.broken += 1;
                    continue;
                }
                Some(body) => {
                    let s = p.world.body_state(body);
                    let local_pos = bed_iso.rot.inverse() * (s.pos - bed_iso.pos);
                    let local_rot = bed_iso.rot.inverse() * s.rot;
                    // Fallen out: outside the volume, with no strap left.
                    let off = (local_pos - vc).abs() - vh - margin;
                    if cargo.items[k].strap_specs.is_empty()
                        && off.max_element() > 0.0
                        && def.break_impulse_ns.is_some()
                    {
                        // A breakable item that falls out breaks on landing
                        // (FATE-52: a pipe section cracks a flange).
                        cargo.items[k].broken = true;
                        continue;
                    }
                    if cargo.items[k].strap_specs.is_empty() && off.max_element() > 0.0 {
                        let id = cargo.manifest.entries.remove(k).item_id;
                        let item = cargo.items.remove(k);
                        // The one pickup path (FATE-34): collected within
                        // the pickup radius into the inventory as an item.
                        let pickup = crate::scavenge::Pickup::cargo(&mut p.world, &id, body);
                        commands
                            .entity(item.entity)
                            .remove::<CargoItem>()
                            .insert(pickup);
                        cargo.fallen += 1;
                        continue;
                    }
                    let entry = &mut cargo.manifest.entries[k];
                    entry.local_pos = local_pos;
                    entry.local_rot = local_rot;
                    let rel_v = (s.lin_vel - point_vel(&bs, s.pos)).length();
                    let rel_w = (s.ang_vel - bs.ang_vel).length();
                    let item = &mut cargo.items[k];
                    if rel_v < rules.weld_lin_mps && rel_w < rules.weld_ang_rad_s {
                        item.still_ticks += 1;
                    } else {
                        item.still_ticks = 0;
                    }
                    if item.still_ticks >= settle && !release {
                        weld_item(&mut p.world, &mut commands, rules, def, cargo, bed, k);
                    }
                }
            }
            k += 1;
        }
    }
}

/// Moves welded items' entities with their beds.
pub fn follow_beds(p: Res<Physics>, mut q: Query<(&CargoFollow, &mut Transform)>) {
    for (f, mut t) in &mut q {
        if !p.world.body_exists(f.body) {
            continue;
        }
        let w = iso_mul(&body_iso(&p.world, f.body), &f.local);
        t.pos = w.pos;
        t.rot = w.rot;
    }
}

/// Inserts the cargo content and schedules loading before the physics step
/// and the cargo update after it. Called by [`crate::vehicle::install`].
pub fn install(app: &mut App) {
    app.world.insert_resource(CargoContent {
        lib: crate::content::cargo_library().expect("embedded data/cargo"),
        rules: crate::content::cargo_rules().expect("embedded data/cargo/rules.ron"),
    });
    app.world.init_resource::<CargoQueue>();
    app.world.init_resource::<CargoFocus>();
    app.world.init_resource::<CargoBreaks>();
    app.fixed.add_systems(
        (
            load_cargo
                .in_set(PreStep::World)
                .after(crate::scavenge::ScavengePre)
                .after(crate::structure::drive_doors),
            (update_cargo, follow_beds).chain().in_set(PostStep::Cargo),
        )
            .in_set(fate_core::FixedUpdate),
    );
}
