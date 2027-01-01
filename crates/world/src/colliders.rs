//! Terrain colliders (FATE-29, spec 06b §8): trimesh colliders for LOD 0
//! chunks near dynamic bodies, rebuilt within a per-tick budget.
//!
//! Every tick, [`ColliderManager::update`]:
//!
//! 1. finds the **wanted** chunks: loaded LOD 0 chunks with a surface within
//!    `radius_m` of a focus body (vehicles, clumps);
//! 2. frees colliders beyond `radius_m + free_margin_m`;
//! 3. picks the **stale** wanted chunks (no collider, or one built from an
//!    older chunk version), those under a wheel first, then by distance;
//! 4. rebuilds at most `max_rebuilds_per_frame` of them. The meshes are
//!    built on the [`JobPool`] (in deterministic mode they are picked one
//!    tick and swapped the next, so the main thread never waits for
//!    meshing); then each new collider is added and the old one removed in
//!    the same call, before the physics step. That is the atomic swap on a
//!    tick boundary.
//!
//! **Determinism.** Which chunks swap on which tick must not depend on wall
//! time, or the simulation would differ between machines. [`SwapMode`]
//! picks the rule: headless runs and golden replays use
//! [`SwapMode::Deterministic`] (the count budget only; time is measured and
//! reported). Live clients can use [`SwapMode::Live`], which also stops at
//! `max_ms_per_frame`; every swap is logged as a [`SwapRecord`], and a replay
//! of a live session uses [`SwapMode::Follow`] to swap exactly where the log
//! says.

use std::collections::{BTreeMap, BTreeSet};

use fate_core::{CHUNK_SIZE, IVec3, JobHandle, JobPool, Slice, Vec3};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, PhysicsWorld, PreparedCollider, Shape,
};
use serde::{Deserialize, Serialize};

use crate::mesher::{MeshInput, MeshOptions, input_version, surface_nets};
use crate::tuning::{ColliderBudget, EditTuning};
use crate::voxel::{ChunkCoord, SAMPLES, VOXEL, index};
use crate::world_data::WorldData;

/// A body colliders are kept around, in simulation space.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Focus {
    /// Position in metres, relative to the floating origin.
    pub pos: Vec3,
    /// A wheel: chunks under it are rebuilt first.
    pub wheel: bool,
}

/// How swaps are scheduled.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum SwapMode {
    /// At most `max_rebuilds_per_frame` swaps per tick; time is reported but
    /// never decides. Same result on every machine.
    #[default]
    Deterministic,
    /// Also stop for the tick when `max_ms_per_frame` is used, and build
    /// meshes in the background. Log the swaps to replay them.
    Live,
    /// Swap exactly the logged `(tick, chunk, version)` records.
    Follow(Vec<SwapRecord>),
}

/// One collider swap: on `tick`, chunk `chunk` got a collider built from
/// mesh input version `version` ([`crate::mesher::input_version`]).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SwapRecord {
    /// The tick the swap happened on (before that tick's physics step).
    pub tick: u32,
    /// The chunk.
    pub chunk: ChunkCoord,
    /// The chunk version the collider was built from.
    pub version: u32,
}

/// What one [`ColliderManager::update`] did.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct TickStats {
    /// Chunks that should have a collider.
    pub wanted: u32,
    /// Wanted chunks still without an up-to-date collider after this tick.
    pub stale: u32,
    /// Stale chunks under a wheel after this tick (0 means no wheel is on
    /// missing or outdated geometry).
    pub stale_under_wheels: u32,
    /// Colliders rebuilt (swapped) this tick.
    pub rebuilds: u32,
    /// Colliders freed this tick.
    pub freed: u32,
    /// Main-thread collider work this tick, ms (0 where no clock exists),
    /// not counting `wait_ms`.
    pub ms: f32,
    /// Time spent waiting for last tick's build jobs, ms. At real time the
    /// jobs have a whole tick (16.7 ms) and this is 0; a headless run that
    /// steps faster than real time waits here instead.
    pub wait_ms: f32,
    /// Triangles in the colliders built this tick.
    pub triangles: u32,
    /// Urgent swaps this tick (FATE-133): stale chunks next to a wheel,
    /// meshed and swapped before this tick's physics step.
    pub urgent: u32,
    /// Interim colliders live after this tick (FATE-133): each is replaced
    /// by its exact mesh within the normal budget.
    pub interim: u32,
    /// Stale chunks next to a wheel beyond the urgent cap this tick: until
    /// their normal rebuild, a wheel over one meets its surface from before
    /// the edit.
    pub urgent_over: u32,
}

#[derive(Copy, Clone, Debug, Serialize, Deserialize)]
struct Live {
    body: Option<BodyHandle>,
    version: u32,
}

/// Which physics body is which chunk's collider at one moment, to go with a
/// saved physics world ([`ColliderManager::save`]).
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct SavedColliders {
    live: Vec<(ChunkCoord, Live)>,
    picked: Vec<ChunkCoord>,
}

/// A finished collider, relative to its chunk's minimum corner: the mesh
/// and its engine geometry (the trimesh BVH), both built in the job so the
/// main thread only inserts it.
struct Built {
    coord: ChunkCoord,
    version: u32,
    triangles: u32,
    collider: Option<PreparedCollider>,
    /// Body position relative to the chunk's minimum corner.
    offset: Vec3,
}

/// The bit of a [`SwapRecord::version`] that marks an interim collider
/// (FATE-133): a heightfield of the surface under the wheels, swapped in for
/// the edit's own tick and replaced by the exact mesh on the next. Chunk
/// versions never reach it, so records keep their layout.
pub const INTERIM: u32 = 1 << 31;

