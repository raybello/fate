//! Skitters on the navmesh (FATE-126), behind [`super::NavDef::navmesh`]:
//! tiles stream around the players they chase, and one
//! [`Crowd`](fate_world::nav::Crowd) walks them all.
//!
//! The brain still decides what a drone wants. This turns it into a path or
//! a velocity for the crowd and reads back where the crowd put the drone. A
//! drone with no mesh under it (past the streamed tiles, on ground too steep,
//! or before its tile is built) moves straight, as without the navmesh, until
//! it is back on it.

use std::collections::BTreeSet;
use std::sync::Arc;

use bevy_ecs::prelude::{Entity, Query};
use fate_core::math::I64Vec3;
use fate_core::{CHUNK_SIZE, Vec3, WorldOrigin, WorldPos};
use fate_sim::{Isometry, PhysicsWorld};
use fate_world::nav::{
    self, AgentParams, Crowd, Goal, NavTile, NavTiles, Obstacle, TileCoord, TileInput,
};
use fate_world::voxel::quantise;
use fate_world::{ChunkEvent, VOXEL};

use super::{Drone, KindDef, ground_y};
use crate::physics::BodyShapes;
use crate::structure::{Door, Structure, corners};
use crate::terrain::Terrain;

/// How far off the mesh a drone may stand and still be put on it, m.
const ON_MESH: Vec3 = Vec3::new(0.3, 2.0, 0.3);
/// How close to the mesh a walker's goal must be, m.
const GOAL: Vec3 = Vec3::new(4.0, 6.0, 4.0);
/// The same for its home, which it must reach.
const HOME: Vec3 = Vec3::new(1.0, 4.0, 1.0);

/// Every structure and its fixed hulls.
pub type Structures<'w, 's> = Query<'w, 's, (Entity, &'static Structure, &'static BodyShapes)>;
/// Every door and its own hulls.
pub type Doors<'w, 's> = Query<'w, 's, (&'static Door, &'static BodyShapes)>;

/// The navmesh and the Skitters on it.
#[derive(Debug)]
pub struct Swarm {
    /// The navmesh.
    pub tiles: NavTiles,
    /// The walkers, by drone id.
    pub crowd: Crowd,
    origin: WorldOrigin,
    /// Tiles built from colliders, in scenes with no voxel terrain.
    cast: BTreeSet<TileCoord>,
    /// The drones that asked to walk this tick.
    asked: BTreeSet<u32>,
    /// The last goal looked up this tick and whether it is near the mesh: a
    /// pack mostly shares one.
    goal: Option<(Vec3, bool)>,
}

impl Default for Swarm {
    fn default() -> Self {
        let cfg = *nav::config();
        Self {
            tiles: NavTiles::new(cfg),
            crowd: Crowd::new(cfg.crowd),
            origin: WorldOrigin::default(),
            cast: BTreeSet::new(),
            asked: BTreeSet::new(),
            goal: None,
        }
    }
}

impl Swarm {
    /// Notes this tick's changed chunks.
    pub fn changed(&mut self, events: &[ChunkEvent]) {
        self.tiles.changed(events);
    }

    /// Follows the structures that went up or came down since the last tick,
    /// and their doors. A door is a way through only while it is fully open.
    pub fn structures<W: PhysicsWorld + ?Sized>(
        &mut self,
        world: &W,
        all: &Structures,
        doors: &Doors,
    ) {
        let gone: Vec<u64> = self
            .tiles
            .placed()
            .filter(|id| Entity::try_from_bits(*id).is_none_or(|e| !all.contains(e)))
            .collect();
        for id in gone {
            self.tiles.lift(id);
        }
        for (e, s, shapes) in all {
            if !self.tiles.has(e.to_bits()) {
                let at = world.body_state(s.body);
                let hull = |(shape, iso): &(_, Isometry)| {
                    let mut p = corners(shape, iso);
                    p.iter_mut().for_each(|p| *p = at.rot * *p);
                    p
                };
                let shut = |d: &Door, shapes: &BodyShapes| {
                    // Every hull of a door leaf in one: it is one slab.
                    let own = shapes.shapes.iter().flat_map(|(s, i)| corners(s, i));
                    own.map(|p| at.rot * (d.hinge.pos + d.hinge.rot * p))
                        .collect()
                };
                self.tiles.place(
                    e.to_bits(),
                    Obstacle {
                        at: self.origin.to_world(at.pos),
                        solids: shapes.shapes.iter().map(hull).collect(),
                        doors: s
                            .doors
                            .iter()
                            .filter_map(|&d| Some((d, doors.get(d).ok()?)))
                            .map(|(e, (d, b))| (e.to_bits(), shut(d, b)))
                            .collect(),
                    },
                );
            }
            for &d in &s.doors {
                if let Ok((door, _)) = doors.get(d) {
                    self.tiles.set_door(d.to_bits(), door.open >= 1.0);
                }
            }
        }
    }

