//! Deformable terrain in play (FATE-29, spec 06b §8): edits, budgeted
//! colliders and soil clumps, as ECS systems around the physics step.
//!
//! ```text
//! FixedUpdate, before PhysicsStep (terrain_pre):
//!   edits queued for this tick → WorldData::apply → dirty chunks
//!     (a Remove over 0.5 m³ also spawns soil clumps)
//!   residency around the focus
//!   ColliderManager::update → at most 2 swaps, chunks under wheels first
//! PhysicsStep
//! FixedUpdate, after PhysicsStep (terrain_post):
//!   clumps that rested 2 s → removed, and an Add edit queued for next tick
//! ```
//!
//! Remeshing for the screen is the client's job: it reads the world's
//! chunk events (see [`Terrain::keep_events`]) and runs a
//! [`fate_world::mesh_queue::MeshQueue`].
//!
//! **Replays.** Edits from outside the simulation (scripts, players) are
//! logged in [`Terrain::log`] with their tick; the headless runner writes them
//! into the replay as [`TerrainEvent::Edit`], and collider swaps as
//! [`TerrainEvent::ColliderSwap`]. Edits made by the simulation itself (clumps
//! re-voxelising) are not logged: playback regenerates them.

use bevy_ecs::prelude::*;
use fate_core::rng::{self, Rng};
use fate_core::{App, FixedUpdate, PrevTransform, Tick, Transform, Vec3, WorldOrigin, WorldPos};
use fate_sim::{BodyDesc, BodyHandle, BodyKind, ColliderDesc, Isometry, PhysicsWorld, Shape};
use fate_world::colliders::{ColliderManager, Focus, SwapMode, SwapRecord};
use fate_world::tuning::EditTuning;
use fate_world::{
    ChunkCoord, ChunkEvent, Edit, EditOp, Material, MaterialTable, Residency, ResidencyConfig,
    WorldData,
};
use serde::{Deserialize, Serialize};

use crate::physics::{BodyShapes, Physics, SimBody};
use crate::scenarios::uniform;

/// A terrain event in a replay (format version 2).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum TerrainEvent {
    /// An edit from outside the simulation, applied at the start of its tick.
    Edit(Edit),
    /// A collider swap, so a replay of a live session swaps on the same tick.
    ColliderSwap(SwapRecord),
    /// An edit made with less than full tool strength (FATE-133), and its
    /// strength. A new variant, so replays recorded before it still read.
    ToolEdit(Edit, u8),
}

/// A soil clump: a small dynamic box of dug-out material.
#[derive(Clone, Debug)]
pub struct Clump {
    /// Its body.
    pub body: BodyHandle,
    /// The entity that mirrors it for rendering.
    pub entity: Entity,
    /// Radius of the ball of the same volume, m: the Add edit it becomes.
    pub radius: f32,
    /// What it re-voxelises as.
    pub material: Material,
    /// Consecutive ticks at rest.
    pub rest_ticks: u32,
    /// Ticks since it spawned.
    pub age_ticks: u32,
}

/// Counters for tests and reports.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TerrainStats {
    /// Edits applied (external and internal).
    pub edits: u32,
    /// Clumps spawned.
    pub clumps_spawned: u32,
    /// Detached islands dropped (FATE-133).
    pub islands: u32,
    /// Clumps that settled and re-voxelised.
    pub clumps_settled: u32,
    /// Clumps re-voxelised at the lifetime cap without settling.
    pub clumps_expired: u32,
}

/// Where external edits come from.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Default)]
pub enum EditSource {
    /// Scenario scripts and players push to [`Terrain::pending`].
    #[default]
    Live,
    /// A replay feeds [`Terrain::pending`]; scripts must not add edits.
    Replay,
}