/// An interim collider for chunk `c` at `version` (FATE-133): a 33 × 33
/// heightfield of the surface under the wheels. Each column takes the
/// first crossing from solid to air at or below `ref_y` (metres above the
/// chunk's floor), interpolated between samples, so a wheel in a tunnel
/// gets the tunnel floor, not the hill above it. It costs a scan of the
/// samples and no triangle tree, a small fraction of the exact mesh.
fn interim(world: &WorldData, c: ChunkCoord, version: u32, ref_y: f32) -> Built {
    let empty = Built {
        coord: c,
        version: version | INTERIM,
        triangles: 0,
        collider: None,
        offset: Vec3::ZERO,
    };
    let Some(ch) = world.chunk(c) else {
        return empty;
    };
    let n = SAMPLES;
    let top = ((ref_y / VOXEL).floor().max(0.0) as usize).min(n - 1);
    let d = |x: usize, y: usize, z: usize| ch.distance(index(x, y, z), VOXEL);
    let mut heights = Vec::with_capacity(n * n);
    let mut any = false;
    for z in 0..n {
        for x in 0..n {
            let mut h = if d(x, top, z) < 0.0 {
                top as f32 * VOXEL
            } else {
                0.0
            };
            for k in (0..top).rev() {
                let (d0, d1) = (d(x, k, z), d(x, k + 1, z));
                if d0 < 0.0 && d1 >= 0.0 {
                    h = (k as f32 + d0 / (d0 - d1)) * VOXEL;
                    any = true;
                    break;
                }
            }
            heights.push(h);
        }
    }
    if !any {
        return empty;
    }
    let mut desc = ColliderDesc::new(Shape::HeightField {
        rows: n as u32,
        cols: n as u32,
        heights,
        scale: Vec3::new(CHUNK_SIZE, 1.0, CHUNK_SIZE),
    });
    desc.friction = 1.0;
    Built {
        coord: c,
        version: version | INTERIM,
        triangles: 0,
        collider: Some(PreparedCollider::new(desc)),
        offset: Vec3::new(CHUNK_SIZE * 0.5, 0.0, CHUNK_SIZE * 0.5),
    }
}

fn build(input: MeshInput) -> Built {
    let m = surface_nets(&input, MeshOptions { skirts: false });
    let triangles = m.triangle_count() as u32;
    let collider = (triangles > 0).then(|| {
        let mut d = ColliderDesc::new(Shape::TriMesh {
            verts: m.positions.iter().map(|p| Vec3::from(*p)).collect(),
            idx: m.indices.as_chunks::<3>().0.to_vec(),
        });
        d.friction = 1.0;
        PreparedCollider::new(d)
    });
    Built {
        coord: input.coord,
        version: input.version,
        triangles,
        collider,
        offset: Vec3::ZERO,
    }
}

/// A monotonic clock in ms, where one exists.
fn now_ms() -> Option<f64> {
    #[cfg(not(target_arch = "wasm32"))]
    {
        use std::sync::OnceLock;
        static START: OnceLock<std::time::Instant> = OnceLock::new();
        Some(
            START
                .get_or_init(std::time::Instant::now)
                .elapsed()
                .as_secs_f64()
                * 1e3,
        )
    }
    #[cfg(target_arch = "wasm32")]
    None
}

/// Keeps trimesh colliders for the terrain near dynamic bodies.
pub struct ColliderManager {
    /// Budget from `data/terrain_edits.ron`.
    pub budget: ColliderBudget,
    /// Swap scheduling.
    pub mode: SwapMode,
    /// Every swap so far, in order.
    pub log: Vec<SwapRecord>,
    /// Stats of every update so far, one per tick.
    pub history: Vec<TickStats>,
    pool: JobPool,
    live: BTreeMap<ChunkCoord, Live>,
    /// Background builds (live mode). In a mutex only so the manager is
    /// `Sync` (an ECS resource); it is reached through `get_mut`, never locked.
    building: std::sync::Mutex<BTreeMap<ChunkCoord, JobHandle<Built>>>,
    follow_at: usize,
    /// Meshes picked last tick in deterministic mode (a mutex only for `Sync`).
    prepared: std::sync::Mutex<Vec<JobHandle<Built>>>,
    /// The chunks `prepared` builds.
    picked: Vec<ChunkCoord>,
    surface: BTreeMap<ChunkCoord, (u32, bool)>,
    /// Scratch flags for `scan_wanted` (bit 0: in keep_r, bit 1: in want_r).
    scan_flags: Vec<u8>,
    /// Scratch cache of `world.chunk(c).map(|ch| ch.version)` for `input_version`:
    /// 0 = unqueried, 1 = absent, 2 = present (version in `ver_val`).
    ver_state: Vec<u8>,
    ver_val: Vec<u32>,
}

impl std::fmt::Debug for ColliderManager {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ColliderManager")
            .field("live", &self.live.len())
            .field("swaps", &self.log.len())
            .finish()
    }
}

impl Default for ColliderManager {
    fn default() -> Self {
        Self::new(EditTuning::builtin().colliders)
    }
}

/// Distance from `p` to the box of LOD 0 chunk `c` (in sim space for
/// floating origin `origin`).
fn chunk_distance(c: ChunkCoord, origin: IVec3, p: Vec3) -> f32 {
    let lo = (c.xyz() - origin.as_i64vec3()).as_vec3() * CHUNK_SIZE;
    let hi = lo + Vec3::splat(CHUNK_SIZE);
    let d = (lo - p).max(p - hi).max(Vec3::ZERO);
    d.length()
}

impl ColliderManager {
    /// A manager with `budget`, in [`SwapMode::Deterministic`].
    pub fn new(budget: ColliderBudget) -> Self {
        Self {
            budget,
            mode: SwapMode::Deterministic,
            log: Vec::new(),
            history: Vec::new(),
            pool: JobPool::for_sync(),
            live: BTreeMap::new(),
            building: std::sync::Mutex::new(BTreeMap::new()),
            follow_at: 0,
            prepared: std::sync::Mutex::new(Vec::new()),
            picked: Vec::new(),
            surface: BTreeMap::new(),
            scan_flags: Vec::new(),
            ver_state: Vec::new(),
            ver_val: Vec::new(),
        }
    }

