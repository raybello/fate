//! Keeps the navmesh around the players current while the terrain is dug.
//!
//! A tile is built in three steps. On tick `T` its samples are copied (on
//! the sim's thread, about 0.1 ms) and the build starts on the job pool. On
//! tick `T + latency_ticks` it joins the mesh, never earlier and never
//! later, so the mesh on any tick is the same however fast the workers are.
//! An edit that lands meanwhile queues the tile again.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::{Arc, Mutex};

use fate_core::{CHUNK_SIZE, JobHandle, JobPool, WorldPos};
use serde::Deserialize;

use super::{NavConfig, NavMesh, NavTile, Obstacle, TileCoord, TileInput, build_tile};
use crate::{ChunkEvent, WorldData};

/// How tiles stream, from `data/nav.ron`.
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StreamConfig {
    /// Tiles whose centre is this close to a focus are kept, m.
    pub radius_m: f32,
    /// Dropped this much farther out, m.
    pub margin_m: f32,
    /// Builds started per tick.
    pub per_tick: u32,
    /// Ticks from starting a build to using it.
    pub latency_ticks: u32,
}

struct Job {
    coord: TileCoord,
    due: u32,
    /// The samples, until someone starts on them.
    input: Arc<Mutex<Option<TileInput>>>,
    tile: JobHandle<Option<NavTile>>,
}

impl Job {
    /// The tile. If no worker has started on it (the pool is busy streaming
    /// terrain, say), builds it here rather than wait for the queue.
    fn finish(self, cfg: &NavConfig) -> Option<NavTile> {
        let left = self.input.lock().ok().and_then(|mut i| i.take());
        match left {
            Some(i) => Some(build_tile(&i, cfg)),
            None => self.tile.join(),
        }
    }
}

/// The navmesh and the tiles on their way into it.
pub struct NavTiles {
    /// The mesh to query.
    pub mesh: NavMesh,
    cfg: NavConfig,
    /// Ticks so far.
    now: u32,
    /// The focuses' tiles when `wanted` was made.
    around: Vec<TileCoord>,
    /// Tiles to keep, with their squared distance to a focus, in tiles.
    wanted: BTreeMap<TileCoord, i64>,
    /// Wanted tiles to build or check.
    todo: BTreeSet<TileCoord>,
    /// The samples each tile was last built from, hashed; 0 for a column
    /// with no loaded ground.
    built: BTreeMap<TileCoord, u64>,
    /// The generated layers of the chunk columns the wanted tiles read. Only
    /// where to start looking for loaded chunks, so an old answer is safe.
    layers: BTreeMap<TileCoord, (i64, i64)>,
    /// The structures standing in the world, by the owner's ids.
    obstacles: BTreeMap<u64, Obstacle>,
    /// In due order. In a mutex only so this is `Sync` (part of an ECS
    /// resource); reached through `get_mut`, never locked.
    jobs: Mutex<VecDeque<Job>>,
}

impl std::fmt::Debug for NavTiles {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("NavTiles")
            .field("tiles", &self.mesh.tiles().count())
            .field("todo", &self.todo.len())
            .finish()
    }
}

impl NavTiles {
    /// No tiles yet, built with `cfg`.
    pub fn new(cfg: NavConfig) -> Self {
        Self {
            mesh: NavMesh::new(),
            cfg,
            now: 0,
            around: Vec::new(),
            wanted: BTreeMap::new(),
            todo: BTreeSet::new(),
            built: BTreeMap::new(),
            layers: BTreeMap::new(),
            obstacles: BTreeMap::new(),
            jobs: Mutex::new(VecDeque::new()),
        }
    }