/// The terrain resource.
#[derive(Resource)]
pub struct Terrain {
    /// The voxel world.
    pub world: WorldData,
    /// Colliders near dynamic bodies.
    pub colliders: ColliderManager,
    /// Loaded chunks around the first focus body.
    pub residency: Residency,
    /// Live soil clumps.
    pub clumps: Vec<Clump>,
    /// External edits to apply at the start of the next tick, in order.
    pub pending: Vec<Edit>,
    internal: Vec<Edit>,
    /// Bodies of settled clumps, removed at the start of the next tick: their
    /// entities are despawned by a deferred command, and no system may read a
    /// removed body before that command runs.
    dead: Vec<BodyHandle>,
    /// External edits applied so far, with the tick they were applied on.
    pub log: Vec<(u32, Edit)>,
    /// Bodies colliders follow, with whether each is a wheel. The first one
    /// also centres residency.
    pub focus: Vec<(BodyHandle, bool)>,
    /// Where external edits come from.
    pub source: EditSource,
    /// Counters.
    pub stats: TerrainStats,
    /// Keep chunk events for a renderer in [`Terrain::events`]; otherwise
    /// they are dropped every tick.
    pub keep_events: bool,
    /// Chunk events since the renderer last took them.
    pub events: Vec<ChunkEvent>,
    /// What external Remove edits dug out this tick, kg per voxel material
    /// ([`WorldData::mined_yield`]); `scavenge` moves it into the inventory
    /// (FATE-34). Clump re-voxelising never counts.
    pub mined: Vec<(Material, f32)>,
    /// The LOD 0 chunks whose collider swapped this tick (FATE-133): what
    /// reads the ground through colliders, as the Hollow nav grid does,
    /// drops what it built over them.
    pub swapped: Vec<ChunkCoord>,
    /// This tick's chunk events, for what reads the voxels themselves (the
    /// Hollow's navmesh, FATE-126).
    pub changed: Vec<ChunkEvent>,
    /// The events of a [`prime`] since the last tick.
    primed: Vec<ChunkEvent>,
}

impl Terrain {
    /// Bodies of settled clumps, gone at the start of the next tick: until
    /// then they are in the physics world without an entity.
    pub(crate) fn dead(&self) -> &[BodyHandle] {
        &self.dead
    }

    /// A terrain for `world` with the game's residency rings.
    pub fn new(world: WorldData) -> Self {
        Self {
            world,
            colliders: ColliderManager::default(),
            residency: Residency::new(ResidencyConfig::default()),
            clumps: Vec::new(),
            pending: Vec::new(),
            internal: Vec::new(),
            dead: Vec::new(),
            log: Vec::new(),
            focus: Vec::new(),
            source: EditSource::Live,
            stats: TerrainStats::default(),
            keep_events: false,
            events: Vec::new(),
            mined: Vec::new(),
            swapped: Vec::new(),
            changed: Vec::new(),
            primed: Vec::new(),
        }
    }

    /// Replay events for everything logged on `tick`: external edits, then
    /// collider swaps.
    pub fn events_at(&self, tick: u32) -> Vec<TerrainEvent> {
        let mut out: Vec<TerrainEvent> = self
            .log
            .iter()
            .filter(|(t, _)| *t == tick)
            .map(|(_, e)| {
                if e.strength == fate_world::edit::FULL_STRENGTH {
                    TerrainEvent::Edit(*e)
                } else {
                    TerrainEvent::ToolEdit(*e, e.strength)
                }
            })
            .collect();
        out.extend(
            self.colliders
                .log
                .iter()
                .filter(|r| r.tick == tick)
                .map(|r| TerrainEvent::ColliderSwap(*r)),
        );
        out
    }
}

/// The terrain systems that run before the physics step. Systems that queue
/// edits for a tick run `.before(TerrainPre)`.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct TerrainPre;

/// Puts `terrain` into `app` and schedules its systems around the physics
/// step. Call after [`crate::physics::install`].
pub fn install(app: &mut App, terrain: Terrain) {
    app.world.insert_resource(terrain);
    app.world.init_resource::<WorldOrigin>();
    app.world.init_resource::<Held>();
    app.fixed.add_systems(
        (
            terrain_pre
                .in_set(TerrainPre)
                .in_set(crate::physics::PreStep::Terrain),
            terrain_post.in_set(crate::physics::PostStep::Terrain),
        )
            .in_set(FixedUpdate),
    );
}