    /// Follows the floating origin. Returns what to add to sim positions if
    /// it moved while anyone was walking.
    pub fn recentre(&mut self, origin: WorldOrigin) -> Option<Vec3> {
        if self.origin == origin {
            return None;
        }
        let off = origin.to_local(WorldPos::new(self.origin.0.as_i64vec3(), Vec3::ZERO));
        let used = self.tiles.mesh.tiles().next().is_some();
        self.origin = origin;
        self.tiles.mesh.set_origin(origin.0.as_i64vec3());
        self.crowd.shift(off);
        used.then_some(off)
    }

    /// Streams tiles around the `players` within `reach` of a walker.
    pub fn stream<W: PhysicsWorld + ?Sized>(
        &mut self,
        terrain: Option<&Terrain>,
        world: &W,
        players: &[Vec3],
        walkers: &[Vec3],
        reach: f32,
    ) {
        let focus: Vec<Vec3> = players
            .iter()
            .filter(|p| {
                walkers
                    .iter()
                    .any(|w| (*w - **p).length_squared() <= reach * reach)
            })
            .copied()
            .collect();
        if focus.is_empty() {
            return;
        }
        match terrain {
            Some(t) => {
                let at: Vec<WorldPos> = focus.iter().map(|p| self.origin.to_world(*p)).collect();
                self.tiles.tick(&t.world, &at);
            }
            None => self.cast_one(world, &focus),
        }
    }

    /// Scenes with no voxel terrain: builds the nearest missing tile from
    /// rays onto the ground colliders, which never change.
    fn cast_one<W: PhysicsWorld + ?Sized>(&mut self, world: &W, focus: &[Vec3]) {
        let r = nav::config().stream.radius_m / CHUNK_SIZE;
        let k = libm::ceilf(r) as i64;
        let mut best: Option<(i64, TileCoord, f32)> = None;
        for p in focus {
            let c = self.origin.to_world(*p).chunk;
            for (dz, dx) in (-k..=k).flat_map(|z| (-k..=k).map(move |x| (z, x))) {
                let t = TileCoord::new(c.x + dx, c.z + dz);
                let d = dx * dx + dz * dz;
                if d as f32 <= r * r
                    && !self.cast.contains(&t)
                    && best.is_none_or(|b| (d, t) < (b.0, b.1))
                {
                    best = Some((d, t, p.y));
                }
            }
        }
        if let Some((_, c, y)) = best {
            self.cast.insert(c);
            if let Some(t) = cast_tile(world, self.origin, c, y) {
                self.tiles.mesh.insert(Arc::new(t));
            }
        }
    }