    /// Queues the tiles that read a chunk that loaded, changed or left.
    pub fn changed(&mut self, events: &[ChunkEvent]) {
        for e in events {
            let (ChunkEvent::Loaded(c) | ChunkEvent::Dirty(c) | ChunkEvent::Evicted(c)) = e;
            if c.lod != 0 {
                continue;
            }
            for z in -1..=1 {
                for x in -1..=1 {
                    let t = TileCoord::new(c.x + x, c.z + z);
                    if self.wanted.contains_key(&t) {
                        self.todo.insert(t);
                    }
                }
            }
        }
    }

    /// Puts structure `id` into the world, or replaces it: the tiles it
    /// touches are built again, as after a dig. Its doors start open.
    pub fn place(&mut self, id: u64, o: Obstacle) {
        self.lift(id);
        self.touch(&o);
        self.obstacles.insert(id, o);
    }

    /// Takes structure `id` away again. False if it was not there.
    pub fn lift(&mut self, id: u64) -> bool {
        let Some(o) = self.obstacles.remove(&id) else {
            return false;
        };
        for (door, _) in &o.doors {
            self.mesh.set_door(*door, true);
        }
        self.touch(&o);
        true
    }

    /// The structures placed, by id.
    pub fn placed(&self) -> impl Iterator<Item = u64> {
        self.obstacles.keys().copied()
    }

    /// Is structure `id` placed?
    pub fn has(&self, id: u64) -> bool {
        self.obstacles.contains_key(&id)
    }

    /// Queues the tiles that read `o`.
    fn touch(&mut self, o: &Obstacle) {
        let near = o.tiles(&self.cfg);
        let wanted = &self.wanted;
        self.todo
            .extend(near.into_iter().filter(|t| wanted.contains_key(t)));
    }

    /// Opens or shuts a door of a placed structure, at once and without a
    /// rebuild.
    pub fn set_door(&mut self, id: u64, open: bool) {
        self.mesh.set_door(id, open);
    }

    /// Tiles queued or being built.
    pub fn pending(&mut self) -> usize {
        self.todo.len() + self.jobs.get_mut().map_or(0, |j| j.len())
    }

    /// Builds everything wanted around `focus` at once: for scene starts.
    pub fn prime(&mut self, world: &WorldData, focus: &[WorldPos]) {
        self.want(focus);
        // Whatever is under way is older than what is built here.
        if let Ok(j) = self.jobs.get_mut() {
            j.clear();
        }
        let mut inputs = Vec::new();
        for c in std::mem::take(&mut self.todo) {
            inputs.extend(self.gather(world, c));
        }
        let cfg = self.cfg;
        for t in JobPool::for_sync().map(inputs, move |i| build_tile(&i, &cfg)) {
            self.mesh.insert(Arc::new(t));
        }
    }

    /// One tick: takes in the builds that are due, drops tiles out of range
    /// and starts the next builds, changed tiles before new ones, nearest
    /// first. Returns the tiles that changed: paths through them are stale.
    pub fn tick(&mut self, world: &WorldData, focus: &[WorldPos]) -> Vec<TileCoord> {
        self.now = self.now.wrapping_add(1);
        let mut out = self.want(focus);
        while let Some(j) = self.due() {
            let c = j.coord;
            if self.wanted.contains_key(&c)
                && let Some(t) = j.finish(&self.cfg)
            {
                self.mesh.insert(Arc::new(t));
                out.push(c);
            }
        }
        let mut started = 0;
        // A check that finds nothing changed is cheap, but not free.
        for _ in 0..2 * self.cfg.stream.per_tick {
            if started == self.cfg.stream.per_tick {
                break;
            }
            let next = self.todo.iter().min_by_key(|c| {
                let new = !self.built.contains_key(c);
                (new, self.wanted.get(c).copied().unwrap_or(i64::MAX), **c)
            });
            let Some(&c) = next else { break };
            self.todo.remove(&c);
            let had = self.built.get(&c).is_some_and(|h| *h != 0);
            if let Some(input) = self.gather(world, c) {
                let cfg = self.cfg;
                let input = Arc::new(Mutex::new(Some(input)));
                let mine = input.clone();
                let job = Job {
                    coord: c,
                    due: self.now.wrapping_add(cfg.stream.latency_ticks),
                    input,
                    tile: JobPool::for_sync().spawn(move || {
                        let i = mine.lock().ok().and_then(|mut i| i.take())?;
                        Some(build_tile(&i, &cfg))
                    }),
                };
                if let Ok(j) = self.jobs.get_mut() {
                    j.push_back(job);
                }
                started += 1;
            } else if had && self.built.get(&c) == Some(&0) {
                // Its ground unloaded.
                self.forget_job(c);
                if self.mesh.remove(c) {
                    out.push(c);
                }
            }
        }
        out
    }

