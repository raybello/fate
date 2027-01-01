//! The meshing job queue (FATE-27): chunks waiting for a mesh, run on the
//! [`JobPool`] in priority order.
//!
//! Priority: dirty chunks (an edit changed them) first, then the nearest to
//! the focus. The main thread only gathers inputs ([`MeshInput::gather`], a
//! 78 KB copy) and collects results; surface nets runs on the workers. A
//! chunk is never meshed twice at once, so results for one chunk arrive in
//! order; a chunk edited while its job runs is queued again and meshed after.
//!
//! Callers swap the new mesh in when it arrives and only then free the old
//! one, so a chunk never blanks out.

use std::collections::{BTreeMap, BTreeSet};

use fate_core::{CHUNK_SIZE, JobHandle, JobPool, Vec3, WorldPos};

use crate::mesh::{MeshData, MeshLod};
use crate::mesher::{MeshInput, MeshOptions, surface_nets};
use crate::voxel::ChunkCoord;
use crate::world_data::{ChunkEvent, WorldData};

/// A finished mesh.
#[derive(Debug)]
pub struct MeshResult {
    /// The chunk.
    pub coord: ChunkCoord,
    /// The chunk version the mesh was built from.
    pub version: u32,
    /// The mesh, relative to the chunk's minimum corner.
    pub mesh: MeshData,
    /// Time the job spent in surface nets, ms (0 where no clock exists).
    pub mesh_ms: f32,
    /// The chunk's water surface, if it keeps one (FATE-137).
    pub water: Option<crate::water::WaterMesh>,
    /// Time the job spent building the water surface, ms (0 where no clock
    /// exists, or no water).
    pub water_ms: f32,
}

/// Pending meshing work.
#[derive(Debug)]
pub struct MeshQueue {
    pool: JobPool,
    /// Most jobs running at once.
    pub max_in_flight: usize,
    /// Options for every mesh.
    pub options: MeshOptions,
    /// Whether LOD 0 meshes get a coarser level for drawing far away
    /// ([`coarse_level`], FATE-128 noon perf; render meshes only).
    pub coarse: bool,
    pending: BTreeMap<ChunkCoord, bool>,
    in_flight: Vec<(ChunkCoord, bool, JobHandle<MeshResult>)>,
    /// Dug channels holding water (FATE-137), added to each gathered chunk.
    channels: Vec<crate::water::ChannelWater>,
}

impl MeshQueue {
    /// A queue on `pool` with two jobs per pool thread. Where jobs run inline
    /// (the single-threaded web build) it is one at a time, so the caller can
    /// look at its clock after each (FATE-65).
    pub fn new(pool: JobPool) -> Self {
        Self {
            max_in_flight: if fate_core::jobs::THREADED {
                2 * pool.threads().max(1)
            } else {
                1
            },
            pool,
            options: MeshOptions::default(),
            coarse: false,
            pending: BTreeMap::new(),
            in_flight: Vec::new(),
            channels: Vec::new(),
        }
    }

    /// Sets the dug channels that hold water (FATE-137, render only). When
    /// they change, every loaded chunk the old or new ones touch is
    /// remeshed, as dirty.
    pub fn set_channels(&mut self, world: &WorldData, channels: Vec<crate::water::ChannelWater>) {
        if channels == self.channels {
            return;
        }
        let touched: Vec<ChunkCoord> = world
            .chunks()
            .map(|(c, _)| *c)
            .filter(|c| {
                self.channels
                    .iter()
                    .chain(&channels)
                    .any(|ch| ch.touches(*c))
            })
            .collect();
        for c in touched {
            self.request(c, true);
        }
        self.channels = channels;
    }

    /// Asks for chunk `c` to be meshed. `dirty` marks an edit, which jumps the
    /// queue.
    pub fn request(&mut self, c: ChunkCoord, dirty: bool) {
        let e = self.pending.entry(c).or_insert(false);
        *e |= dirty;
    }

    /// Turns world events into requests: loaded chunks and their negative
    /// neighbours (whose meshes read the new chunk's first row) are queued,
    /// dirty chunks are queued as dirty, evicted chunks are dropped.
    pub fn handle_events(&mut self, world: &WorldData, events: &[ChunkEvent]) {
        for ev in events {
            match *ev {
                ChunkEvent::Loaded(c) => {
                    self.request(c, false);
                    for (dx, dy, dz) in [(-1, 0, 0), (0, -1, 0), (0, 0, -1)] {
                        let n = ChunkCoord::at_lod(c.x + dx, c.y + dy, c.z + dz, c.lod);
                        if world.is_loaded(n) {
                            self.request(n, false);
                        }
                    }
                }
                ChunkEvent::Dirty(c) => self.request(c, true),
                ChunkEvent::Evicted(c) => {
                    self.pending.remove(&c);
                }
            }
        }
    }

