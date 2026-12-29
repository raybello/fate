//! Loose physics props (FATE-109): the wreck shell's and the derailed
//! bogies' chunks, from `data/props/*.ron`.
//!
//! Each chunk is its own dynamic body with its glb hulls as colliders. The
//! player can scavenge it (a [`SalvageNode`] on the prop's loot table), and a
//! hard enough hit breaks it: the body goes and salvage pickups worth the
//! damage rules' salvage share of its material bill drop where it was.
//! Props that hold together (the bus chassis, the locomotive, the box body)
//! are vehicles of class `Prop` instead, from `data/vehicles/`.

use bevy_ecs::prelude::*;
use fate_core::{App, FixedUpdate, Quat, Vec3};
use fate_sim::vehicle::{PartKind, PartLibrary, iso_mul};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, ColliderHandle, CollisionGroups, Isometry,
    PhysicsEvent, PhysicsWorld, Shape, groups,
};
use serde::Deserialize;

use crate::physics::Physics;
use crate::scavenge::SalvageNode;

/// A loose prop (`data/props/<id>.ron`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropDef {
    /// Format version (1).
    pub version: u32,
    /// `prop.<name>`.
    pub id: String,
    /// The glb its chunks come from.
    pub model: String,
    /// Loot table the player scavenges each chunk on, if any.
    #[serde(default)]
    pub salvage: Option<fate_world::prefab::Salvage>,
    /// The chunks.
    pub chunks: Vec<ChunkDef>,
}

/// One chunk of a prop.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChunkDef {
    /// The glb node it draws.
    pub node: String,
    /// Its `COL_*` hulls.
    pub hulls: Vec<String>,
    /// Mass, kg.
    pub mass: f32,
    /// A contact impulse above this in one substep breaks it, N·s.
    pub break_impulse_ns: f32,
    /// The part kind its salvage bill follows (`data/damage.ron`).
    pub kind: PartKind,
}

impl PropDef {
    /// Parses and checks a prop file.
    pub fn parse(text: &str, path: &str) -> Result<Self, String> {
        let p: Self = ron::from_str(text).map_err(|e| format!("{path}: {e}"))?;
        if p.version != 1 {
            return Err(format!("{path}: unsupported version {}", p.version));
        }
        if p.chunks.is_empty() {
            return Err(format!("{path}: a prop needs at least one chunk"));
        }
        Ok(p)
    }
}

/// On a chunk's entity.
#[derive(Component, Clone, Debug, PartialEq)]
pub struct PropChunk {
    /// The prop's id.
    pub prop: String,
    /// Its body.
    pub body: BodyHandle,
    /// Its colliders, to match contacts.
    pub colliders: Vec<ColliderHandle>,
    /// Break impulse, N·s.
    pub break_impulse_ns: f32,
    /// Salvage bill kind.
    pub kind: PartKind,
    /// Mass, kg.
    pub mass: f32,
    /// Where the prop spawned (FATE-136), and this chunk's index in it.
    pub placed: crate::debris::Placed,
    /// The chunk's index in the prop.
    pub piece: usize,
    /// Its catalog object, `"<prop id>/<node>"`.
    pub object: String,
}

/// A chunk broke (for the HUD and effects; nothing reads it back).
#[derive(bevy_ecs::message::Message, Clone, Debug, PartialEq)]
pub struct ChunkBroken {
    /// The prop's id.
    pub prop: String,
    /// Where it was.
    pub pos: Vec3,
    /// The impulse that broke it, N·s.
    pub impulse: f32,
}

/// Spawns prop `def` with its model origin at `at`. Returns the chunks'
/// entities.
pub fn spawn_prop(
    world: &mut World,
    def: &PropDef,
    lib: &PartLibrary,
    at: Isometry,
    seed: u64,
) -> Result<Vec<Entity>, String> {
    let model = lib
        .models
        .get(&def.model)
        .ok_or_else(|| format!("{}: model {} is not loaded", def.id, def.model))?;
    let mut out = Vec::with_capacity(def.chunks.len());
    let placed = crate::debris::place(world, at.pos);
    for (k, c) in def.chunks.iter().enumerate() {
        let node = model
            .node(&c.node)
            .ok_or_else(|| format!("{}: no node {}", def.id, c.node))?;
        let pose = iso_mul(&at, &node.world);
        let mut shapes = Vec::new();
        for h in &c.hulls {
            let pts = model
                .points_in(h, &node.world)
                .ok_or_else(|| format!("{}: no hull {h}", def.id))?;
            shapes.push((Shape::ConvexHull(pts), Isometry::IDENTITY));
        }
        let (body, colliders) = {
            let mut p = world.resource_mut::<Physics>();
            let body = p.world.add_body(&BodyDesc {
                kind: BodyKind::Dynamic,
                pos: pose.pos,
                rot: pose.rot,
                mass: Some(c.mass),
                ..Default::default()
            });
            let mut colliders = Vec::new();
            for (shape, iso) in &shapes {
                let mut cd = ColliderDesc::new(shape.clone());
                cd.offset = iso.pos;
                cd.rot = iso.rot;
                cd.friction = 0.8;
                cd.groups = CollisionGroups::new(groups::DEBRIS, groups::ALL);
                cd.contact_event_impulse = Some(c.break_impulse_ns);
                colliders.push(p.world.add_collider(body, &cd));
            }
            (body, colliders)
        };
        let render = if node.triangles.1.is_empty() {
            shapes.clone()
        } else {
            vec![(
                Shape::TriMesh {
                    verts: node.triangles.0.clone(),
                    idx: node.triangles.1.clone(),
                },
                Isometry::IDENTITY,
            )]
        };
        let e = crate::physics::track_in(world, body, BodyKind::Dynamic, render);
        world.entity_mut(e).insert(PropChunk {
            prop: def.id.clone(),
            body,
            colliders,
            break_impulse_ns: c.break_impulse_ns,
            kind: c.kind,
            mass: c.mass,
            placed,
            piece: k,
            object: format!("{}/{}", def.id, c.node),
        });
        if let Some(s) = &def.salvage {
            world.entity_mut(e).insert(SalvageNode {
                table: s.table.clone(),
                charges: s.charges,
                used: 0,
                seed: seed.wrapping_add(k as u64),
                pos: pose.pos,
                reach: 1.5,
            });
        }
        out.push(e);
    }
    Ok(out)
}