    fn due(&mut self) -> Option<Job> {
        let now = self.now;
        let jobs = self.jobs.get_mut().ok()?;
        (jobs.front()?.due == now).then(|| jobs.pop_front())?
    }

    fn forget_job(&mut self, c: TileCoord) {
        if let Ok(j) = self.jobs.get_mut() {
            j.retain(|j| j.coord != c);
        }
    }

    /// Copies tile `c`'s samples, unless they are what it was built from.
    fn gather(&mut self, world: &WorldData, c: TileCoord) -> Option<TileInput> {
        let known = &mut self.layers;
        let mut input = TileInput::gather_with(world, c, &self.cfg, |x, z| {
            *known
                .entry(TileCoord::new(x, z))
                .or_insert_with(|| world.source().deep_layers(x, z, 0))
        });
        if let Some(i) = &mut input {
            for o in self.obstacles.values() {
                i.add(o, &self.cfg);
            }
        }
        let h = input.as_ref().map_or(0, TileInput::hash);
        let old = self.built.insert(c, h);
        input.filter(|_| old != Some(h))
    }

    /// Updates the wanted set. Returns the tiles dropped.
    fn want(&mut self, focus: &[WorldPos]) -> Vec<TileCoord> {
        let mut around: Vec<TileCoord> = focus
            .iter()
            .map(|p| {
                let on = |c: i64, l: f32| c + libm::floorf(l / CHUNK_SIZE) as i64;
                TileCoord::new(on(p.chunk.x, p.local.x), on(p.chunk.z, p.local.z))
            })
            .collect();
        around.sort_unstable();
        around.dedup();
        if around == self.around {
            return Vec::new();
        }
        self.around = around;
        let s = self.cfg.stream;
        let tiles = |m: f32| (m / CHUNK_SIZE).max(0.0);
        let (keep, drop) = (tiles(s.radius_m), tiles(s.radius_m + s.margin_m));
        let r = drop as i64;
        let mut near: BTreeMap<TileCoord, i64> = BTreeMap::new();
        for a in &self.around {
            for z in -r..=r {
                for x in -r..=r {
                    let d = x * x + z * z;
                    if d as f32 <= drop * drop {
                        let e = near.entry(TileCoord::new(a.x + x, a.z + z)).or_insert(d);
                        *e = (*e).min(d);
                    }
                }
            }
        }
        // In the margin, only what is already there stays.
        near.retain(|c, d| *d as f32 <= keep * keep || self.wanted.contains_key(c));
        let gone: Vec<TileCoord> = self
            .wanted
            .keys()
            .filter(|c| !near.contains_key(c))
            .copied()
            .collect();
        self.wanted = near;
        let mut out = Vec::new();
        for c in gone {
            self.todo.remove(&c);
            self.built.remove(&c);
            self.forget_job(c);
            if self.mesh.remove(c) {
                out.push(c);
            }
        }
        let wanted = &self.wanted;
        self.layers.retain(|c, _| {
            (-1..=1)
                .any(|z| (-1..=1).any(|x| wanted.contains_key(&TileCoord::new(c.x + x, c.z + z))))
        });
        let new = self.wanted.keys().filter(|c| !self.built.contains_key(c));
        self.todo.extend(new);
        out
    }
}