    /// The colliders as they are now. Save them with the physics world they
    /// are in: their bodies are that world's.
    pub fn save(&self) -> SavedColliders {
        SavedColliders {
            live: self.live.iter().map(|(c, l)| (*c, *l)).collect(),
            picked: self.picked.clone(),
        }
    }

    /// Goes back to `s`, after the physics world went back to the one it was
    /// saved with. Without this the manager would free bodies that world
    /// does not have, or that are something else in it. The chunks that were
    /// being built then are built again, so a re-run swaps the same ones.
    pub fn restore(&mut self, s: &SavedColliders, world: &WorldData) {
        self.live = s.live.iter().copied().collect();
        self.picked.clone_from(&s.picked);
        let jobs = s
            .picked
            .iter()
            .filter_map(|c| MeshInput::gather(world, *c))
            .map(|input| self.pool.spawn(move || build(input)))
            .collect();
        *self.prepared.get_mut().unwrap_or_else(|e| e.into_inner()) = jobs;
    }

    /// True if `body` is one of the terrain's collider bodies.
    pub fn owns(&self, body: BodyHandle) -> bool {
        self.live.values().any(|l| l.body == Some(body))
    }

    /// Chunks that currently have a collider, with the chunk version it was
    /// built from.
    pub fn live(&self) -> impl Iterator<Item = (ChunkCoord, u32)> + '_ {
        self.live.iter().map(|(c, l)| (*c, l.version))
    }

    /// The loaded LOD 0 chunks with a surface within `keep_r` of any focus
    /// (`keep`), and the subset within `want_r` together with each chunk's
    /// [`input_version`] (`wanted`, sorted by [`ChunkCoord`]).
    ///
    /// Uses a flat grid over the focus bounding box when compact so each
    /// focus only visits its own small neighbourhood and each chunk's
    /// `world.chunk` / `input_version` is looked up at most once per tick.
    fn scan_wanted(
        &mut self,
        world: &WorldData,
        origin: IVec3,
        focus: &[Focus],
        keep_r: f32,
        want_r: f32,
    ) -> (BTreeSet<ChunkCoord>, Vec<(ChunkCoord, Option<u32>)>) {
        if focus.is_empty() {
            return (BTreeSet::new(), Vec::new());
        }
        if self.surface.len() > 8192 {
            self.surface.clear();
        }
        let (mut lo_w, mut hi_w) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for f in focus {
            lo_w = lo_w.min(f.pos);
            hi_w = hi_w.max(f.pos);
        }
        let o = origin.as_i64vec3();
        let lo = ((lo_w - Vec3::splat(keep_r)) / CHUNK_SIZE)
            .floor()
            .as_i64vec3()
            + o;
        let hi = ((hi_w + Vec3::splat(keep_r)) / CHUNK_SIZE)
            .floor()
            .as_i64vec3()
            + o;
        let nx = (hi.x - lo.x + 1) as usize;
        let ny = (hi.y - lo.y + 1) as usize;
        let nz = (hi.z - lo.z + 1) as usize;
        let vol = nx.saturating_mul(ny).saturating_mul(nz);
        const MAX_GRID: usize = 65_536;
        if vol <= MAX_GRID {
            self.scan_flags.clear();
            self.scan_flags.resize(vol, 0);
            for f in focus {
                let flo = ((((f.pos - Vec3::splat(keep_r)) / CHUNK_SIZE)
                    .floor()
                    .as_i64vec3()
                    + o)
                    - IVec3::ONE.as_i64vec3())
                .max(lo);
                let fhi = (((f.pos + Vec3::splat(keep_r)) / CHUNK_SIZE)
                    .floor()
                    .as_i64vec3()
                    + o)
                    .min(hi);
                for x in flo.x..=fhi.x {
                    let ix = (x - lo.x) as usize;
                    for y in flo.y..=fhi.y {
                        let iy = (y - lo.y) as usize;
                        let base = (ix * ny + iy) * nz;
                        for z in flo.z..=fhi.z {
                            let idx = base + (z - lo.z) as usize;
                            let cur = self.scan_flags[idx];
                            if cur == 3 {
                                continue;
                            }
                            let c = ChunkCoord::new(x, y, z);
                            let d = chunk_distance(c, origin, f.pos);
                            if d <= want_r {
                                self.scan_flags[idx] = 3;
                            } else if cur == 0 && d <= keep_r {
                                self.scan_flags[idx] = 1;
                            }
                        }
                    }
                }
            }
            // Padded by +1 in each axis for `input_version`'s +1 neighbours.
            let vnx = nx + 1;
            let vny = ny + 1;
            let vnz = nz + 1;
            let vvol = vnx * vny * vnz;
            self.ver_state.clear();
            self.ver_state.resize(vvol, 0);
            self.ver_val.resize(vvol, 0);
            let mut keep = BTreeSet::new();
            let mut wanted = Vec::new();
            // Iterate in ChunkCoord::Ord order (x, y, z) so `wanted` is sorted.
            for ix in 0..nx {
                let x = lo.x + ix as i64;
                for iy in 0..ny {
                    let y = lo.y + iy as i64;
                    let base = (ix * ny + iy) * nz;
                    for iz in 0..nz {
                        let flag = self.scan_flags[base + iz];
                        if flag == 0 {
                            continue;
                        }
                        let z = lo.z + iz as i64;
                        let c = ChunkCoord::new(x, y, z);
                        let vidx = (ix * vny + iy) * vnz + iz;
                        let ch_ver = match self.ver_state[vidx] {
                            1 => continue,
                            2 => self.ver_val[vidx],
                            _ => match world.chunk(c) {
                                Some(ch) => {
                                    let v = ch.version;
                                    self.ver_state[vidx] = 2;
                                    self.ver_val[vidx] = v;
                                    v
                                }
                                None => {
                                    self.ver_state[vidx] = 1;
                                    continue;
                                }
                            },
                        };
                        let has = match self.surface.get(&c) {
                            Some((v, has)) if *v == ch_ver => *has,
                            _ => {
                                let has = !world.chunk(c).expect("cached loaded").is_uniform();
                                self.surface.insert(c, (ch_ver, has));
                                has
                            }
                        };
                        if !has {
                            continue;
                        }
                        keep.insert(c);
                        if flag & 2 != 0 {
                            let mut iv = ch_ver;
                            for k in 1..8usize {
                                let dx = k & 1;
                                let dy = (k >> 1) & 1;
                                let dz = (k >> 2) & 1;
                                let nidx = ((ix + dx) * vny + (iy + dy)) * vnz + (iz + dz);
                                let nv = match self.ver_state[nidx] {
                                    1 => None,
                                    2 => Some(self.ver_val[nidx]),
                                    _ => {
                                        let nc = ChunkCoord::new(
                                            x + dx as i64,
                                            y + dy as i64,
                                            z + dz as i64,
                                        );
                                        match world.chunk(nc) {
                                            Some(nch) => {
                                                let v = nch.version;
                                                self.ver_state[nidx] = 2;
                                                self.ver_val[nidx] = v;
                                                Some(v)
                                            }
                                            None => {
                                                self.ver_state[nidx] = 1;
                                                None
                                            }
                                        }
                                    }
                                };
                                if let Some(v) = nv {
                                    iv = iv.wrapping_add(v.wrapping_add(1));
                                }
                            }
                            wanted.push((c, Some(iv)));
                        }
                    }
                }
            }
            return (keep, wanted);
        }
        // Fallback when foci span a very large volume.
        let mut keep = BTreeSet::new();
        let mut wanted_set = BTreeSet::new();
        for f in focus {
            let flo = ((f.pos - Vec3::splat(keep_r)) / CHUNK_SIZE)
                .floor()
                .as_i64vec3()
                + o;
            let fhi = ((f.pos + Vec3::splat(keep_r)) / CHUNK_SIZE)
                .floor()
                .as_i64vec3()
                + o;
            for x in flo.x..=fhi.x {
                for y in flo.y..=fhi.y {
                    for z in flo.z..=fhi.z {
                        let c = ChunkCoord::new(x, y, z);
                        if wanted_set.contains(&c) {
                            continue;
                        }
                        let d = chunk_distance(c, origin, f.pos);
                        if d > keep_r {
                            continue;
                        }
                        let Some(ch) = world.chunk(c) else { continue };
                        let has = match self.surface.get(&c) {
                            Some((v, has)) if *v == ch.version => *has,
                            _ => {
                                let has = !ch.is_uniform();
                                self.surface.insert(c, (ch.version, has));
                                has
                            }
                        };
                        if has {
                            keep.insert(c);
                            if d <= want_r {
                                wanted_set.insert(c);
                            }
                        }
                    }
                }
            }
        }
        let wanted = wanted_set
            .into_iter()
            .map(|c| (c, input_version(world, c)))
            .collect();
        (keep, wanted)
    }

    fn wanted(
        &mut self,
        world: &WorldData,
        origin: IVec3,
        focus: &[Focus],
        radius: f32,
    ) -> BTreeSet<ChunkCoord> {
        self.scan_wanted(world, origin, focus, radius, radius).0
    }

    fn swap(&mut self, b: Built, origin: IVec3, physics: &mut dyn PhysicsWorld) -> u32 {
        let tris = b.triangles;
        let body = b.collider.map(|collider| {
            let pos = (b.coord.xyz() - origin.as_i64vec3()).as_vec3() * CHUNK_SIZE + b.offset;
            let h = physics.add_body(&BodyDesc {
                kind: BodyKind::Fixed,
                pos,
                ..Default::default()
            });
            physics.add_prepared_collider(h, collider);
            h
        });
        if let Some(old) = self.live.insert(
            b.coord,
            Live {
                body,
                version: b.version,
            },
        ) && let Some(h) = old.body
        {
            physics.remove_body(h);
        }
        tris
    }

    /// Builds every wanted collider now, with no budget. For scenario setup
    /// and loading screens, before the first tick.
    pub fn prime(
        &mut self,
        world: &WorldData,
        origin: IVec3,
        focus: &[Focus],
        physics: &mut dyn PhysicsWorld,
    ) {
        let wanted = self.wanted(world, origin, focus, self.budget.radius_m);
        let inputs: Vec<MeshInput> = wanted
            .iter()
            .filter(|c| self.live.get(c).map(|l| l.version) != input_version(world, **c))
            .filter_map(|c| MeshInput::gather(world, *c))
            .collect();
        for b in self.pool.map(inputs, build) {
            self.swap(b, origin, physics);
        }
    }

    /// [`prime`](Self::prime) in slices (FATE-65): the same colliders in the
    /// same order. Call it until it returns true, with nothing else changing
    /// the world or the focus; `left` starts as `None`.
    pub fn prime_sliced(
        &mut self,
        world: &WorldData,
        origin: IVec3,
        focus: &[Focus],
        physics: &mut dyn PhysicsWorld,
        left: &mut Option<Vec<ChunkCoord>>,
        slice: &Slice,
    ) -> bool {
        if left.is_none() {
            let wanted = self.wanted(world, origin, focus, self.budget.radius_m);
            *left = Some(wanted.into_iter().rev().collect());
        }
        while let Some(c) = left.as_mut().and_then(Vec::pop) {
            if self.live.get(&c).map(|l| l.version) != input_version(world, c)
                && let Some(input) = MeshInput::gather(world, c)
            {
                self.swap(build(input), origin, physics);
            }
            if slice.over() {
                return false;
            }
        }
        true
    }

    /// One tick of collider upkeep; see the module docs. Call it before the
    /// physics step, with the focus bodies' current positions. Returns the
    /// chunks swapped this tick, so the caller can wake bodies on them.
    pub fn update(
        &mut self,
        tick: u32,
        world: &WorldData,
        origin: IVec3,
        focus: &[Focus],
        physics: &mut dyn PhysicsWorld,
    ) -> Vec<ChunkCoord> {
        let t0 = now_ms();
        let b = self.budget;
        // One scan at the free radius; the wanted set is the part within
        // `radius_m`, with each chunk's `input_version` already computed.
        let (keep, wanted_vers) = self.scan_wanted(
            world,
            origin,
            focus,
            b.radius_m + b.free_margin_m,
            b.radius_m,
        );
        let is_wanted = |c: &ChunkCoord| wanted_vers.binary_search_by_key(c, |(k, _)| *k).is_ok();
        let version = |c: &ChunkCoord| {
            wanted_vers
                .binary_search_by_key(c, |(k, _)| *k)
                .ok()
                .map(|i| wanted_vers[i].1)
                .unwrap_or_else(|| input_version(world, *c))
        };
        let mut stats = TickStats {
            wanted: wanted_vers.len() as u32,
            ..Default::default()
        };

        // Free colliders out of range (deterministic: positions only).
        let gone: Vec<ChunkCoord> = self
            .live
            .keys()
            .filter(|c| !keep.contains(c))
            .copied()
            .collect();
        for c in gone {
            if let Some(Live { body: Some(h), .. }) = self.live.remove(&c) {
                physics.remove_body(h);
            }
            stats.freed += 1;
        }

        let under_wheel = |c: ChunkCoord| {
            focus
                .iter()
                .any(|f| f.wheel && chunk_distance(c, origin, f.pos) <= b.wheel_reach_m)
        };
        let nearest = |c: ChunkCoord| {
            focus
                .iter()
                .map(|f| chunk_distance(c, origin, f.pos))
                .fold(f32::MAX, f32::min)
        };
        let stale_list = |live: &BTreeMap<ChunkCoord, Live>| {
            let mut v: Vec<(bool, f32, ChunkCoord)> = wanted_vers
                .iter()
                .filter(|(c, ver)| live.get(c).map(|l| l.version) != *ver)
                .map(|(c, _)| (!under_wheel(*c), nearest(*c), *c))
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
            v
        };

        // The height an interim collider scans down from: just above the
        // highest wheel near chunk `c`, relative to the chunk's floor.
        let ref_y = |c: ChunkCoord| {
            let floor = (c.y - i64::from(origin.y)) as f32 * CHUNK_SIZE;
            focus
                .iter()
                .filter(|f| f.wheel && chunk_distance(c, origin, f.pos) <= b.urgent_reach_m)
                .map(|f| f.pos.y - floor + 1.0)
                .fold(f32::MIN, f32::max)
                .max(0.0)
        };
        let mut swapped: Vec<(ChunkCoord, u32)> = Vec::new();
        // Urgent swaps (FATE-133): stale chunks next to a wheel, nearest the
        // wheel first, meshed and swapped now. Count-based, so deterministic,
        // and logged like every swap, so a Follow replay repeats them.
        if b.urgent_per_tick > 0 && !matches!(self.mode, SwapMode::Follow(_)) {
            let wheel_dist = |c: ChunkCoord| {
                focus
                    .iter()
                    .filter(|f| f.wheel)
                    .map(|f| chunk_distance(c, origin, f.pos))
                    .fold(f32::MAX, f32::min)
            };
            let mut urgent: Vec<(f32, ChunkCoord)> = stale_list(&self.live)
                .into_iter()
                // An interim collider at the current version waits for its
                // exact mesh from the normal path.
                .filter(|(_, _, c)| {
                    self.live.get(c).map(|l| l.version) != version(c).map(|v| v | INTERIM)
                })
                .map(|(_, _, c)| (wheel_dist(c), c))
                .filter(|(d, _)| *d <= b.urgent_reach_m)
                .collect();
            urgent.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
            let cap = b.urgent_per_tick as usize;
            stats.urgent_over = urgent.len().saturating_sub(cap) as u32;
            for (_, c) in urgent.into_iter().take(cap) {
                let Some(v) = version(&c) else { continue };
                let built = interim(world, c, v, ref_y(c));
                swapped.push((built.coord, built.version));
                stats.triangles += self.swap(built, origin, physics);
                stats.urgent += 1;
            }
            if let Ok(b) = self.building.get_mut() {
                b.retain(|c, _| !swapped.iter().any(|(s, _)| s == c));
            }
        }
        match &self.mode {
            SwapMode::Deterministic => {
                // Swap what was picked last tick (its meshes were built on the
                // pool meanwhile), if still current and wanted; then pick the
                // next ones. Waiting is deterministic: it never depends on
                // whether a job finished.
                let prepared =
                    std::mem::take(self.prepared.get_mut().unwrap_or_else(|e| e.into_inner()));
                for h in prepared {
                    let w0 = now_ms();
                    let built = h.join();
                    if let (Some(a), Some(z)) = (w0, now_ms()) {
                        stats.wait_ms += (z - a) as f32;
                    }
                    if Some(built.version) != version(&built.coord)
                        || !is_wanted(&built.coord)
                        || swapped.iter().any(|(c, _)| *c == built.coord)
                    {
                        continue;
                    }
                    swapped.push((built.coord, built.version));
                    stats.triangles += self.swap(built, origin, physics);
                }
                let picked: Vec<ChunkCoord> = stale_list(&self.live)
                    .into_iter()
                    .take(b.max_rebuilds_per_frame as usize)
                    .map(|(_, _, c)| c)
                    .collect();
                let next: Vec<JobHandle<Built>> = picked
                    .iter()
                    .filter_map(|c| MeshInput::gather(world, *c))
                    .map(|input| self.pool.spawn(move || build(input)))
                    .collect();
                *self.prepared.get_mut().unwrap_or_else(|e| e.into_inner()) = next;
                self.picked = picked;
            }
            SwapMode::Follow(records) => {
                let mut due = Vec::new();
                while let Some(r) = records.get(self.follow_at) {
                    if r.tick > tick {
                        break;
                    }
                    if r.tick == tick {
                        due.push(*r);
                    }
                    self.follow_at += 1;
                }
                // Interim records first, as the live run swapped them first.
                for r in due.iter().filter(|r| r.version & INTERIM != 0) {
                    if version(&r.chunk) == Some(r.version & !INTERIM) {
                        let built = interim(world, r.chunk, r.version & !INTERIM, ref_y(r.chunk));
                        swapped.push((built.coord, built.version));
                        stats.triangles += self.swap(built, origin, physics);
                        stats.urgent += 1;
                    }
                }
                let inputs: Vec<MeshInput> = due
                    .iter()
                    .filter(|r| r.version & INTERIM == 0)
                    .filter_map(|r| {
                        MeshInput::gather(world, r.chunk).filter(|i| i.version == r.version)
                    })
                    .collect();
                for built in self.pool.map(inputs, build) {
                    swapped.push((built.coord, built.version));
                    stats.triangles += self.swap(built, origin, physics);
                }
            }
            SwapMode::Live => {
                let mut building =
                    std::mem::take(self.building.get_mut().unwrap_or_else(|e| e.into_inner()));
                // Start background builds for the most urgent stale chunks.
                for (_, _, c) in stale_list(&self.live)
                    .into_iter()
                    .take(4 * b.max_rebuilds_per_frame as usize)
                {
                    if !building.contains_key(&c)
                        && let Some(input) = MeshInput::gather(world, c)
                    {
                        building.insert(c, self.pool.spawn(move || build(input)));
                    }
                }
                // Swap finished, still-current builds within the budget.
                let order = stale_list(&self.live);
                for (_, _, c) in order {
                    if stats.rebuilds >= b.max_rebuilds_per_frame {
                        break;
                    }
                    if let (Some(start), Some(now)) = (t0, now_ms())
                        && (now - start) as f32 >= b.max_ms_per_frame
                    {
                        break;
                    }
                    let Some(h) = building.get_mut(&c) else {
                        continue;
                    };
                    let Some(built) = h.try_take() else { continue };
                    building.remove(&c);
                    if Some(built.version) != version(&c) {
                        continue; // edited again since; rebuild later
                    }
                    swapped.push((built.coord, built.version));
                    stats.triangles += self.swap(built, origin, physics);
                    stats.rebuilds += 1;
                }
                building.retain(|c, _| is_wanted(c));
                *self.building.get_mut().unwrap_or_else(|e| e.into_inner()) = building;
            }
        }
        // Rebuilds are the normal budget's swaps; urgent ones have their own
        // cap and count (FATE-133).
        if !matches!(self.mode, SwapMode::Live) {
            stats.rebuilds = swapped.len() as u32 - stats.urgent;
        }
        for (chunk, version) in &swapped {
            self.log.push(SwapRecord {
                tick,
                chunk: *chunk,
                version: *version,
            });
        }
        let after = stale_list(&self.live);
        stats.stale = after.len() as u32;
        // A wheel on an interim collider at the current version stands on the
        // new surface (FATE-133), so it does not count here.
        stats.stale_under_wheels = after
            .iter()
            .filter(|s| !s.0)
            .filter(|s| {
                self.live.get(&s.2).map(|l| l.version) != version(&s.2).map(|v| v | INTERIM)
            })
            .count() as u32;
        stats.interim = self
            .live
            .values()
            .filter(|l| l.version & INTERIM != 0)
            .count() as u32;
        if let (Some(a), Some(z)) = (t0, now_ms()) {
            stats.ms = ((z - a) as f32 - stats.wait_ms).max(0.0);
        }
        self.history.push(stats);
        swapped.into_iter().map(|s| s.0).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::edit::Edit;
    use crate::source::FlatSource;
    use crate::tuning::ColliderBudget;
    use crate::voxel::{I64Vec3, Material};
    use fate_core::WorldPos;
    use fate_sim::{PhysicsWorld, QueryFilter, RapierWorld};

    fn setup() -> (WorldData, RapierWorld) {
        let mut w = WorldData::new(
            1,
            Box::new(FlatSource {
                height: 4.0,
                material: Material::Dirt,
            }),
        );
        for z in -5..5 {
            for x in -5..5 {
                for y in -1..1 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        (w, RapierWorld::new())
    }

    fn wheel(x: f32, z: f32) -> Focus {
        Focus {
            pos: Vec3::new(x, 4.4, z),
            wheel: true,
        }
    }

    #[test]
    fn prime_builds_colliders_that_rays_hit() {
        let (w, mut p) = setup();
        let mut m = ColliderManager::default();
        m.prime(&w, IVec3::ZERO, &[wheel(1.0, 1.0)], &mut p);
        // 48 m radius around (1, 4.4, 1): x and z chunks −3..3, the one layer
        // holding the surface.
        assert!(m.live.len() >= 30, "{}", m.live.len());
        p.step(&fate_sim::StepConfig::default(), &mut Vec::new());
        let hit = p
            .raycast(
                Vec3::new(3.0, 10.0, 3.0),
                Vec3::NEG_Y,
                20.0,
                QueryFilter::default(),
            )
            .expect("the ground is there");
        assert!((hit.point.y - 4.0).abs() < 0.02, "{:?}", hit.point);
    }

    #[test]
    fn rebuilds_respect_the_budget_and_wheels_go_first() {
        let (mut w, mut p) = setup();
        // The normal budget alone (urgent swaps tested below).
        let mut m = urgent(0);
        let focus = [
            wheel(1.0, 1.0),
            Focus {
                pos: Vec3::new(-30.0, 4.4, -30.0),
                wheel: false,
            },
        ];
        m.prime(&w, IVec3::ZERO, &focus, &mut p);
        // Dig in six places, one under the wheel.
        for (x, z) in [
            (-40.0, -20.0),
            (-20.0, 30.0),
            (20.0, -30.0),
            (30.0, 30.0),
            (-30.0, -38.0),
            (1.0, 1.0),
        ] {
            w.apply(&Edit::shovel(WorldPos::new(
                I64Vec3::ZERO,
                Vec3::new(x, 4.0, z),
            )));
        }
        // The dig under the wheel dirties the four chunks the wheel touches.
        // Tick 1 picks two of them (their meshes build on the pool), tick 2
        // swaps them in and picks the other two, tick 3 swaps those.
        let first = m.update(1, &w, IVec3::ZERO, &focus, &mut p);
        assert!(
            first.is_empty(),
            "deterministic mode swaps a tick after picking"
        );
        let second = m.update(2, &w, IVec3::ZERO, &focus, &mut p);
        assert_eq!(second.len(), 2);
        assert!(
            second
                .iter()
                .all(|c| (-1..=0).contains(&c.x) && (-1..=0).contains(&c.z)),
            "the chunks under the wheel go first: {second:?}"
        );
        let third = m.update(3, &w, IVec3::ZERO, &focus, &mut p);
        assert_eq!(third.len(), 2);
        assert_eq!(
            m.history[2].stale_under_wheels, 0,
            "wheels on fresh geometry after three ticks"
        );
        let mut ticks = 3;
        while m.history.last().unwrap().stale > 0 {
            ticks += 1;
            let s = m.update(ticks, &w, IVec3::ZERO, &focus, &mut p);
            assert!(s.len() <= 2);
        }
        assert!(m.history.iter().all(|h| h.rebuilds <= 2));
        assert_eq!(
            m.log.len(),
            m.history
                .iter()
                .map(|h| (h.rebuilds + h.urgent) as usize)
                .sum::<usize>()
        );
    }

    fn urgent(n: u32) -> ColliderManager {
        ColliderManager::new(ColliderBudget {
            urgent_per_tick: n,
            ..EditTuning::builtin().colliders
        })
    }

    fn ground_y_at(p: &mut RapierWorld, x: f32, z: f32) -> f32 {
        p.step(&fate_sim::StepConfig::default(), &mut Vec::new());
        p.raycast(
            Vec3::new(x, 12.0, z),
            Vec3::NEG_Y,
            30.0,
            QueryFilter::default(),
        )
        .expect("ground")
        .point
        .y
    }

    #[test]
    fn urgent_swaps_put_a_wheel_on_the_dug_surface_in_the_same_tick() {
        // FATE-133: the dig under the wheel dirties the four chunks the wheel
        // touches; all four are swapped before this tick's physics step.
        let (mut w, mut p) = setup();
        let mut m = urgent(4);
        let focus = [wheel(1.0, 1.0)];
        m.prime(&w, IVec3::ZERO, &focus, &mut p);
        w.apply(&Edit::shovel(WorldPos::new(
            I64Vec3::ZERO,
            Vec3::new(1.0, 4.0, 1.0),
        )));
        let swapped = m.update(1, &w, IVec3::ZERO, &focus, &mut p);
        assert_eq!(swapped.len(), 4, "{swapped:?}");
        let h = m.history[0];
        assert_eq!((h.urgent, h.urgent_over, h.stale_under_wheels), (4, 0, 0));
        // The ray finds the bottom of the 1 m hole, not the old ground.
        assert!(ground_y_at(&mut p, 1.0, 1.0) < 3.2);
        // Off, the same dig waits a tick and the wheel is on the old surface
        // meanwhile.
        let (mut w, mut p) = setup();
        let mut m = urgent(0);
        m.prime(&w, IVec3::ZERO, &focus, &mut p);
        w.apply(&Edit::shovel(WorldPos::new(
            I64Vec3::ZERO,
            Vec3::new(1.0, 4.0, 1.0),
        )));
        assert!(m.update(1, &w, IVec3::ZERO, &focus, &mut p).is_empty());
        assert!(m.history[0].stale_under_wheels > 0);
        assert!((ground_y_at(&mut p, 1.0, 1.0) - 4.0).abs() < 0.05);
    }

    #[test]
    fn a_crater_past_the_cap_swaps_the_nearest_chunks_and_reports_the_rest() {
        let (mut w, mut p) = setup();
        // A cap of 2 against the four chunks a wheel on a chunk corner
        // touches (one wheel reaches at most four within 3 m; a vehicle's
        // four wheels reach more).
        let mut m = urgent(2);
        let focus = [wheel(1.0, 1.0)];
        m.prime(&w, IVec3::ZERO, &focus, &mut p);
        // A 9 m crater next to the wheel dirties all four.
        w.apply(&Edit::sphere(
            WorldPos::new(I64Vec3::ZERO, Vec3::new(6.0, 4.0, 6.0)),
            9.0,
            crate::edit::EditOp::Remove,
            Material::Air,
        ));
        let swapped = m.update(1, &w, IVec3::ZERO, &focus, &mut p);
        let h = m.history[0];
        assert_eq!((h.urgent, h.urgent_over), (2, 2), "{h:?}");
        // The chunks swapped are those nearest the wheel.
        let d = |c: &ChunkCoord| chunk_distance(*c, IVec3::ZERO, focus[0].pos);
        let worst_swapped = swapped.iter().map(d).fold(0.0, f32::max);
        let stale_near: Vec<ChunkCoord> = m
            .live
            .iter()
            .filter(|(c, l)| {
                Some(l.version) != input_version(&w, **c)
                    && Some(l.version) != input_version(&w, **c).map(|v| v | INTERIM)
                    && d(c) <= 3.0
            })
            .map(|(c, _)| *c)
            .collect();
        assert!(
            stale_near.iter().all(|c| d(c) >= worst_swapped),
            "{stale_near:?}"
        );
    }

    #[test]
    fn an_interim_collider_in_a_tunnel_takes_the_floor_under_the_wheel() {
        // Solid ground to 12 m with a tunnel 3 m high from 4 m; a wheel on the
        // tunnel floor. The interim heightfield scans down from just above the
        // wheel, so it holds the floor, not the hill top 8 m above.
        let mut w = WorldData::new(
            1,
            Box::new(FlatSource {
                height: 12.0,
                material: Material::Rock,
            }),
        );
        for z in -5..5 {
            for x in -5..5 {
                for y in -1..1 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        let mut p = RapierWorld::new();
        let mut m = urgent(4);
        w.apply(&Edit {
            brush: crate::edit::Brush::Box,
            size: Vec3::new(12.0, 1.5, 2.0),
            ..Edit::sphere(
                WorldPos::new(I64Vec3::ZERO, Vec3::new(8.0, 5.5, 8.0)),
                1.0,
                crate::edit::EditOp::Remove,
                Material::Air,
            )
        });
        let focus = [Focus {
            pos: Vec3::new(8.0, 4.4, 8.0),
            wheel: true,
        }];
        m.prime(&w, IVec3::ZERO, &focus, &mut p);
        // A dig in the floor under the wheel: the urgent swap is interim.
        w.apply(&Edit::shovel(WorldPos::new(
            I64Vec3::ZERO,
            Vec3::new(8.0, 4.0, 8.0),
        )));
        m.update(1, &w, IVec3::ZERO, &focus, &mut p);
        assert_eq!(m.history[0].urgent, 1);
        assert!(m.log[0].version & INTERIM != 0);
        p.step(&fate_sim::StepConfig::default(), &mut Vec::new());
        let floor = p
            .raycast(
                Vec3::new(8.0, 6.5, 8.0),
                Vec3::NEG_Y,
                10.0,
                QueryFilter::default(),
            )
            .expect("the tunnel floor")
            .point
            .y;
        assert!((2.9..3.2).contains(&floor), "floor {floor}");
        // The next tick's normal path brings the exact mesh (picked now,
        // swapped a tick later).
        m.update(2, &w, IVec3::ZERO, &focus, &mut p);
        m.update(3, &w, IVec3::ZERO, &focus, &mut p);
        assert_eq!(m.history.last().unwrap().interim, 0);
    }

    #[test]
    fn follow_mode_replays_urgent_swaps() {
        let run = |mode: SwapMode| {
            let (mut w, mut p) = setup();
            let mut m = urgent(4);
            m.mode = mode;
            let focus = [wheel(1.0, 1.0)];
            m.prime(&w, IVec3::ZERO, &focus, &mut p);
            for t in 1..30u32 {
                if t % 4 == 0 {
                    let x = t as f32 * 0.3 - 3.0;
                    w.apply(&Edit::shovel(WorldPos::new(
                        I64Vec3::ZERO,
                        Vec3::new(x, 4.0, 1.0),
                    )));
                }
                m.update(t, &w, IVec3::ZERO, &focus, &mut p);
            }
            (
                m.log.clone(),
                p.state_hash(),
                m.history.iter().map(|h| h.urgent).sum::<u32>(),
            )
        };
        let (log, hash, n) = run(SwapMode::Deterministic);
        assert!(n > 0);
        let (log2, hash2, _) = run(SwapMode::Follow(log.clone()));
        assert_eq!(log, log2);
        assert_eq!(hash, hash2);
    }

    #[test]
    fn colliders_far_from_bodies_are_freed() {
        let (w, mut p) = setup();
        let mut m = ColliderManager::default();
        m.prime(&w, IVec3::ZERO, &[wheel(-60.0, 0.0)], &mut p);
        let before = m.live.len();
        m.update(1, &w, IVec3::ZERO, &[wheel(60.0, 0.0)], &mut p);
        assert!(m.history[0].freed > 0);
        assert!(m.live.len() < before + 2 && m.live.keys().all(|c| c.x >= 0));
    }

    #[test]
    fn follow_mode_replays_the_log() {
        let run = |mode: SwapMode| {
            let (mut w, mut p) = setup();
            let mut m = ColliderManager {
                mode,
                ..Default::default()
            };
            let focus = [wheel(1.0, 1.0)];
            m.prime(&w, IVec3::ZERO, &focus, &mut p);
            for t in 1..40u32 {
                if t % 5 == 0 {
                    let x = t as f32 * 0.7 - 10.0;
                    w.apply(&Edit::shovel(WorldPos::new(
                        I64Vec3::ZERO,
                        Vec3::new(x, 4.0, 2.0),
                    )));
                }
                m.update(t, &w, IVec3::ZERO, &focus, &mut p);
            }
            (m.log.clone(), p.state_hash())
        };
        let (log, hash) = run(SwapMode::Live);
        let (log2, hash2) = run(SwapMode::Follow(log.clone()));
        assert_eq!(log, log2);
        assert_eq!(hash, hash2);
    }
}
