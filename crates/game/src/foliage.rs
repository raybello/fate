//! The open world's foliage in the simulation (FATE-128): trees and rocks
//! near the focus bodies get static colliders, and digging removes the
//! plants it reaches. Placement is `fate_world::foliage`, a pure function of
//! the seed and the cell, and removal follows the edit log, so the server
//! and every client agree. Bushes have no collider; grass is the client's.
//!
//! Only open-world scenes install it (`world.sandbox`, `test.roads.drive`):
//! mission worlds have no foliage.

use std::collections::BTreeMap;
use std::sync::Arc;

use bevy_ecs::prelude::*;
use fate_core::{App, Quat, Vec3, WorldOrigin};
use fate_sim::{BodyDesc, BodyHandle, BodyKind, ColliderDesc, PhysicsWorld, Shape};
use fate_world::foliage::{
    FoliageCell, FoliageCollider, FoliageInstance, FoliageParams, cell_of, scatter_cell,
};

use fate_world::worldgen::Generator;

use crate::physics::Physics;
use crate::terrain::Terrain;

/// Colliders exist for foliage within this of a focus body, m (the terrain
/// collider radius and its margin).
pub const FOLIAGE_COLLIDE_M: f32 = 56.0;

/// One cell's foliage in the simulation.
#[derive(Clone, Debug, Default)]
pub struct FoliageCellState {
    /// Its instances, as placed.
    pub instances: Vec<FoliageInstance>,
    /// Whether each is still standing (false once a dig reached it).
    pub alive: Vec<bool>,
    /// Each one's static body, while the cell is near a focus body.
    pub bodies: Vec<Option<BodyHandle>>,
}

/// The open world's foliage.
#[derive(Resource)]
pub struct Foliage {
    /// The world's generator.
    pub generator: Arc<Generator>,
    /// The cells with colliders, by cell.
    pub cells: BTreeMap<FoliageCell, FoliageCellState>,
    /// Instances removed by digging, by cell and index: kept when a cell
    /// leaves, so it comes back without them.
    pub removed: BTreeMap<FoliageCell, Vec<u32>>,
    /// Edits already looked at.
    pub edits_seen: usize,
    /// Cells scattered so far (a pure function of the seed and the cell, so
    /// keeping them changes nothing but the cost).
    scattered: BTreeMap<FoliageCell, Arc<Vec<FoliageInstance>>>,
}

/// Most scattered cells kept.
const SCATTER_CACHE: usize = 4096;

impl Foliage {
    /// The foliage of `generator`'s world.
    pub fn new(generator: Generator) -> Self {
        Self {
            generator: Arc::new(generator),
            cells: BTreeMap::new(),
            removed: BTreeMap::new(),
            edits_seen: 0,
            scattered: BTreeMap::new(),
        }
    }

    /// Cell `cell`'s instances, from the cache or scattered now.
    pub fn instances(&mut self, cell: FoliageCell) -> Arc<Vec<FoliageInstance>> {
        if let Some(v) = self.scattered.get(&cell) {
            return v.clone();
        }
        if self.scattered.len() >= SCATTER_CACHE {
            self.scattered.clear();
        }
        let v = Arc::new(scatter_cell(
            &self.generator,
            FoliageParams::builtin(),
            cell,
        ));
        self.scattered.insert(cell, v.clone());
        v
    }

    /// Whether instance `i` of `cell` was dug away.
    pub fn is_removed(&self, cell: FoliageCell, i: usize) -> bool {
        self.removed
            .get(&cell)
            .is_some_and(|r| r.contains(&(i as u32)))
    }
}

/// Adds the foliage of `generator`'s world to the scene.
pub fn install(app: &mut App, generator: Generator) {
    // The roadside layout (FATE-128) is made once per world; make it now,
    // while the scene loads, rather than in the first tick.
    let _ = fate_world::roadside::layout(&generator);
    app.world.insert_resource(Foliage::new(generator));
    // After every post-step stage, before the origin shift and anything
    // else in the fixed post-update (FATE-140: no ambiguous systems).
    app.fixed.add_systems(
        foliage_step
            .in_set(fate_core::FixedUpdate)
            .after(crate::physics::PostStep::Observe),
    );
}

fn collider_shape(c: FoliageCollider, scale: f32) -> (Shape, Vec3) {
    match c {
        FoliageCollider::Trunk { radius_m, height_m } => {
            let r = radius_m * scale;
            let half_h = (height_m * scale * 0.5 - r).max(0.05);
            (
                Shape::Capsule { half_h, r },
                Vec3::Y * (height_m * scale * 0.5),
            )
        }
        FoliageCollider::Box { half_m, centre_m } => (
            Shape::Cuboid(Vec3::new(half_m.0, half_m.1, half_m.2) * scale),
            Vec3::Y * (centre_m * scale),
        ),
        FoliageCollider::Ball { radius_m, centre_m } => {
            (Shape::Ball(radius_m * scale), Vec3::Y * (centre_m * scale))
        }
    }
}