    /// Notes what a Skitter wants: to walk to `path`, or else to move at
    /// `vel`. One going `home` to a place off the mesh, or not on the mesh
    /// itself, leaves the crowd.
    pub fn want(
        &mut self,
        d: &Drone,
        def: &KindDef,
        vel: Vec3,
        path: Option<Vec3>,
        home: bool,
        disabled: bool,
    ) {
        let mesh = &self.tiles.mesh;
        let near = |p: Vec3, reach: Vec3| mesh.nearest(p, reach);
        if home && path.is_some_and(|p| near(p, HOME).is_none()) {
            return;
        }
        let params = AgentParams {
            radius_m: def.radius_m,
            // A disabled one brakes and stays.
            speed_mps: if disabled { 0.0 } else { def.speed_mps },
            accel_mps2: def.accel_mps2,
        };
        let feet = d.pos - Vec3::Y * def.radius_m;
        if self.crowd.get(d.id).is_none()
            && !(near(feet, ON_MESH).is_some() && self.crowd.add(mesh, d.id, feet, params))
        {
            return;
        }
        let Some(a) = self.crowd.get_mut(d.id) else {
            return;
        };
        if !self.asked.insert(d.id) {
            return;
        }
        a.params = params;
        let last = &mut self.goal;
        let path = path.filter(|p| match *last {
            Some((at, ok)) if at == *p => ok,
            _ => {
                let ok = near(*p, GOAL).is_some();
                *last = Some((*p, ok));
                ok
            }
        });
        a.goal = match path {
            Some(p) => Goal::Go(p),
            None if vel == Vec3::ZERO => Goal::Stay,
            None => Goal::Drift(vel),
        };
    }

    /// Moves everyone who asked by one tick; the rest leave the crowd.
    pub fn step(&mut self, dt: f32) {
        self.goal = None;
        let asked = std::mem::take(&mut self.asked);
        let gone: Vec<u32> = self
            .crowd
            .agents()
            .map(|(id, _)| id)
            .filter(|id| !asked.contains(id))
            .collect();
        for id in gone {
            self.crowd.remove(id);
        }
        for id in self.crowd.update(&self.tiles.mesh, dt) {
            self.crowd.remove(id);
        }
    }

    /// Where the crowd put a drone (its centre) and its velocity; `None` if
    /// it is not walking the mesh.
    pub fn walked(&self, d: &Drone, def: &KindDef, dt: f32) -> Option<(Vec3, Vec3)> {
        let a = self.crowd.get(d.id)?;
        let to = a.at.pos + Vec3::Y * def.radius_m - d.pos;
        // Ground dug from under it can move an agent metres at once: the
        // drone catches up at twice its speed.
        let flat = Vec3::new(to.x, 0.0, to.z).clamp_length_max(2.0 * def.speed_mps * dt);
        Some((d.pos + flat + Vec3::Y * to.y, a.vel))
    }
}

/// Tile `c` from rays down onto the ground colliders around height `y`.
fn cast_tile<W: PhysicsWorld + ?Sized>(
    world: &W,
    origin: WorldOrigin,
    c: TileCoord,
    y: f32,
) -> Option<NavTile> {
    let cfg = nav::config();
    let b = cfg.border() as i64;
    let n = (CHUNK_SIZE / VOXEL) as i64;
    let side = n + 1 + 2 * b;
    let corner = origin.to_local(WorldPos::new(I64Vec3::new(c.x, 0, c.z), Vec3::ZERO));
    let up = origin.to_local(WorldPos::new(I64Vec3::ZERO, Vec3::ZERO)).y;
    let mut ground = Vec::with_capacity((side * side) as usize);
    for z in 0..side {
        for x in 0..side {
            let off = Vec3::new((x - b) as f32, 0.0, (z - b) as f32) * VOXEL;
            let p = Vec3::new(corner.x, y, corner.z) + off;
            // Heights from the world's zero.
            ground.push(ground_y(world, p).map(|g| g - up));
        }
    }
    let all = || ground.iter().flatten().copied();
    let lo = all().reduce(f32::min)?;
    let hi = all().reduce(f32::max)?;
    let layer = |h: f32| libm::floorf(h / CHUNK_SIZE) as i64;
    let i = TileInput::from_fn(c, layer(lo - 2.0)..=layer(hi + 4.0), cfg, |x, y, z| {
        let k = (z - c.z * n + b) * side + (x - c.x * n + b);
        ground[k as usize].map_or(i8::MAX, |g| quantise(y as f32 - g / VOXEL))
    });
    Some(nav::build_tile(&i, cfg))
}