/// Dynamic bodies held still because no terrain collider is live under them
/// (FATE-139), with the world pose each is held at.
///
/// Colliders exist only around the focus bodies (the collider ring), so a
/// loose body elsewhere (a crate, debris, a salvage pickup, a parked vehicle
/// that LOD does not manage) would fall through the ground. Each tick, before
/// the physics step, a dynamic body with no live collider in its chunk
/// column at or below it is put to sleep at the pose it had when it was
/// first held; if anything wakes it while it is still unsupported, it goes
/// back to that pose. Once a collider is live under it, it is let go. Soil
/// clumps are left out: they re-voxelise at their lifetime cap anyway.
/// Sleeping bodies do not integrate gravity, and the held pose is a world
/// position, so the floating origin moving does not drift it.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct Held {
    /// Held bodies and their world poses.
    pub bodies: std::collections::BTreeMap<BodyHandle, (WorldPos, fate_core::Quat)>,
}

/// See [`Held`]. Runs at the end of `terrain_pre`, once this tick's
/// colliders are in (a step of that system, not a system of its own, so the
/// fixed schedule's order is unchanged).
fn hold_unsupported(
    origin: WorldOrigin,
    terrain: &Terrain,
    physics: &mut Physics,
    held: &mut Held,
    q: &Query<(&SimBody, &BodyShapes)>,
) {
    // The lowest live LOD 0 collider chunk in each column.
    let mut columns: std::collections::BTreeMap<(i64, i64), i64> = Default::default();
    for (c, _) in terrain.colliders.live() {
        if c.lod == 0 {
            let y = columns.entry((c.x, c.z)).or_insert(c.y);
            *y = (*y).min(c.y);
        }
    }
    // Soil clumps are the terrain's own: they re-voxelise at their lifetime
    // cap wherever they are.
    let clumps: std::collections::BTreeSet<BodyHandle> =
        terrain.clumps.iter().map(|c| c.body).collect();
    for (sb, shapes) in q {
        let b = sb.0;
        if shapes.kind != BodyKind::Dynamic || clumps.contains(&b) || !physics.world.body_exists(b)
        {
            continue;
        }
        let mut s = physics.world.body_state(b);
        let at = origin.to_world(s.pos);
        let supported = columns
            .get(&(at.chunk.x, at.chunk.z))
            .is_some_and(|&lowest| lowest <= at.chunk.y);
        if supported {
            if held.bodies.remove(&b).is_some() {
                s.sleeping = false;
                physics.world.set_body_state(b, &s);
            }
            continue;
        }
        let (pos, rot) = *held.bodies.entry(b).or_insert((at, s.rot));
        let pos = origin.to_local(pos);
        if !s.sleeping || s.pos != pos || s.rot != rot {
            s.pos = pos;
            s.rot = rot;
            s.lin_vel = Vec3::ZERO;
            s.ang_vel = Vec3::ZERO;
            s.sleeping = true;
            physics.world.set_body_state(b, &s);
        }
    }
    let world = &physics.world;
    held.bodies.retain(|b, _| world.body_exists(*b));
}

/// Loads residency's synchronous ring around the first focus body (the
/// chunks physics reads, `ResidencyConfig::sync_m`) and builds every
/// collider it needs, with no budget. The rest of the residency set streams
/// in over the next ticks (FATE-124). Scenarios call it once after placing
/// bodies.
pub fn prime(app: &mut App) {
    let origin = *app.world.resource::<WorldOrigin>();
    app.world.resource_scope(|world, mut t: Mut<Terrain>| {
        let mut p = world.resource_mut::<Physics>();
        let focus = focus_list(&t, &p.world);
        if let Some(f) = focus.first() {
            let at = origin.to_world(f.pos);
            let Terrain {
                residency,
                world: w,
                ..
            } = &mut *t;
            // Only the ring physics reads (FATE-124); the rest of the 1 km
            // set loads over the next ticks, nearest first.
            residency.update_sync(w, at);
        }
        let Terrain {
            colliders,
            world: w,
            ..
        } = &mut *t;
        colliders.prime(w, origin.0, &focus, &mut p.world);
        let events = w.drain_events();
        t.primed.extend_from_slice(&events);
        // A renderer watching (a mission resumed far away, FATE-37) meshes
        // what priming loaded.
        if t.keep_events {
            t.events.extend(events);
        }
    });
}