/// Applies new edits, then keeps colliders on the foliage near the focus
/// bodies: cells coming near get theirs, cells moving away lose them.
/// The step as an exclusive system: less scheduling machinery in the wasm
/// build than a system with four parameters (FATE-128, wasm size).
fn foliage_step(world: &mut World) {
    world.resource_scope(|world, mut foliage: Mut<Foliage>| {
        world.resource_scope(|world, mut physics: Mut<Physics>| {
            let origin = *world.resource::<WorldOrigin>();
            let terrain = world.resource::<Terrain>();
            step(&mut foliage, terrain, &mut physics, &origin);
        });
    });
}

fn step(foliage: &mut Foliage, terrain: &Terrain, physics: &mut Physics, origin: &WorldOrigin) {
    let params = FoliageParams::builtin();
    // New edits: remove what they reach, in the cells near them.
    let edits = &terrain.world.edits;
    for e in &edits[foliage.edits_seen.min(edits.len())..] {
        let at = e.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + e.pos.local;
        let ext = e.half_extent() + Vec3::splat(params.root_m + 0.5);
        let (a, b) = (
            cell_of(params, at.x - ext.x, at.z - ext.z),
            cell_of(params, at.x + ext.x, at.z + ext.z),
        );
        for cz in a.1..=b.1 {
            for cx in a.0..=b.0 {
                let cell = (cx, cz);
                let instances = foliage.instances(cell);
                for (i, f) in instances.iter().enumerate() {
                    if f.removed_by(e, params.root_m) && !foliage.is_removed(cell, i) {
                        foliage.removed.entry(cell).or_default().push(i as u32);
                        if let Some(c) = foliage.cells.get_mut(&cell) {
                            c.alive[i] = false;
                            if let Some(b) = c.bodies[i].take() {
                                physics.world.remove_body(b);
                            }
                        }
                    }
                }
            }
        }
    }
    foliage.edits_seen = edits.len();
    // The cells near any focus body.
    let mut want: Vec<FoliageCell> = Vec::new();
    for (body, _) in &terrain.focus {
        if !physics.world.body_exists(*body) {
            continue;
        }
        let p = origin.to_world(physics.world.body_state(*body).pos);
        let at = p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local;
        let r = FOLIAGE_COLLIDE_M;
        let (a, b) = (
            cell_of(params, at.x - r, at.z - r),
            cell_of(params, at.x + r, at.z + r),
        );
        for cz in a.1..=b.1 {
            for cx in a.0..=b.0 {
                want.push((cx, cz));
            }
        }
    }
    want.sort_unstable();
    want.dedup();
    // Cells no longer near lose their colliders.
    let gone: Vec<FoliageCell> = foliage
        .cells
        .keys()
        .filter(|c| want.binary_search(c).is_err())
        .copied()
        .collect();
    for cell in gone {
        if let Some(c) = foliage.cells.remove(&cell) {
            for b in c.bodies.into_iter().flatten() {
                physics.world.remove_body(b);
            }
        }
    }
    // New cells get theirs.
    for cell in want {
        if foliage.cells.contains_key(&cell) {
            continue;
        }
        let instances = foliage.instances(cell).to_vec();
        let alive: Vec<bool> = (0..instances.len())
            .map(|i| !foliage.is_removed(cell, i))
            .collect();
        let mut bodies = Vec::with_capacity(instances.len());
        for (f, &live) in instances.iter().zip(&alive) {
            let collider = params.species[f.species as usize].collider;
            let (Some(c), true) = (collider, live) else {
                bodies.push(None);
                continue;
            };
            let (shape, offset) = collider_shape(c, f.scale);
            let rot = Quat::from_xyzw(0.0, libm::sinf(f.yaw * 0.5), 0.0, libm::cosf(f.yaw * 0.5));
            let body = physics.world.add_body(&BodyDesc {
                kind: BodyKind::Fixed,
                pos: origin.to_local(f.pos),
                rot,
                ..Default::default()
            });
            let mut desc = ColliderDesc::new(shape);
            desc.offset = offset;
            desc.friction = 0.8;
            physics.world.add_collider(body, &desc);
            bodies.push(Some(body));
        }
        foliage.cells.insert(
            cell,
            FoliageCellState {
                instances,
                alive,
                bodies,
            },
        );
    }
}