    /// Chunks waiting, not counting running jobs.
    pub fn pending(&self) -> usize {
        self.pending.len()
    }

    /// Jobs running.
    pub fn in_flight(&self) -> usize {
        self.in_flight.len()
    }

    /// True when nothing is queued or running.
    pub fn is_idle(&self) -> bool {
        self.pending.is_empty() && self.in_flight.is_empty()
    }

    /// Starts jobs up to [`MeshQueue::max_in_flight`], best first. Chunks
    /// that are no longer loaded are dropped. Returns the jobs started.
    pub fn pump(&mut self, world: &WorldData, focus: WorldPos) -> usize {
        let free = self.max_in_flight.saturating_sub(self.in_flight.len());
        if free == 0 || self.pending.is_empty() {
            return 0;
        }
        let busy: BTreeSet<ChunkCoord> = self.in_flight.iter().map(|(c, _, _)| *c).collect();
        let mut order: Vec<(bool, f32, ChunkCoord)> = self
            .pending
            .iter()
            .filter(|(c, _)| !busy.contains(c))
            .map(|(c, dirty)| (!*dirty, distance(focus, *c), *c))
            .collect();
        order.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
        let mut started = 0;
        for (clean, _, c) in order {
            if started == free {
                break;
            }
            self.pending.remove(&c);
            let Some(mut input) = MeshInput::gather(world, c) else {
                continue;
            };
            if !self.channels.is_empty() {
                let over = crate::water::channel_grid(world, c, &self.channels);
                input.water = crate::water::merge(input.water.take(), over);
            }
            let (opts, coarse) = (self.options, self.coarse);
            self.in_flight
                .push((c, !clean, self.pool.spawn(move || run(input, opts, coarse))));
            started += 1;
        }
        started
    }

    /// Finished meshes, in completion order. Never blocks.
    pub fn poll(&mut self) -> Vec<MeshResult> {
        let mut done = Vec::new();
        self.in_flight.retain_mut(|(_, _, h)| match h.try_take() {
            Some(r) => {
                done.push(r);
                false
            }
            None => true,
        });
        done
    }

    /// Waits for the running jobs of dirty chunks and returns them with any
    /// other finished jobs. Remeshing the few chunks an edit touches takes
    /// about a millisecond on the pool, so waiting puts the edit on screen in
    /// the same frame instead of the next. Blocks: native only, never on a
    /// browser's main thread.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn poll_dirty(&mut self) -> Vec<MeshResult> {
        let mut done = Vec::new();
        for (c, dirty, h) in std::mem::take(&mut self.in_flight) {
            if dirty {
                done.push(h.join());
            } else {
                self.in_flight.push((c, false, h));
            }
        }
        done.extend(self.poll());
        done
    }

    /// Runs everything to completion (tests, screenshots, loading screens).
    /// Blocks, so never call it on a browser's main thread in a threaded build.
    pub fn finish(&mut self, world: &WorldData, focus: WorldPos) -> Vec<MeshResult> {
        let mut out = Vec::new();
        while !self.is_idle() {
            self.pump(world, focus);
            for (_, _, h) in std::mem::take(&mut self.in_flight) {
                out.push(h.join());
            }
        }
        out
    }
}

