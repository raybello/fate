//! Structures (FATE-98): fixed buildings drawn from a glb, with moving
//! parts. The first is the settlement garage bay (`data/structures/`), a
//! one-car workshop whose up-and-over door swings open as the player comes
//! near, and its parts shelf.
//!
//! A structure is one fixed body with the `COL_*` hulls of its main node,
//! and one kinematic body per door with the door node's hulls. A door turns
//! about its hinge (the door node's origin) by its open fraction times
//! `open_deg`; the hinge is kept relative to the fixed body, so the floating
//! origin carries it. Clients draw the glb's nodes on the entities
//! ([`StructureModel`]); the sim only reads the hulls.
//!
//! The Hollow walk around them: the navmesh reads every [`Structure`]'s
//! hulls, and a door is a way through while it is fully open (FATE-126).
//! [`spawn_shapes`] puts up a piece of plain shapes, such as a wall or a
//! ramp, and [`remove`] takes any structure down again.

use std::sync::OnceLock;

use bevy_ecs::prelude::*;
use fate_core::{Quat, Vec3};
use fate_sim::vehicle::{PartLibrary, iso_mul};
use fate_sim::{BodyDesc, BodyHandle, BodyKind, ColliderDesc, Isometry, PhysicsWorld, Shape};
use serde::Deserialize;

use crate::physics::Physics;
use crate::scavenge::Player;

/// Every structure file, compiled in.
pub static STRUCTURES: &[(&str, &str)] = include!(concat!(env!("OUT_DIR"), "/structures.rs"));

/// A door: a node of the structure's glb that turns about its origin.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DoorDef {
    /// The glb node; its origin is the hinge, its local X the hinge axis.
    pub node: String,
    /// Its `COL_*` hulls.
    pub hulls: Vec<String>,
    /// How far it turns open, degrees.
    pub open_deg: f32,
    /// Its bottom swings into the structure (towards +Z, the inside of a
    /// building whose front faces -Z).
    pub inward: bool,
    /// Seconds from shut to open.
    pub open_s: f32,
    /// It opens while the player is within this horizontal distance of the
    /// hinge, m.
    pub trigger_m: f32,
}

/// `data/structures/<name>.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StructureDef {
    /// Format version (1).
    pub version: u32,
    /// `structure.<name>`.
    pub id: String,
    /// The glb.
    pub model: String,
    /// The fixed node.
    pub node: String,
    /// Its `COL_*` hulls.
    pub hulls: Vec<String>,
    /// Doors.
    pub doors: Vec<DoorDef>,
    /// For a garage: the roster opens within this distance of the front, m
    /// (0: not a garage).
    pub pad_m: f32,
}

impl StructureDef {
    /// Parses and checks a structure file.
    pub fn parse(text: &str, path: &str) -> Result<Self, String> {
        let d: Self = ron::from_str(text).map_err(|e| format!("{path}: {e}"))?;
        if d.version != 1 {
            return Err(format!("{path}: unsupported version {}", d.version));
        }
        if !d.id.starts_with("structure.") {
            return Err(format!("{path}: id must start with structure."));
        }
        for door in &d.doors {
            if door.open_s <= 0.0 || !(0.0..=180.0).contains(&door.open_deg) {
                return Err(format!(
                    "{path}: door {} needs open_s > 0 and open_deg in 0..=180",
                    door.node
                ));
            }
        }
        if d.pad_m < 0.0 {
            return Err(format!("{path}: pad_m must not be negative"));
        }
        Ok(d)
    }
}

/// A structure by id, for example `structure.garage_bay`.
pub fn get(id: &str) -> Option<&'static StructureDef> {
    static ALL: OnceLock<Vec<StructureDef>> = OnceLock::new();
    ALL.get_or_init(|| {
        STRUCTURES
            .iter()
            .map(|(p, t)| StructureDef::parse(t, p).unwrap_or_else(|e| panic!("{e}")))
            .collect()
    })
    .iter()
    .find(|d| d.id == id)
}

/// On a structure entity (the fixed body, or a door): the glb node the
/// client draws on it, in the body's frame.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct StructureModel {
    /// The glb.
    pub model: String,
    /// The node.
    pub node: String,
    /// The node's pose in the body's frame (identity for a door, whose body
    /// sits at the hinge).
    pub local: Isometry,
}

/// On a structure's fixed entity: what [`remove`] takes down with it, and
/// what the navmesh reads.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Structure {
    /// The fixed body.
    pub body: BodyHandle,
    /// The door entities.
    pub doors: Vec<Entity>,
}

/// On a door entity: how it moves.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct Door {
    /// The structure's fixed body.
    pub frame: BodyHandle,
    /// The door's own (kinematic) body.
    pub body: BodyHandle,
    /// The hinge in the fixed body's frame (closed pose).
    pub hinge: Isometry,
    /// Turn when fully open, radians, signed.
    pub open_rad: f32,
    /// Seconds from shut to open.
    pub open_s: f32,
    /// Trigger distance, m.
    pub trigger_m: f32,
    /// Open fraction, 0 (shut) to 1.
    pub open: f32,
}