/// How far [`prime_sliced`] has got.
#[derive(Debug, Default)]
pub struct Priming {
    chunks: fate_world::residency::SyncLoad,
    chunks_in: bool,
    colliders: Option<Vec<ChunkCoord>>,
}

/// [`prime`] in slices, for the web client (FATE-65): the same chunks,
/// colliders and bodies in the same order. Call it until it returns true,
/// with no tick or other change to the scene between.
pub fn prime_sliced(app: &mut App, p: &mut Priming, slice: &fate_core::Slice) -> bool {
    if slice.is_whole() {
        prime(app);
        return true;
    }
    let origin = *app.world.resource::<WorldOrigin>();
    let done = app.world.resource_scope(|world, mut t: Mut<Terrain>| {
        let mut physics = world.resource_mut::<Physics>();
        let focus = focus_list(&t, &physics.world);
        let t = &mut *t;
        if !p.chunks_in {
            if let Some(f) = focus.first() {
                let at = origin.to_world(f.pos);
                let sync = &mut p.chunks;
                if !t
                    .residency
                    .update_sync_sliced(&mut t.world, at, sync, slice)
                {
                    return false;
                }
            }
            p.chunks_in = true;
            if slice.over() {
                return false;
            }
        }
        t.colliders.prime_sliced(
            &t.world,
            origin.0,
            &focus,
            &mut physics.world,
            &mut p.colliders,
            slice,
        )
    });
    if done {
        // Nothing is left to do but hand over the events.
        prime(app);
    }
    done
}

/// Feeds replay events for one tick: edits into [`Terrain::pending`] and, if
/// any swaps were recorded, switches colliders to follow the log.
pub fn feed_replay(app: &mut App, all_swaps: &[SwapRecord], tick_events: &[TerrainEvent]) {
    feed_replay_world(&mut app.world, all_swaps, tick_events);
}

/// [`feed_replay`] on a world, for a system that plays a replay back
/// (FATE-64's viewer).
pub fn feed_replay_world(
    world: &mut World,
    all_swaps: &[SwapRecord],
    tick_events: &[TerrainEvent],
) {
    let Some(mut t) = world.get_resource_mut::<Terrain>() else {
        return;
    };
    if t.source != EditSource::Replay {
        t.source = EditSource::Replay;
        if !all_swaps.is_empty() {
            t.colliders.mode = SwapMode::Follow(all_swaps.to_vec());
        }
    }
    for ev in tick_events {
        match ev {
            TerrainEvent::Edit(e) => t.pending.push(*e),
            TerrainEvent::ToolEdit(e, s) => t.pending.push(e.with_strength(*s)),
            TerrainEvent::ColliderSwap(_) => {}
        }
    }
}

fn focus_list(t: &Terrain, physics: &dyn PhysicsWorld) -> Vec<Focus> {
    t.focus
        .iter()
        .filter(|(b, _)| physics.body_exists(*b))
        .map(|(b, wheel)| Focus {
            pos: physics.body_state(*b).pos,
            wheel: *wheel,
        })
        .chain(t.clumps.iter().map(|c| Focus {
            pos: physics.body_state(c.body).pos,
            wheel: false,
        }))
        .collect()
}

/// Kilograms per voxel material yielded by removed volumes (the same sum as
/// [`WorldData::mined_yield`], from volumes already measured).
fn mined_yield(volumes: &std::collections::BTreeMap<Material, f32>) -> Vec<(Material, f32)> {
    let table = MaterialTable::builtin();
    let mut out: std::collections::BTreeMap<Material, f32> = std::collections::BTreeMap::new();
    for (m, v) in volumes {
        let Some(p) = table.get(*m) else { continue };
        for (ym, frac) in &p.yields {
            *out.entry(*ym).or_default() += v * p.density * frac;
        }
    }
    out.into_iter().collect()
}