/// Breaks the chunks hit harder than their threshold this tick into salvage.
fn break_chunks(
    mut commands: Commands,
    mut p: ResMut<Physics>,
    q: Query<(Entity, &PropChunk)>,
    mut broken: bevy_ecs::message::MessageWriter<ChunkBroken>,
    mut debris: crate::debris::DebrisCtx,
) {
    let store_on = debris.store_on();
    let mut hits: Vec<(Entity, f32)> = Vec::new();
    for ev in &p.events {
        let PhysicsEvent::Contact { a, b, impulse, .. } = ev else {
            continue;
        };
        for (e, c) in q.iter() {
            if *impulse > c.break_impulse_ns
                && (c.colliders.contains(a) || c.colliders.contains(b))
                && !hits.iter().any(|(h, _)| *h == e)
            {
                hits.push((e, *impulse));
            }
        }
    }
    if hits.is_empty() {
        return;
    }
    let rules = crate::damage::DamageRules::builtin();
    let scav = crate::items::ScavengeRules::builtin();
    for (e, impulse) in hits {
        let Ok((_, c)) = q.get(e) else { continue };
        if !p.world.body_exists(c.body) {
            continue;
        }
        let pos = p.world.body_state(c.body).pos;
        p.world.remove_body(c.body);
        commands.entity(e).despawn();
        broken.write(ChunkBroken {
            prop: c.prop.clone(),
            pos,
            impulse,
        });
        // Store mode: one pickup, the store's claim (FATE-136).
        let placement = c.placed.piece(c.piece, fate_meta::DebrisClass::Prop);
        if store_on {
            let Some(object) = crate::debris::claimable(placement, &c.object) else {
                // No store price: nothing (FATE-136).
                debris.unpriced(&c.object);
                continue;
            };
            crate::scavenge::spawn_contents_at(
                &mut p.world,
                &mut commands,
                crate::scavenge::PickupContents::Debris {
                    world: debris.world(c.placed),
                    placement,
                    object,
                    preview: crate::debris::preview(object),
                },
                pos,
                scav,
            );
            continue;
        }
        for (k, (material, grams)) in rules.salvage(c.kind, c.mass).into_iter().enumerate() {
            let at = pos + Quat::from_rotation_y(k as f32 * 1.3) * Vec3::new(0.6, 0.0, 0.0);
            crate::scavenge::spawn_pickup_at(
                &mut p.world,
                &mut commands,
                &material,
                grams,
                at,
                scav,
            );
        }
    }
}

/// Moves each chunk's salvage node with its body: a chunk pushed by a vehicle
/// is scavenged where it lies, not where it spawned.
fn follow_chunks(p: Res<Physics>, mut q: Query<(&PropChunk, &mut SalvageNode)>) {
    for (c, mut n) in &mut q {
        if p.world.body_exists(c.body) {
            n.pos = p.world.body_state(c.body).pos;
        }
    }
}

/// Keeps the message buffer bounded when nothing reads it (as damage does).
fn bound_messages(mut m: ResMut<bevy_ecs::message::Messages<ChunkBroken>>) {
    if m.len() > 4096 {
        m.update();
    }
}

/// Schedules [`break_chunks`] after the physics step. Call after
/// [`crate::physics::install`].
pub fn install(app: &mut App) {
    app.world
        .init_resource::<bevy_ecs::message::Messages<ChunkBroken>>();
    app.world.init_resource::<crate::debris::Unpriced>();
    app.fixed.add_systems(
        (break_chunks, follow_chunks, bound_messages)
            .chain()
            .in_set(crate::physics::PostStep::Props)
            .in_set(FixedUpdate),
    );
}