/// On a garage structure's fixed entity: the pad in front of it.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct GaragePad {
    /// The fixed body.
    pub body: BodyHandle,
    /// The pad's reach from the front centre, m.
    pub reach_m: f32,
}

/// The door pose for `open` fraction, in the fixed body's frame.
pub fn door_pose(d: &Door, open: f32) -> Isometry {
    let turn = Quat::from_axis_angle(Vec3::X, d.open_rad * open.clamp(0.0, 1.0));
    Isometry {
        pos: d.hinge.pos,
        rot: d.hinge.rot * turn,
    }
}

/// Spawns `def` at `at` from the glb in `lib`. Returns the fixed entity and
/// the door entities.
pub fn spawn(
    world: &mut World,
    def: &StructureDef,
    lib: &PartLibrary,
    at: Isometry,
) -> Result<(Entity, Vec<Entity>), String> {
    let model = lib
        .models
        .get(&def.model)
        .ok_or_else(|| format!("{}: model {} is not loaded", def.id, def.model))?;
    let main = model
        .node(&def.node)
        .ok_or_else(|| format!("{}: no node {}", def.id, def.node))?;
    let hulls = |names: &[String], frame: &Isometry| -> Result<Vec<(Shape, Isometry)>, String> {
        names
            .iter()
            .map(|h| {
                model
                    .points_in(h, frame)
                    .map(|p| (Shape::ConvexHull(p), Isometry::IDENTITY))
                    .ok_or_else(|| format!("{}: no hull {h}", def.id))
            })
            .collect()
    };
    let shapes = hulls(&def.hulls, &Isometry::IDENTITY)?;
    let (e, frame) = fixed(world, at, shapes);
    world.entity_mut(e).insert(StructureModel {
        model: def.model.clone(),
        node: def.node.clone(),
        local: main.world,
    });
    if def.pad_m > 0.0 {
        world.entity_mut(e).insert(GaragePad {
            body: frame,
            reach_m: def.pad_m,
        });
    }
    let mut doors = Vec::new();
    for d in &def.doors {
        let node = model
            .node(&d.node)
            .ok_or_else(|| format!("{}: no door node {}", def.id, d.node))?;
        let hinge = node.world;
        let shapes = hulls(&d.hulls, &hinge)?;
        let pose = iso_mul(&at, &hinge);
        let body = {
            let mut p = world.resource_mut::<Physics>();
            let body = p.world.add_body(&BodyDesc {
                kind: BodyKind::Kinematic,
                pos: pose.pos,
                rot: pose.rot,
                ..Default::default()
            });
            for (shape, iso) in &shapes {
                let mut c = ColliderDesc::new(shape.clone());
                c.offset = iso.pos;
                c.friction = 0.6;
                p.world.add_collider(body, &c);
            }
            body
        };
        let de = crate::physics::track_in(world, body, BodyKind::Kinematic, shapes);
        let sign = if d.inward { -1.0 } else { 1.0 };
        world.entity_mut(de).insert((
            StructureModel {
                model: def.model.clone(),
                node: d.node.clone(),
                local: Isometry::IDENTITY,
            },
            Door {
                frame,
                body,
                hinge,
                open_rad: sign * d.open_deg.to_radians(),
                open_s: d.open_s,
                trigger_m: d.trigger_m,
                open: 0.0,
            },
        ));
        doors.push(de);
    }
    world.entity_mut(e).insert(Structure {
        body: frame,
        doors: doors.clone(),
    });
    Ok((e, doors))
}

/// A fixed body of `shapes` at `at`, and its entity.
fn fixed(world: &mut World, at: Isometry, shapes: Vec<(Shape, Isometry)>) -> (Entity, BodyHandle) {
    let body = {
        let mut p = world.resource_mut::<Physics>();
        let body = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: at.pos,
            rot: at.rot,
            ..Default::default()
        });
        for (shape, iso) in &shapes {
            let mut c = ColliderDesc::new(shape.clone());
            c.offset = iso.pos;
            c.rot = iso.rot;
            c.friction = 0.8;
            p.world.add_collider(body, &c);
        }
        body
    };
    let e = crate::physics::track_in(world, body, BodyKind::Fixed, shapes);
    (e, body)
}

/// Puts up a structure of plain shapes at `at`: a wall, a ramp, a fence.
/// Players' building pieces go through here until they have models.
pub fn spawn_shapes(world: &mut World, at: Isometry, shapes: Vec<(Shape, Isometry)>) -> Entity {
    let (e, body) = fixed(world, at, shapes);
    world.entity_mut(e).insert(Structure {
        body,
        doors: Vec::new(),
    });
    e
}