/// Drops a detached island as debris (FATE-133): soil clumps when it is
/// small (`islands.clump_max_m3`), otherwise a few rigid convex pieces, slabs
/// across its longest axis. Both kinds settle and re-voxelise like clumps.
fn drop_island(
    t: &mut Terrain,
    island: &fate_world::islands::Island,
    origin: WorldOrigin,
    physics: &mut dyn PhysicsWorld,
    commands: &mut Commands,
) {
    let rules = EditTuning::builtin().islands;
    if island.volume <= rules.clump_max_m3 {
        let r = libm::cbrtf(3.0 * island.volume / (4.0 * core::f32::consts::PI));
        let at = Edit::sphere(island.centroid, r, EditOp::Remove, island.material);
        let volumes = std::collections::BTreeMap::from([(island.material, island.volume)]);
        spawn_clumps(t, &at, &volumes, origin, physics, commands);
        return;
    }
    let density = MaterialTable::builtin()
        .get(island.material)
        .map_or(1500.0, |p| p.density);
    let pts: Vec<Vec3> = island
        .samples
        .iter()
        .map(|g| {
            origin.to_local(fate_core::WorldPos::new(
                Default::default(),
                g.as_vec3() * fate_world::VOXEL,
            ))
        })
        .collect();
    let (lo, hi) = pts.iter().fold(
        (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN)),
        |(a, b), p| (a.min(*p), b.max(*p)),
    );
    let span = hi - lo;
    let axis = if span.x >= span.y && span.x >= span.z {
        0
    } else if span.y >= span.z {
        1
    } else {
        2
    };
    let k =
        (libm::ceilf(island.volume / rules.clump_max_m3) as u32).clamp(1, rules.max_pieces.max(1));
    let width = span[axis] / k as f32 + 1e-3;
    let mut slabs: Vec<Vec<Vec3>> = vec![Vec::new(); k as usize];
    for p in &pts {
        let i = (((p[axis] - lo[axis]) / width) as usize).min(k as usize - 1);
        slabs[i].push(*p);
    }
    let cell = fate_world::VOXEL * fate_world::VOXEL * fate_world::VOXEL;
    for slab in slabs.into_iter().filter(|s| s.len() >= 4) {
        let centre = slab.iter().fold(Vec3::ZERO, |a, p| a + *p) / slab.len() as f32;
        let volume = slab.len() as f32 * cell;
        // The hull of the sample centres; its mass is the samples' volume.
        let hull: Vec<Vec3> = slab.iter().map(|p| *p - centre).collect();
        let shape = Shape::ConvexHull(hull);
        let body = physics.add_body(&BodyDesc {
            pos: centre,
            mass: Some(volume * density),
            ..Default::default()
        });
        let mut c = ColliderDesc::new(shape.clone());
        c.friction = 0.9;
        physics.add_collider(body, &c);
        let tr = Transform {
            pos: centre,
            rot: fate_core::Quat::IDENTITY,
        };
        let entity = commands
            .spawn((
                SimBody(body),
                BodyShapes {
                    shapes: vec![(shape, Isometry::IDENTITY)],
                    kind: BodyKind::Dynamic,
                },
                tr,
                PrevTransform(tr),
            ))
            .id();
        t.clumps.push(Clump {
            body,
            entity,
            radius: libm::cbrtf(3.0 * volume / (4.0 * core::f32::consts::PI)),
            material: island.material,
            rest_ticks: 0,
            age_ticks: 0,
        });
        t.stats.clumps_spawned += 1;
    }
}