/// A coarser level of chunk `c`'s mesh for drawing far away (FATE-128 noon
/// perf), by vertex clustering over the same vertices: the vertices in each
/// cell of twice the voxel size that carry the same material pair all move
/// to the first of them, and the triangles that collapse are dropped. The
/// vertices within a voxel of the chunk's faces keep their places, so the
/// chunk still meets its neighbours (full or coarse) without a crack. None
/// when it would save under a quarter of the triangles.
pub fn coarse_level(mesh: &MeshData, c: ChunkCoord) -> Option<MeshLod> {
    let (h, size) = (c.voxel(), c.size());
    let cell = 2.0 * h;
    let blend = mesh.blend.as_deref();
    let mut first: BTreeMap<(i32, i32, i32, u8, u8), u32> = BTreeMap::new();
    let rep: Vec<u32> = mesh
        .positions
        .iter()
        .enumerate()
        .map(|(i, p)| {
            if p.iter().any(|v| *v < h || *v > size - h) {
                return i as u32;
            }
            let k = |v: f32| (v / cell).floor() as i32;
            let (a, b) = blend
                .and_then(|b| b.get(i))
                .map_or((0, 0), |m| (m[0], m[1]));
            *first
                .entry((k(p[0]), k(p[1]), k(p[2]), a, b))
                .or_insert(i as u32)
        })
        .collect();
    let mut indices = Vec::with_capacity(mesh.indices.len() / 2);
    for t in mesh.indices.as_chunks::<3>().0 {
        let [a, b, c] = t.map(|v| rep[v as usize]);
        if a != b && b != c && a != c {
            indices.extend_from_slice(&[a, b, c]);
        }
    }
    if indices.len() * 4 > mesh.indices.len() * 3 {
        return None;
    }
    let deviation_m = rep
        .iter()
        .enumerate()
        .map(|(i, r)| {
            let (p, q) = (mesh.positions[i], mesh.positions[*r as usize]);
            Vec3::from(p).distance(Vec3::from(q))
        })
        .fold(0.0, f32::max);
    Some(MeshLod {
        level: 1,
        indices,
        deviation_m,
        distance_m: f32::INFINITY,
        far: false,
    })
}

/// Horizontal distance from `focus` to the centre of chunk `c`, metres.
pub fn distance(focus: WorldPos, c: ChunkCoord) -> f32 {
    let d = (c.min_lod0() - focus.chunk).as_vec3() * CHUNK_SIZE + Vec3::splat(c.size() * 0.5)
        - focus.local;
    (d.x * d.x + d.z * d.z).sqrt()
}