/// Takes structure `e` down, doors and all. False if `e` is not one.
pub fn remove(world: &mut World, e: Entity) -> bool {
    let Some(s) = world.get::<Structure>(e).cloned() else {
        return false;
    };
    let mut bodies = vec![s.body];
    for d in s.doors {
        bodies.extend(world.get::<Door>(d).map(|d| d.body));
        world.despawn(d);
    }
    world.despawn(e);
    let mut p = world.resource_mut::<Physics>();
    for b in bodies {
        p.world.remove_body(b);
    }
    true
}

/// The corners of a shape's convex hull at `iso`, for the navmesh. Round
/// shapes give the box around them; meshes and height fields, which are
/// ground, give none.
pub(crate) fn corners(shape: &Shape, iso: &Isometry) -> Vec<Vec3> {
    let cuboid = |h: Vec3| -> Vec<Vec3> {
        (0..8)
            .map(|k| {
                let s = |b: i32| if k & b == 0 { -1.0 } else { 1.0 };
                h * Vec3::new(s(1), s(2), s(4))
            })
            .collect()
    };
    let points = match shape {
        Shape::Ball(r) => cuboid(Vec3::splat(*r)),
        Shape::Cuboid(h) => cuboid(*h),
        Shape::Capsule { half_h, r } => cuboid(Vec3::new(*r, half_h + r, *r)),
        Shape::Cylinder { half_h, r } => cuboid(Vec3::new(*r, *half_h, *r)),
        Shape::ConvexHull(p) => p.clone(),
        Shape::TriMesh { .. } | Shape::HeightField { .. } => Vec::new(),
    };
    points.iter().map(|p| iso.pos + iso.rot * *p).collect()
}

/// Opens each door while the player (on foot, or in the vehicle they
/// drive) is near its hinge and shuts it otherwise, at its speed, and moves its kinematic body there.
pub fn drive_doors(
    mut physics: ResMut<Physics>,
    player: Option<Res<Player>>,
    vehicles: Option<Res<crate::vehicle::Vehicles>>,
    driven: Query<(), With<crate::vehicle::DriverInput>>,
    mut q: Query<&mut Door>,
) {
    let dt = 1.0 / fate_core::TICK_HZ as f32;
    // The player: on foot, or the vehicle being driven.
    let mut at: Vec<Vec3> = player
        .map(|p| physics.world.body_state(p.body).pos)
        .into_iter()
        .collect();
    if let Some(vs) = vehicles {
        at.extend(
            vs.0.iter()
                .filter(|v| driven.contains(v.entity))
                .map(|v| physics.world.body_state(v.assembly.root).pos),
        );
    }
    for mut d in &mut q {
        let frame = physics.world.body_state(d.frame);
        let frame = Isometry {
            pos: frame.pos,
            rot: frame.rot,
        };
        let hinge = iso_mul(&frame, &d.hinge);
        let near = at.iter().any(|p| {
            let v = *p - hinge.pos;
            Vec3::new(v.x, 0.0, v.z).length() <= d.trigger_m
        });
        let step = dt / d.open_s;
        let open = if near {
            (d.open + step).min(1.0)
        } else {
            (d.open - step).max(0.0)
        };
        if open == d.open {
            continue;
        }
        d.open = open;
        let pose = iso_mul(&frame, &door_pose(&d, open));
        let mut s = physics.world.body_state(d.body);
        s.pos = pose.pos;
        s.rot = pose.rot;
        s.lin_vel = Vec3::ZERO;
        s.ang_vel = Vec3::ZERO;
        s.sleeping = false;
        physics.world.set_body_state(d.body, &s);
    }
}

/// Whether `pos` is on a garage pad: within its reach of the front centre
/// of a garage structure (FATE-98).
pub fn on_garage_pad(world: &mut World, pos: Vec3) -> bool {
    garage_pads(world).iter().any(|(front, reach)| {
        let v = pos - *front;
        Vec3::new(v.x, 0.0, v.z).length() <= *reach
    })
}

/// Every garage pad: the front centre of its garage (local) and its reach,
/// m (FATE-98; the objective cues ring it, FATE-158).
pub fn garage_pads(world: &World) -> Vec<(Vec3, f32)> {
    let pads: Vec<(BodyHandle, f32)> = world
        .iter_entities()
        .filter_map(|e| e.get::<GaragePad>().map(|p| (p.body, p.reach_m)))
        .collect();
    let physics = world.resource::<Physics>();
    pads.iter()
        .map(|(b, reach)| {
            let s = physics.world.body_state(*b);
            // The front faces -Z; the pad starts a few metres out from it.
            (s.pos + s.rot * Vec3::new(0.0, 0.0, -4.0), *reach)
        })
        .collect()
}

/// Adds [`drive_doors`] to the fixed step, before the physics step.
pub fn install(app: &mut fate_core::App) {
    app.fixed.add_systems(
        drive_doors
            .in_set(fate_core::FixedUpdate)
            .in_set(crate::physics::PreStep::World)
            .after(crate::scavenge::ScavengePre),
    );
}