fn spawn_clumps(
    t: &mut Terrain,
    e: &Edit,
    volumes: &std::collections::BTreeMap<Material, f32>,
    origin: WorldOrigin,
    physics: &mut dyn PhysicsWorld,
    commands: &mut Commands,
) {
    let rules = EditTuning::builtin().clumps;
    let total: f32 = volumes.values().sum();
    if total <= rules.min_removed_m3 {
        return;
    }
    let material = volumes
        .iter()
        .max_by(|a, b| a.1.total_cmp(b.1).then(b.0.cmp(a.0)))
        .map_or(Material::Dirt, |(m, _)| *m);
    let density = MaterialTable::builtin()
        .get(material)
        .map_or(1500.0, |p| p.density);
    // Each clump carries at most `volume_per_clump_m3`; past `max_count`
    // clumps the rest of the soil is scattered (not conserved).
    let n = ((total / rules.volume_per_clump_m3).ceil() as u32).clamp(1, rules.max_count);
    let v = (total / n as f32).min(rules.volume_per_clump_m3);
    // A box of the same volume as a ball of radius r: half-size 0.806 r.
    // Boxes do not roll, so clumps come to rest on slopes.
    let r = libm::cbrtf(3.0 * v / (4.0 * core::f32::consts::PI));
    let half = Vec3::splat(0.806 * r);
    let reach = e.half_extent().x;
    let centre = origin.to_local(e.pos);
    // Seeded by the sequence number `apply` is about to give this edit, so a
    // replayed edit throws the same clumps.
    let seq = t.world.edits.len() as u64;
    let mut rng = rng::stream(
        t.world.seed ^ seq.wrapping_mul(0x9e37_79b9_7f4a_7c15),
        rng::TERRAIN_FX,
    );
    for k in 0..n {
        // Thrown out around the rim: a ring just outside the brush, a little
        // above the edit centre, stacked so clumps do not start overlapping.
        let angle = uniform(rng.next_u64(), 0.0, 2.0 * core::f32::consts::PI);
        let dist = reach + r + uniform(rng.next_u64(), 0.2, 1.0);
        let (sin, cos) = (libm::sinf(angle), libm::cosf(angle));
        let pos = centre + Vec3::new(cos * dist, 0.5 * reach + r + k as f32 * 0.5 * r, sin * dist);
        let body = physics.add_body(&BodyDesc {
            pos,
            mass: Some(v * density * rules.density_scale),
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.friction = 0.9;
        physics.add_collider(body, &c);
        let tr = Transform {
            pos,
            rot: fate_core::Quat::IDENTITY,
        };
        let entity = commands
            .spawn((
                SimBody(body),
                BodyShapes {
                    shapes: vec![(Shape::Cuboid(half), Isometry::IDENTITY)],
                    kind: BodyKind::Dynamic,
                },
                tr,
                PrevTransform(tr),
            ))
            .id();
        t.clumps.push(Clump {
            body,
            entity,
            radius: r,
            material,
            rest_ticks: 0,
            age_ticks: 0,
        });
        t.stats.clumps_spawned += 1;
    }
}

fn terrain_pre(
    tick: Res<Tick>,
    origin: Res<WorldOrigin>,
    mut terrain: ResMut<Terrain>,
    mut physics: ResMut<Physics>,
    mut held: ResMut<Held>,
    bodies: Query<(&SimBody, &BodyShapes)>,
    mut commands: Commands,
) {
    let t = &mut *terrain;
    let origin = *origin;
    let world = &mut physics.world;
    let span = fate_core::prof::span("terrain edits");
    for b in std::mem::take(&mut t.dead) {
        world.remove_body(b);
    }
    // Anything no scavenge system took last tick.
    t.mined.clear();
    // Clump edits from last tick first, then external edits in order.
    let internal = std::mem::take(&mut t.internal);
    let external = std::mem::take(&mut t.pending);
    for (e, logged) in internal
        .iter()
        .map(|e| (e, false))
        .chain(external.iter().map(|e| (e, true)))
    {
        if e.op == EditOp::Remove {
            let volumes = t.world.removed_volumes(e);
            if logged {
                t.mined.extend(mined_yield(&volumes));
            }
            spawn_clumps(t, e, &volumes, origin, world, &mut commands);
        }
        t.world.apply(e);
        t.stats.edits += 1;
        // Ground this Remove cut loose drops (FATE-133): its removal is the
        // simulation's own edit, so a replay finds and drops it again.
        if e.op == EditOp::Remove {
            for island in t.world.detached_islands(e) {
                for ie in &island.edits {
                    t.world.apply(ie);
                }
                drop_island(t, &island, origin, world, &mut commands);
                t.stats.islands += 1;
            }
        }
        if logged {
            t.log
                .push((tick.0, *t.world.edits.last().expect("just applied")));
        }
    }
    drop(span);
    let span = fate_core::prof::span("terrain residency");
    let focus = focus_list(t, world);
    if let Some(f) = focus.first() {
        let at = origin.to_world(f.pos);
        t.residency.update(&mut t.world, at);
    }
    drop(span);
    let span = fate_core::prof::span("terrain colliders");
    let swapped = t
        .colliders
        .update(tick.0, &t.world, origin.0, &focus, world);
    if !swapped.is_empty() {
        wake_on(&swapped, origin, t, world);
    }
    t.swapped.clear();
    t.swapped.extend_from_slice(&swapped);
    let ev = t.world.drain_events();
    t.changed.clear();
    t.changed.append(&mut t.primed);
    t.changed.extend_from_slice(&ev);
    if t.keep_events {
        t.events.extend(ev);
    }
    drop(span);
    let _span = fate_core::prof::span("terrain hold");
    hold_unsupported(origin, t, &mut physics, &mut held, &bodies);
}

/// Wakes the focus bodies and clumps standing on chunks that just swapped,
/// so a body asleep over a fresh hole falls into it.
fn wake_on(
    chunks: &[ChunkCoord],
    origin: WorldOrigin,
    t: &Terrain,
    physics: &mut dyn PhysicsWorld,
) {
    let bodies = t
        .focus
        .iter()
        .map(|f| f.0)
        .chain(t.clumps.iter().map(|c| c.body));
    for b in bodies {
        if !physics.body_exists(b) {
            continue;
        }
        let mut s = physics.body_state(b);
        if !s.sleeping {
            continue;
        }
        let at = origin.to_world(s.pos);
        let near = chunks.iter().any(|c| {
            let d = c.xyz() - at.chunk;
            d.x.abs() <= 1 && d.y.abs() <= 1 && d.z.abs() <= 1
        });
        if near {
            s.sleeping = false;
            physics.set_body_state(b, &s);
        }
    }
}

fn terrain_post(
    origin: Res<WorldOrigin>,
    mut terrain: ResMut<Terrain>,
    mut physics: ResMut<Physics>,
    mut commands: Commands,
) {
    let rules = EditTuning::builtin().clumps;
    let rest_ticks = (rules.rest_s * fate_core::TICK_HZ as f32) as u32;
    let max_ticks = (rules.max_life_s * fate_core::TICK_HZ as f32) as u32;
    let t = &mut *terrain;
    let world = &mut physics.world;
    let mut keep = Vec::with_capacity(t.clumps.len());
    let over = t.clumps.len().saturating_sub(rules.max_live as usize);
    for (i, mut c) in std::mem::take(&mut t.clumps).into_iter().enumerate() {
        let s = world.body_state(c.body);
        c.age_ticks += 1;
        if i < over {
            // Over the live cap: the oldest settle where they are.
            c.age_ticks = max_ticks;
        }
        let resting = s.lin_vel.length_squared() < rules.rest_speed * rules.rest_speed
            && s.ang_vel.length_squared() < rules.rest_spin * rules.rest_spin;
        c.rest_ticks = if resting || s.sleeping {
            c.rest_ticks + 1
        } else {
            0
        };
        if c.rest_ticks >= rest_ticks || c.age_ticks >= max_ticks {
            if c.rest_ticks >= rest_ticks {
                t.stats.clumps_settled += 1;
            } else {
                t.stats.clumps_expired += 1;
            }
            t.dead.push(c.body);
            commands.entity(c.entity).despawn();
            t.internal.push(Edit::sphere(
                origin.to_world(s.pos),
                c.radius,
                EditOp::Add,
                c.material,
            ));
        } else {
            keep.push(c);
        }
    }
    t.clumps = keep;
}

/// Attaches the player's world store (FATE-47, FATE-52): opens world `id`
/// or, with none, creates the player's world with the terrain's seed, then
/// makes the terrain persist from now on. The solo map is the player's
/// world ([`fate_world::persist::WorldKind::PlayerWorld`]); call it before
/// play. Returns the world id, which the save keeps.
pub fn attach_world_store(
    app: &mut App,
    store: &mut dyn fate_world::persist::WorldStore,
    id: Option<&fate_world::persist::WorldId>,
) -> Result<fate_world::persist::WorldId, fate_world::persist::OpenError> {
    use fate_world::persist::{GEN_VERSION, SavedWorld, WorldKind};
    let (seed, profile) = {
        let w = &app.world.resource::<Terrain>().world;
        (w.seed, w.source().profile())
    };
    // A world keeps the terrain it was made with (FATE-128): one saved with
    // another profile is not this scene's ground, so it gets a new world.
    let id = match id {
        Some(id) if store.world(id)?.is_some_and(|m| m.profile == profile) => id.clone(),
        _ => store.create_world(seed, GEN_VERSION, WorldKind::PlayerWorld, profile)?,
    };
    let saved = SavedWorld::open(store, &id)?;
    // The store's time, for timed world rules (FATE-128: loot caches
    // refill by it). A local store has none.
    crate::world_caches::read_store_clock(&mut app.world, store);
    let rebuilt = {
        let mut t = app.world.resource_mut::<Terrain>();
        let attached = t.world.attach_save(saved);
        // Another generator version has other layers (FATE-133: version 1
        // loads no deeper for caves).
        if attached.new_ground {
            t.residency.forget_layers();
        }
        attached.chunks
    };
    if !rebuilt.is_empty() {
        prime(app);
    }
    Ok(id)
}

/// Advances the player's world save by `dt` seconds (flush and compact
/// when due, `data/world_saves.ron`). Nothing without an attached store.
pub fn save_world(
    app: &mut App,
    dt: f32,
    store: &mut dyn fate_world::persist::WorldStore,
) -> Result<(), fate_world::persist::StoreError> {
    let rules = fate_world::persist::SaveRules::builtin();
    match app.world.get_resource_mut::<Terrain>() {
        Some(mut t) => t.world.tick_save(dt, store, rules),
        None => Ok(()),
    }
}

/// Flushes the player's world save now (autosave, quit).
pub fn save_world_now(
    app: &mut App,
    store: &mut dyn fate_world::persist::WorldStore,
) -> Result<(), fate_world::persist::StoreError> {
    let rules = fate_world::persist::SaveRules::builtin();
    // Read the store's time again, so the ticks in between never drift far
    // from it (FATE-128).
    crate::world_caches::read_store_clock(&mut app.world, store);
    match app.world.get_resource_mut::<Terrain>() {
        Some(mut t) => t.world.save_now(store, rules),
        None => Ok(()),
    }
}

/// An explosion at `pos` (floating-origin local) of `energy_kj` (FATE-133):
/// carves a crater, or a closed cavity when the blast is buried deeper than
/// the crater radius ([`fate_world::edit::crater`]), and plays the explosion
/// effect.
///
/// The edits are made by the simulation, so they are applied at the start
/// of the next tick like settled clumps and a replay makes them again; the
/// soil they remove is thrown out as clumps (`data/terrain_edits.ron`
/// `clumps`). Returns the crater, or `None` in a scene without terrain.
pub fn blast(world: &mut World, pos: Vec3, energy_kj: f32) -> Option<fate_world::edit::Crater> {
    let origin = *world.resource::<WorldOrigin>();
    let at = origin.to_world(pos);
    let crater = {
        let mut t = world.get_resource_mut::<Terrain>()?;
        // Depth below the surface: the stored field only holds distances
        // within a metre of it, so step up in half-voxels to the first air
        // (or until deeper than any crater cares about).
        let max_depth = {
            let c = EditTuning::builtin().craters;
            c.cavity_depth_ratio * c.max_radius_m + 1.0
        };
        let mut depth = 0.0f32;
        let d0 = t.world.sample_exact(at).0;
        if d0 < 0.0 {
            depth = -d0;
            let mut up = 0.0f32;
            while depth < max_depth {
                up += fate_world::VOXEL * 0.5;
                let probe = fate_core::WorldPos::new(at.chunk, at.local + Vec3::new(0.0, up, 0.0));
                let d = t.world.sample_exact(probe).0;
                if d >= 0.0 || d == f32::MAX {
                    break;
                }
                depth = up - d;
            }
        }
        let c = fate_world::edit::crater(at, energy_kj, depth);
        t.internal.extend(c.edits.iter().copied());
        c
    };
    let tick = world.resource::<Tick>().0;
    let max = EditTuning::builtin().craters.max_radius_m;
    fate_core::presentation::send(
        world,
        fate_core::vfx::VfxEvent {
            kind: fate_core::vfx::VfxKind::Explosion,
            pos,
            normal: Vec3::Y,
            intensity: (crater.radius / max).clamp(0.0, 1.0),
            attach: None,
            tick,
        },
    );
    Some(crater)
}