fn run(input: MeshInput, opts: MeshOptions, coarse: bool) -> MeshResult {
    #[cfg(not(target_arch = "wasm32"))]
    let start = std::time::Instant::now();
    let mut mesh = surface_nets(&input, opts);
    if coarse && input.coord.lod == 0 {
        mesh.lods.extend(coarse_level(&mesh, input.coord));
    }
    #[cfg(not(target_arch = "wasm32"))]
    let mesh_ms = start.elapsed().as_secs_f32() * 1e3;
    #[cfg(target_arch = "wasm32")]
    let mesh_ms = 0.0;
    #[cfg(not(target_arch = "wasm32"))]
    let start = std::time::Instant::now();
    let water = input
        .water
        .as_deref()
        .and_then(|g| crate::water::mesh(g, input.coord));
    #[cfg(not(target_arch = "wasm32"))]
    let water_ms = if water.is_some() {
        start.elapsed().as_secs_f32() * 1e3
    } else {
        0.0
    };
    #[cfg(target_arch = "wasm32")]
    let water_ms = 0.0;
    MeshResult {
        coord: input.coord,
        version: input.version,
        mesh,
        mesh_ms,
        water,
        water_ms,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::{Edit, EditOp};
    use crate::source::TestTerrain;
    use crate::voxel::{I64Vec3, Material};

    fn world() -> WorldData {
        let mut w = WorldData::new(1, Box::new(TestTerrain::new(1)));
        for z in 0..3 {
            for y in -1..1 {
                for x in 0..3 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        w
    }

    #[test]
    fn loads_mesh_everything_on_the_pool() {
        let mut w = world();
        let mut q = MeshQueue::new(JobPool::global());
        let ev = w.drain_events();
        q.handle_events(&w, &ev);
        assert_eq!(q.pending(), 18);
        let out = q.finish(&w, WorldPos::default());
        assert_eq!(out.len(), 18);
        assert!(q.is_idle());
        let tris: usize = out.iter().map(|r| r.mesh.triangle_count()).sum();
        assert!(tris > 5000);
    }

    #[test]
    fn coarse_levels_draw_fewer_triangles_and_keep_the_chunk_edges() {
        let mut w = world();
        let mut q = MeshQueue::new(JobPool::global());
        q.coarse = true;
        let ev = w.drain_events();
        q.handle_events(&w, &ev);
        let out = q.finish(&w, WorldPos::default());
        let (mut full, mut coarse) = (0, 0);
        let edges = |idx: &[u32]| -> BTreeSet<(u32, u32)> {
            idx.as_chunks::<3>()
                .0
                .iter()
                .flat_map(|t| [(t[0], t[1]), (t[1], t[2]), (t[2], t[0])])
                .map(|(a, b)| (a.min(b), a.max(b)))
                .collect()
        };
        for r in &out {
            let Some(l) = r.mesh.lods.first() else {
                continue;
            };
            full += r.mesh.indices.len();
            coarse += l.indices.len();
            assert!(l.deviation_m <= 2.0 * 3f32.sqrt() * r.coord.voxel());
            // Every edge between two vertices within a voxel of the chunk's
            // faces, where it meets its neighbours, is still drawn.
            let (h, size) = (r.coord.voxel(), r.coord.size());
            let rim = |v: u32| {
                r.mesh.positions[v as usize]
                    .iter()
                    .any(|x| *x < h || *x > size - h)
            };
            let kept = edges(&l.indices);
            for (a, b) in edges(&r.mesh.indices) {
                if rim(a) && rim(b) {
                    assert!(kept.contains(&(a, b)), "rim edge {a}-{b} dropped");
                }
            }
        }
        assert!(coarse * 2 < full, "{coarse} of {full} indices");
    }

    #[test]
    fn dirty_chunks_jump_the_queue_and_far_chunks_wait() {
        let mut w = world();
        let ev = w.drain_events();
        let mut q = MeshQueue::new(JobPool::global());
        q.max_in_flight = 1;
        q.handle_events(&w, &ev);
        q.finish(&w, WorldPos::default());
        // Everything meshed; now an edit in the far corner and a reload of a
        // near chunk.
        let far = WorldPos::new(I64Vec3::new(2, 0, 2), Vec3::new(8.0, 0.0, 8.0));
        w.apply(&Edit::sphere(far, 1.0, EditOp::Remove, Material::Air));
        let ev = w.drain_events();
        q.handle_events(&w, &ev);
        q.request(ChunkCoord::new(0, 0, 0), false);
        q.pump(&w, WorldPos::default());
        let first = q.finish(&w, WorldPos::default());
        assert_eq!(
            first[0].coord.x, 2,
            "the dirty chunk goes first even though it is far"
        );
        assert_eq!(first.last().unwrap().coord, ChunkCoord::new(0, 0, 0));
    }

    #[test]
    fn evicted_chunks_are_dropped() {
        let mut w = world();
        let ev = w.drain_events();
        let mut q = MeshQueue::new(JobPool::global());
        q.handle_events(&w, &ev);
        w.evict(ChunkCoord::new(1, 0, 1));
        let ev = w.drain_events();
        q.handle_events(&w, &ev);
        let out = q.finish(&w, WorldPos::default());
        assert_eq!(out.len(), 17);
        assert!(out.iter().all(|r| r.coord != ChunkCoord::new(1, 0, 1)));
    }

    #[test]
    fn channels_remesh_the_chunks_they_cross_with_water() {
        use crate::water::tests::{ditch, plan};
        let mut w = ditch(1.0, 30);
        let ev = w.drain_events();
        let mut q = MeshQueue::new(JobPool::global());
        q.handle_events(&w, &ev);
        let out = q.finish(&w, WorldPos::default());
        assert!(out.iter().all(|r| r.water.is_none()));
        // The camp gets water: the chunks along the channel remesh, dirty,
        // and the one keeping the water has a surface.
        q.set_channels(&w, vec![plan(30.0)]);
        let n = q.pending();
        assert!(n > 0 && n < out.len(), "{n} of {}", out.len());
        let out = q.finish(&w, WorldPos::default());
        let mut wet: Vec<ChunkCoord> = out
            .iter()
            .filter(|r| r.water.is_some())
            .map(|r| r.coord)
            .collect();
        wet.sort();
        // The ditch runs z 0 to 30 m; the chunk before shares its z = 0 edge.
        assert_eq!(
            wet,
            [
                ChunkCoord::new(0, 0, -1),
                ChunkCoord::new(0, 0, 0),
                ChunkCoord::new(0, 0, 1)
            ]
        );
        let m = out.iter().find_map(|r| r.water.as_ref()).unwrap();
        assert!(
            m.kind
                .iter()
                .all(|&k| k == crate::water::WaterKind::Channel as u8)
        );
        // The same channels again change nothing.
        q.set_channels(&w, vec![plan(30.0)]);
        assert!(q.is_idle());
        // Taking them away dries the chunks.
        q.set_channels(&w, Vec::new());
        let out = q.finish(&w, WorldPos::default());
        assert!(!out.is_empty() && out.iter().all(|r| r.water.is_none()));
    }
}
