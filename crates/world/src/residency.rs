//! Chunk residency (FATE-26, spec 06b §5): which chunks to keep loaded around
//! the focus, at which LOD, and which to evict.
//!
//! The wanted set is a quadtree over chunk columns. Start from LOD 2 columns
//! (64 m) within the outer ring, or from LOD 3 columns (128 m) when the far
//! ring is split at [`ResidencyConfig::lod3_from_m`] (FATE-128), splitting
//! those into LOD 2 inside it; split a column into its four LOD 1 children
//! while it is nearer than the middle ring, and those into LOD 0 children
//! while nearer than the inner ring. Distance is horizontal, from the focus
//! to the nearest point of the column. The result tiles the ground with no
//! overlaps or gaps. Each column then loads only the layers its
//! [`ChunkSource::surface_layers`](crate::ChunkSource::surface_layers) says can hold the surface. LOD 0 columns
//! within `sync_m` of the focus also load the cave layers under them
//! ([`ChunkSource::deep_layers`](crate::ChunkSource::deep_layers), FATE-133), outside the cap.
//!
//! Chunks that leave the wanted set stay cached until the resident count
//! passes the cap (plus the cave layers wanted); then the least recently
//! wanted go first (LRU).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::sync::OnceLock;

use serde::Deserialize;

use fate_core::{CHUNK_SIZE, Slice, WorldPos};

use crate::voxel::{ChunkCoord, I64Vec3, MAX_LOD};
use crate::world_data::WorldData;

/// Residency settings. Defaults are `data/residency.ron` (06b §5, FATE-128).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ResidencyConfig {
    /// Outer radius, metres, of LOD 0, 1 and the far ring (LOD 2, or LOD 2
    /// and 3 when split by [`lod3_from_m`](Self::lod3_from_m)).
    pub rings: [f32; 3],
    /// FATE-128: the far ring is drawn as LOD 2 out to here and LOD 3 (4 m
    /// cells) beyond. Only when it lies between the middle and the far ring;
    /// `None` draws LOD 2 out to the far ring. The wanted set (what loads
    /// for the simulation, counts towards the cap and is evicted) is LOD 2
    /// out to the far ring either way, so the split never reaches the
    /// simulation: the LOD 3 chunks are extras for drawing.
    pub lod3_from_m: Option<f32>,
    /// Most chunks kept loaded.
    pub cap: usize,
    /// Chunks whose column lies within this distance of the focus are always
    /// loaded at once, m (FATE-124). It covers what physics reads (the
    /// collider ring, its margin, the neighbour chunks collider meshes need,
    /// and [`REFRESH_M`]), so the simulation never depends on how fast the
    /// rest loads.
    pub sync_m: f32,
    /// Most chunks beyond [`sync_m`](Self::sync_m) generated per
    /// [`Residency::update`], nearest first.
    pub loads_per_update: usize,
    /// Optional time budget for the chunks beyond `sync_m`: a clock in ms and
    /// the budget per update (the web client uses it so slow devices stay
    /// smooth). Those chunks only feed rendering, so a clock here cannot
    /// change the simulation.
    pub far_budget: Option<(fn() -> f64, f32)>,
    /// Build far chunks (beyond `sync_m`) asynchronously on
    /// [`fate_core::JobPool::global`] instead of inline on the main thread.
    /// Used on the threaded web build (`+atomics`) where the main thread
    /// cannot block on workers; off natively and in deterministic runs.
    pub async_far: bool,
}

/// `data/residency.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
struct ResidencyFile {
    version: u32,
    rings: [f32; 3],
    lod3_from_m: Option<f32>,
    cap: usize,
    sync_m: f32,
    loads_per_update: usize,
    #[serde(default)]
    client_budget_ms: ClientBudget,
}

/// A client's streaming budget per platform, ms (FATE-128).
#[derive(Copy, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClientBudget {
    /// Desktop clients.
    pub native: f32,
    /// The browser.
    pub web: f32,
}

impl Default for ClientBudget {
    fn default() -> Self {
        Self {
            native: 3.0,
            web: 2.0,
        }
    }
}

/// The clients' streaming budgets from `data/residency.ron` (FATE-128).
pub fn client_budget() -> ClientBudget {
    residency_file().client_budget_ms
}

fn residency_file() -> &'static ResidencyFile {
    static F: OnceLock<ResidencyFile> = OnceLock::new();
    F.get_or_init(|| {
        let f: ResidencyFile = ron::from_str(include_str!("../../../data/residency.ron"))
            .expect("data/residency.ron is valid");
        assert_eq!(f.version, 1, "data/residency.ron: unsupported version");
        f
    })
}

impl Default for ResidencyConfig {
    fn default() -> Self {
        let f = residency_file();
        Self {
            rings: f.rings,
            lod3_from_m: f.lod3_from_m,
            cap: f.cap,
            sync_m: f.sync_m,
            loads_per_update: f.loads_per_update,
            far_budget: None,
            async_far: cfg!(all(target_arch = "wasm32", target_feature = "atomics")),
        }
    }
}

impl ResidencyConfig {
    /// The coarsest LOD drawn: 3 when the far ring is split, else 2.
    pub fn top_lod(&self) -> u8 {
        match self.lod3_from_m {
            Some(d) if d > self.rings[1] && d < self.rings[2] => 3,
            _ => 2,
        }
    }

    /// Outer radius, m, of LOD `lod`'s ring, drawn (`split`) or wanted.
    pub fn ring(&self, lod: u8, split: bool) -> f32 {
        match (lod, split && self.top_lod() == 3) {
            (0 | 1, _) => self.rings[lod as usize],
            (2, true) => self.lod3_from_m.unwrap_or(self.rings[2]),
            _ => self.rings[2],
        }
    }
}

/// A column's layers: with what lies under the surface (caves) when
/// `near`, else the surface alone (FATE-133).
fn layers_of(world: &WorldData, x: i64, z: i64, lod: u8, near: bool) -> (i64, i64) {
    if near {
        world.source().deep_layers(x, z, lod)
    } else {
        world.source().surface_layers(x, z, lod)
    }
}

/// The generator's time for column layers in one budgeted refresh
/// (FATE-128). Only the time spent asking the generator counts, not the
/// walk over cached columns before it: counting that used the slice up
/// before the first far column, so new far columns never came in.
struct LayerSlice {
    clock: fn() -> f64,
    deadline: f64,
}

impl LayerSlice {
    fn new((clock, ms): (fn() -> f64, f32)) -> Self {
        Self {
            clock,
            deadline: clock() + f64::from(ms),
        }
    }

    fn from_start((clock, ms): (fn() -> f64, f32), t0: f64) -> Self {
        Self {
            clock,
            deadline: t0 + f64::from(ms),
        }
    }

    /// The column's layers, or `None` once the slice is used up.
    fn layers(
        &mut self,
        world: &WorldData,
        x: i64,
        z: i64,
        lod: u8,
        near: bool,
    ) -> Option<(i64, i64)> {
        if (self.clock)() >= self.deadline {
            return None;
        }
        Some(layers_of(world, x, z, lod, near))
    }
}

/// Most LOD 3 extras (FATE-128) loaded per update: about 2 ms on the job
/// pool natively, so a refresh never stalls a frame.
pub const EXTRA_LOADS_PER_UPDATE: usize = 16;

/// How far the focus may move, in metres, before [`Residency::update`]
/// recomputes the wanted set.
pub const REFRESH_M: f32 = 4.0;

/// What one [`Residency::update`] did.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct ResidencyStats {
    /// Chunks in the wanted set.
    pub wanted: usize,
    /// Chunks generated this update.
    pub loaded: usize,
    /// Chunks evicted this update.
    pub evicted: usize,
    /// Wanted chunks still waiting to load.
    pub pending: usize,
}

/// Background far-chunk builds in flight (only used when `async_far` is true).
#[derive(Default)]
struct PendingFar(std::sync::Mutex<Vec<(ChunkCoord, fate_core::JobHandle<crate::Chunk>)>>);

impl Clone for PendingFar {
    fn clone(&self) -> Self {
        Self(std::sync::Mutex::new(Vec::new()))
    }
}

impl std::fmt::Debug for PendingFar {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let len = self.0.lock().map(|g| g.len()).unwrap_or(0);
        f.debug_tuple("PendingFar").field(&len).finish()
    }
}

/// Tracks the wanted set and recency.
#[derive(Clone, Debug, Default)]
pub struct Residency {
    /// Settings.
    pub config: ResidencyConfig,
    last_wanted: BTreeMap<ChunkCoord, u64>,
    wanted: Vec<ChunkCoord>,
    generation: u64,
    /// Focus of the last wanted-set computation and whether loads were left.
    last: Option<(WorldPos, bool)>,
    /// Each column's surface layers, from the generator (FATE-131): the
    /// wanted set asks for thousands every 4 m of travel, which cost up to
    /// 46 ms a refresh. Only columns the last refresh wanted or drew are kept.
    layers: BTreeMap<(i64, i64, u8, bool), (i64, i64)>,
    /// Cave layers in the wanted set (FATE-133): loaded on top of the cap.
    deep: usize,
    /// FATE-128: the draw set, where the far ring is split at
    /// `lod3_from_m` (the same as `wanted` when it is not).
    drawn: Vec<ChunkCoord>,
    /// Its LOD 3 chunks: loaded for drawing only, on top of the cap, after
    /// the wanted set's loads, and never read by the simulation.
    extra: Vec<ChunkCoord>,
    /// The columns whose layers a budgeted refresh left for later
    /// (FATE-128). Later updates work them out within their budgets, and
    /// refresh once they are all in.
    layers_pending: Vec<(i64, i64, u8, bool)>,
    /// The cached columns the last wanted-set walk did not reach, for the
    /// draw set to take what it draws from (FATE-128).
    layers_spare: BTreeMap<(i64, i64, u8, bool), (i64, i64)>,
    /// Where the client's camera looks, flat (FATE-128): far loads in view
    /// go first. Rendering only; `None` loads nearest first.
    pub view_dir: Option<fate_core::Vec2>,
    /// Far chunks currently generating on the background job pool.
    pending_far: PendingFar,
}

/// How far [`Residency::update_sync_sliced`] has got.
#[derive(Debug, Default)]
pub struct SyncLoad {
    cols: Option<Vec<(f32, i64, i64, u8)>>,
    /// The next column whose layers are asked for, and the surface chunks of
    /// those before it, which the cap counts.
    next: usize,
    surface: usize,
    /// The chunks left to load.
    near: Option<VecDeque<ChunkCoord>>,
}

/// Horizontal distance from `focus` (metres, relative to the column origin
/// frame) to the nearest point of a square column.
fn column_distance(fx: f32, fz: f32, x0: f32, z0: f32, size: f32) -> f32 {
    let dx = (x0 - fx).max(0.0).max(fx - (x0 + size));
    let dz = (z0 - fz).max(0.0).max(fz - (z0 + size));
    (dx * dx + dz * dz).sqrt()
}

impl Residency {
    /// A manager with `config`.
    pub fn new(config: ResidencyConfig) -> Self {
        Self {
            config,
            ..Self::default()
        }
    }

    /// The wanted chunks around `focus`, nearest first.
    pub fn wanted_set(&self, world: &WorldData, focus: WorldPos) -> Vec<ChunkCoord> {
        self.wanted_columns(focus, |x, z, lod, near, _| {
            Some(layers_of(world, x, z, lod, near))
        })
        .0
    }

    /// Most chunks kept loaded now: the cap, plus the cave layers under the
    /// focus, which never push the far rings out (FATE-133).
    pub fn limit(&self) -> usize {
        self.config
            .cap
            .saturating_add(self.deep)
            .saturating_add(self.extra.len())
    }

    /// Whether more of the simulation's chunks are loaded than the cap
    /// (plus cave layers) allows: the draw set's LOD 3 extras (FATE-128)
    /// never count.
    fn over_cap(&self, world: &WorldData) -> bool {
        let extras = if self.extra.is_empty() {
            0
        } else {
            world.chunks().filter(|(c, _)| c.lod == 3).count()
        };
        world.loaded() - extras > self.config.cap.saturating_add(self.deep)
    }

    /// Drops the cached column layers (FATE-133): call it when the source
    /// changes what it makes, as when a saved world sets its generator
    /// version and a version 1 world loads no deeper for caves.
    pub fn forget_layers(&mut self) {
        self.layers.clear();
    }

    /// [`Self::wanted_set`] with the column layers cached across updates.
    /// The layers come from the generator alone, so the result is the same.
    fn wanted_set_cached(
        &mut self,
        world: &WorldData,
        focus: WorldPos,
        t0: Option<f64>,
    ) -> (Vec<ChunkCoord>, usize) {
        let mut cache = std::mem::take(&mut self.layers);
        let mut kept = BTreeMap::new();
        // With a time budget (the clients, FATE-128), the layers of columns
        // beyond the synchronous ring that are not cached yet are worked
        // out only while the shared update deadline allows ([`LayerSlice`]);
        // the rest wait for the next refresh. Without one (headless, the
        // server) every column is, as before.
        let mut slice = self.config.far_budget.map(|b| match t0 {
            Some(t) => LayerSlice::from_start(b, t),
            None => LayerSlice::new(b),
        });
        let sync = self.config.sync_m;
        let mut deferred = Vec::new();
        let out = self.wanted_columns(focus, |x, z, lod, near, d| {
            let key = (x, z, lod, near);
            let v = match cache.remove(&key) {
                Some(v) => v,
                None => match slice.as_mut().filter(|_| d > sync) {
                    Some(slice) => match slice.layers(world, x, z, lod, near) {
                        Some(v) => v,
                        None => {
                            deferred.push(key);
                            return None;
                        }
                    },
                    None => layers_of(world, x, z, lod, near),
                },
            };
            kept.insert(key, v);
            Some(v)
        });
        // The columns not walked stay for the draw set ([`Self::draw_set`]),
        // which keeps those it draws: the wanted set never asks for LOD 3
        // columns or the LOD 2 ones past its cap, and asking the generator
        // for every one again each refresh cost the web client 13 ms every
        // 4 m (FATE-128).
        self.layers = kept;
        self.layers_spare = cache;
        self.layers_pending = deferred;
        out
    }

    /// The wanted set, with `layers(x, z, lod, deep)` giving a column's
    /// layers, and how many of them are cave layers. LOD 0 columns within
    /// [`ResidencyConfig::sync_m`] also want what lies under the surface
    /// ([`ChunkSource::deep_layers`](crate::ChunkSource::deep_layers)); those layers do not count towards
    /// the cap, so caves never push the far rings out (FATE-133).
    fn wanted_columns(
        &self,
        focus: WorldPos,
        mut layers: impl FnMut(i64, i64, u8, bool, f32) -> Option<(i64, i64)>,
    ) -> (Vec<ChunkCoord>, usize) {
        let cols = self.columns(focus, false);
        let sync = self.config.sync_m;
        let mut out = Vec::new();
        let (mut surface, mut deep) = (0, 0);
        'cols: for (d, x, z, lod) in cols {
            if surface == self.config.cap {
                break;
            }
            // A column whose layers are not known yet (a budgeted refresh,
            // FATE-128) waits for a later refresh. It counts as one surface
            // chunk towards the cap, so the walk stops about where it will
            // when it is in, not at columns past the cap.
            let Some((lo, hi)) = layers(x, z, lod, false, d) else {
                surface += 1;
                continue;
            };
            if lod == 0 && d <= sync {
                let (dlo, _) = layers(x, z, lod, true, d).unwrap_or((lo, lo));
                for y in dlo..lo {
                    out.push(ChunkCoord::at_lod(x, y, z, lod));
                    deep += 1;
                }
            }
            for y in lo..=hi {
                if surface == self.config.cap {
                    break 'cols;
                }
                out.push(ChunkCoord::at_lod(x, y, z, lod));
                surface += 1;
            }
        }
        (out, deep)
    }

    /// The columns within the rings around `focus`, nearest first: distance,
    /// x, z and LOD. `split`: the draw set's, with the far ring split at
    /// `lod3_from_m`; else the wanted set's.
    fn columns(&self, focus: WorldPos, split: bool) -> Vec<(f32, i64, i64, u8)> {
        // Work relative to the focus chunk, so distances stay small floats.
        let base = focus.chunk;
        let fx = focus.local.x;
        let fz = focus.local.z;
        let top = if split { self.config.top_lod() } else { 2 };
        debug_assert!(top <= MAX_LOD);
        let top_size = CHUNK_SIZE * (1u32 << top) as f32;
        let r = self.config.ring(top, split);
        let reach = (r / top_size).ceil() as i64 + 1;
        let tb = ChunkCoord::containing(base, top);
        let mut cols: Vec<(f32, i64, i64, u8)> = Vec::new();
        let mut stack: Vec<(i64, i64, u8)> = Vec::new();
        for dz in -reach..=reach {
            for dx in -reach..=reach {
                stack.push((tb.x + dx, tb.z + dz, top));
            }
        }
        while let Some((x, z, lod)) = stack.pop() {
            let c = ChunkCoord::at_lod(x, 0, z, lod);
            let size = c.size();
            let m = c.min_lod0() - I64Vec3::new(base.x, 0, base.z);
            let d = column_distance(
                fx,
                fz,
                m.x as f32 * CHUNK_SIZE,
                m.z as f32 * CHUNK_SIZE,
                size,
            );
            if d > self.config.ring(lod, split) && lod == top {
                continue;
            }
            if lod > 0 && d < self.config.ring(lod - 1, split) {
                for (cx, cz) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    stack.push((x * 2 + cx, z * 2 + cz, lod - 1));
                }
                continue;
            }
            cols.push((d, x, z, lod));
        }
        cols.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then((a.3, a.1, a.2).cmp(&(b.3, b.1, b.2)))
        });
        cols
    }

    /// The chunks the last update wanted for the simulation, nearest first.
    pub fn wanted(&self) -> &[ChunkCoord] {
        &self.wanted
    }

    /// The chunks to draw, nearest first (FATE-128): the wanted set, with
    /// the far ring as LOD 3 beyond `lod3_from_m` when it is split.
    /// Renderers draw the loaded ones among these.
    pub fn drawn(&self) -> &[ChunkCoord] {
        if self.extra.is_empty() && self.drawn.is_empty() {
            &self.wanted
        } else {
            &self.drawn
        }
    }

    /// The draw set around `focus` and its LOD 3 chunks (FATE-128), with
    /// the column layers from the cache (or the generator). With a time
    /// budget, columns not cached yet are worked out only within a
    /// [`LayerSlice`] of their own, and the rest wait for the next refresh,
    /// as in [`Self::wanted_set_cached`]. Only the LOD 3 columns drawn stay
    /// cached.
    fn draw_set(&mut self, world: &WorldData, focus: WorldPos, t0: Option<f64>) {
        self.drawn.clear();
        self.extra.clear();
        let mut spare = std::mem::take(&mut self.layers_spare);
        if self.config.top_lod() == 3 {
            self.draw_columns(world, focus, &mut spare, t0);
        }
        // A refresh that left columns for later keeps every cached column
        // until one finishes: the next walk may reach farther.
        if !self.layers_pending.is_empty() {
            for (k, v) in spare {
                self.layers.entry(k).or_insert(v);
            }
        }
    }

    fn draw_columns(
        &mut self,
        world: &WorldData,
        focus: WorldPos,
        spare: &mut BTreeMap<(i64, i64, u8, bool), (i64, i64)>,
        t0: Option<f64>,
    ) {
        let mut slice = self.config.far_budget.map(|b| match t0 {
            Some(t) => LayerSlice::from_start(b, t),
            None => LayerSlice::new(b),
        });
        for (_, x, z, lod) in self.columns(focus, true) {
            let key = (x, z, lod, false);
            let (lo, hi) = match self
                .layers
                .get(&key)
                .copied()
                .or_else(|| spare.remove(&key))
            {
                Some(v) => v,
                None => match slice.as_mut() {
                    Some(slice) => match slice.layers(world, x, z, lod, false) {
                        Some(v) => v,
                        None => {
                            self.layers_pending.push(key);
                            continue;
                        }
                    },
                    None => layers_of(world, x, z, lod, false),
                },
            };
            self.layers.insert(key, (lo, hi));
            for y in lo..=hi {
                let c = ChunkCoord::at_lod(x, y, z, lod);
                self.drawn.push(c);
                if lod == 3 {
                    self.extra.push(c);
                }
            }
        }
    }

    /// Works out the layers of the columns a refresh left for later, within
    /// the budget, into the cache. Returns whether they are all in.
    fn fill_pending_layers(&mut self, world: &WorldData, t0: Option<f64>) -> bool {
        let Some(budget) = self.config.far_budget else {
            self.layers_pending.clear();
            return true;
        };
        let mut slice = match t0 {
            Some(t) => LayerSlice::from_start(budget, t),
            None => LayerSlice::new(budget),
        };
        while let Some(&(x, z, lod, near)) = self.layers_pending.last() {
            let Some(v) = slice.layers(world, x, z, lod, near) else {
                return false;
            };
            self.layers.insert((x, z, lod, near), v);
            self.layers_pending.pop();
        }
        true
    }

    /// Polls any completed async far-chunk jobs and inserts them into `world`.
    fn drain_pending_far(&mut self, world: &mut WorldData) -> usize {
        let list = self.pending_far.0.get_mut().expect("pending_far");
        if list.is_empty() {
            return 0;
        }
        let mut inserted = 0;
        let mut i = 0;
        while i < list.len() {
            if let Some(chunk) = list[i].1.try_take() {
                let (c, _) = list.swap_remove(i);
                if !world.is_loaded(c) {
                    world.insert(c, chunk);
                    inserted += 1;
                }
            } else {
                i += 1;
            }
        }
        inserted
    }

    /// Spawns background far-chunk builds up to the pool's concurrency cap.
    /// Returns the number of jobs spawned.
    fn spawn_far_jobs(
        &mut self,
        world: &WorldData,
        picks: impl IntoIterator<Item = ChunkCoord>,
    ) -> usize {
        let cap = (fate_core::JobPool::global().threads().max(2) * 2).min(16);
        let list = self.pending_far.0.get_mut().expect("pending_far");
        let mut spawned = 0;
        for c in picks {
            if list.len() >= cap {
                break;
            }
            if world.is_loaded(c) || list.iter().any(|(coord, _)| *coord == c) {
                continue;
            }
            if let Some(h) = world.spawn_build(c) {
                list.push((c, h));
                spawned += 1;
            } else {
                break;
            }
        }
        spawned
    }

    /// Builds `picks` on the job pool and inserts them in order.
    fn build_insert(&self, world: &mut WorldData, picks: &[ChunkCoord]) {
        if picks.is_empty() {
            return;
        }
        let built = {
            let _p = fate_core::prof::span("residency build");
            let w: &WorldData = world;
            fate_core::JobPool::for_sync().scope_map(picks.len(), |i| w.build(picks[i]))
        };
        for (c, chunk) in picks.iter().zip(built) {
            world.insert(*c, chunk);
        }
    }

    /// Evicts the LOD 3 chunks no longer drawn and loads missing extras,
    /// nearest first, only once the wanted set is all in, so the
    /// simulation's loads never wait for them. At most
    /// [`EXTRA_LOADS_PER_UPDATE`] an update, built on the job pool like the
    /// far loads, and with a `far_budget` (the web) only while its clock
    /// allows, from `t0`.
    fn load_extras(&mut self, world: &mut WorldData, t0: Option<f64>) {
        let keep: BTreeSet<ChunkCoord> = self.extra.iter().copied().collect();
        let stale: Vec<ChunkCoord> = world
            .chunks()
            .map(|(c, _)| *c)
            .filter(|c| c.lod == 3 && !keep.contains(c))
            .collect();
        for c in stale {
            world.evict(c);
        }
        let picks: Vec<ChunkCoord> = self
            .extra
            .iter()
            .filter(|c| !world.is_loaded(**c))
            .take(EXTRA_LOADS_PER_UPDATE)
            .copied()
            .collect();
        if self.config.async_far && fate_core::jobs::THREADED && world.saved.is_none() {
            self.drain_pending_far(world);
            self.spawn_far_jobs(world, picks);
            return;
        }
        match (self.config.far_budget, t0) {
            (Some((clock, ms)), Some(t0)) => {
                for c in picks {
                    if clock() - t0 >= ms as f64 {
                        break;
                    }
                    world.load(c);
                }
            }
            _ => {
                let built = {
                    let w: &WorldData = world;
                    fate_core::JobPool::for_sync().scope_map(picks.len(), |i| w.build(picks[i]))
                };
                for (c, chunk) in picks.iter().zip(built) {
                    world.insert(*c, chunk);
                }
            }
        }
    }

    /// Recomputes the wanted set around `focus`, loads up to
    /// `loads_per_update` missing chunks (nearest first) and evicts least
    /// recently wanted chunks while more than `cap` are resident. Events go
    /// to the world's stream.
    ///
    /// The wanted set is only recomputed when the focus has moved more than
    /// [`REFRESH_M`] or loads were left over, so calling this every frame is
    /// cheap.
    pub fn update(&mut self, world: &mut WorldData, focus: WorldPos) -> ResidencyStats {
        self.update_inner(world, focus, true)
    }

    /// Like [`update`](Self::update), but loads only the chunks within
    /// [`ResidencyConfig::sync_m`] (FATE-124): scenes prime with it, so the
    /// first frame does not wait for the whole 1 km set, which then streams
    /// in through later updates. The wanted set, and so eviction order, is
    /// the same as a full update's.
    pub fn update_sync(&mut self, world: &mut WorldData, focus: WorldPos) -> ResidencyStats {
        self.update_inner(world, focus, false)
    }

    /// [`update_sync`](Self::update_sync) in slices, for a scene that loads
    /// behind a menu (FATE-65): the same chunks in the same order. Call it
    /// with the same `at` until it returns true, before any other update;
    /// `load` starts as the default.
    pub fn update_sync_sliced(
        &mut self,
        world: &mut WorldData,
        at: WorldPos,
        load: &mut SyncLoad,
        slice: &Slice,
    ) -> bool {
        // The columns' layers first: most of the wanted set's cost.
        let cols = load.cols.get_or_insert_with(|| self.columns(at, false));
        while load.surface < self.config.cap
            && let Some(&(d, x, z, lod)) = cols.get(load.next)
        {
            load.next += 1;
            let mut layers = |near| {
                *self
                    .layers
                    .entry((x, z, lod, near))
                    .or_insert_with(|| layers_of(world, x, z, lod, near))
            };
            let (lo, hi) = layers(false);
            if lod == 0 && d <= self.config.sync_m {
                layers(true);
            }
            load.surface += (hi - lo + 1).max(0) as usize;
            if slice.over() {
                return false;
            }
        }
        if load.near.is_none() {
            let (wanted, _) = self.wanted_set_cached(world, at, None);
            let near = wanted.into_iter().filter(|c| self.is_near(at, c));
            load.near = Some(near.collect());
            if slice.over() {
                return false;
            }
        }
        while let Some(c) = load.near.as_mut().and_then(VecDeque::pop_front) {
            world.load(c);
            if slice.over() {
                return false;
            }
        }
        // Everything is in: this only records it.
        self.update_sync(world, at);
        true
    }

    /// Whether `c`'s column is within [`ResidencyConfig::sync_m`] of `focus`.
    fn is_near(&self, focus: WorldPos, c: &ChunkCoord) -> bool {
        let m = c.min_lod0() - I64Vec3::new(focus.chunk.x, 0, focus.chunk.z);
        column_distance(
            focus.local.x,
            focus.local.z,
            m.x as f32 * CHUNK_SIZE,
            m.z as f32 * CHUNK_SIZE,
            c.size(),
        ) <= self.config.sync_m
    }

    fn update_inner(
        &mut self,
        world: &mut WorldData,
        focus: WorldPos,
        far: bool,
    ) -> ResidencyStats {
        let t0 = self.config.far_budget.map(|(clock, _)| clock());
        // The wanted set is recomputed only when the focus has moved more
        // than REFRESH_M since the last time, or the cap is exceeded. While
        // loads are pending the same list is worked through: recomputing
        // the 1 km set every update while a budgeted loader caught up cost
        // the web client most of each frame (FATE-124).
        // Columns a refresh left for later are worked out within the budget
        // without walking the whole set again, and the set is refreshed
        // once they are all in: retrying the refresh walked the 1 km set
        // every frame, as the web's few columns a frame came in (FATE-128).
        let retry = !self.layers_pending.is_empty() && self.fill_pending_layers(world, t0);
        // A refresh only to take the columns in is made where the one
        // that left them was: from the focus now, a little on, more columns
        // would come into range, and be left for later again.
        let (refresh, pending, walk_at) = match self.last {
            None => (true, false, focus),
            Some((at, pending)) => {
                let d = (focus.chunk - at.chunk).as_vec3() * CHUNK_SIZE + focus.local - at.local;
                let (a, b) = (d.length() > REFRESH_M, self.over_cap(world));
                (a || b || retry, pending, if a || b { focus } else { at })
            }
        };
        if !refresh && !pending {
            return ResidencyStats {
                wanted: self.wanted.len(),
                ..Default::default()
            };
        }
        let at = if refresh {
            self.generation += 1;
            let _p = fate_core::prof::span("residency wanted");
            (self.wanted, self.deep) = self.wanted_set_cached(world, walk_at, t0);
            for c in &self.wanted {
                self.last_wanted.insert(*c, self.generation);
            }
            self.draw_set(world, walk_at, t0);
            // Nearest first: the list is taken from its end.
            self.layers_pending.reverse();
            walk_at
        } else {
            self.last.map_or(focus, |(at, _)| at)
        };
        let mut stats = ResidencyStats {
            wanted: self.wanted.len(),
            ..Default::default()
        };
        let sync_m = self.config.sync_m;
        let near = |c: &ChunkCoord| {
            let m = c.min_lod0() - I64Vec3::new(focus.chunk.x, 0, focus.chunk.z);
            column_distance(
                focus.local.x,
                focus.local.z,
                m.x as f32 * CHUNK_SIZE,
                m.z as f32 * CHUNK_SIZE,
                c.size(),
            ) <= sync_m
        };
        // Without a time budget (native), every chunk this update loads is
        // known up front: the synchronous ring, then the nearest
        // `loads_per_update` others. They are built in parallel, the
        // calling thread helping (FATE-131), and inserted in the same order
        // as one by one, so the loaded set and its events do not change.
        if self.config.far_budget.is_none() {
            let mut picks: Vec<ChunkCoord> = self
                .wanted
                .iter()
                .filter(|c| near(c) && !world.is_loaded(**c))
                .copied()
                .collect();
            let mut far_left = if far { self.config.loads_per_update } else { 0 };
            for c in &self.wanted {
                if near(c) || world.is_loaded(*c) {
                    continue;
                }
                if far_left == 0 {
                    stats.pending += 1;
                    continue;
                }
                far_left -= 1;
                picks.push(*c);
            }
            let built = {
                let _p = fate_core::prof::span("residency build");
                let w: &WorldData = world;
                fate_core::JobPool::for_sync().scope_map(picks.len(), |i| w.build(picks[i]))
            };
            let p = fate_core::prof::span("residency insert");
            for (c, chunk) in picks.iter().zip(built) {
                world.insert(*c, chunk);
            }
            drop(p);
            stats.loaded += picks.len();
            return self.finish(world, at, stats, far, t0);
        }
        // The synchronous ring first, whatever the budget, built on the
        // job pool (FATE-128).
        let ring: Vec<ChunkCoord> = self
            .wanted
            .iter()
            .filter(|c| near(c) && !world.is_loaded(**c))
            .copied()
            .collect();
        self.build_insert(world, &ring);
        stats.loaded += ring.len();
        // Then the rest within the count and time budgets: nearest first,
        // those in the camera's view ahead of those behind it, a batch the
        // job pool's size at a time.
        let mut far_picks: Vec<(f32, ChunkCoord)> = self
            .wanted
            .iter()
            .filter(|c| !world.is_loaded(**c))
            .map(|c| {
                let m = c.min_lod0() - I64Vec3::new(focus.chunk.x, 0, focus.chunk.z);
                let half = c.size() * 0.5;
                let to = fate_core::Vec2::new(
                    m.x as f32 * CHUNK_SIZE + half - focus.local.x,
                    m.z as f32 * CHUNK_SIZE + half - focus.local.z,
                );
                let d = to.length();
                let facing = self
                    .view_dir
                    .map_or(0.0, |v| (v.dot(to) / d.max(1e-3)).max(0.0));
                // Strongly prioritize LOD 0 chunks just ahead of `sync_m` so
                // fast driving preloads them before they enter the sync ring.
                let pre_sync = if c.lod == 0 && d <= sync_m + 64.0 {
                    0.35
                } else {
                    1.0
                };
                (d * pre_sync * (1.0 - 0.4 * facing), *c)
            })
            .collect();
        far_picks.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if self.config.async_far && fate_core::jobs::THREADED && world.saved.is_none() {
            stats.loaded += self.drain_pending_far(world);
            if far {
                self.spawn_far_jobs(world, far_picks.iter().map(|p| p.1));
            }
            stats.pending += far_picks
                .iter()
                .filter(|(_, c)| !world.is_loaded(*c))
                .count();
            return self.finish(world, at, stats, far, t0);
        }
        let batch = fate_core::JobPool::for_sync().threads().max(1);
        let mut far_loads = 0;
        let mut next = 0;
        while next < far_picks.len() {
            let over_time = match (self.config.far_budget, t0) {
                (Some((clock, ms)), Some(t0)) => clock() - t0 >= ms as f64,
                _ => false,
            };
            if !far || far_loads >= self.config.loads_per_update || over_time {
                break;
            }
            let n = batch
                .min(far_picks.len() - next)
                .min(self.config.loads_per_update - far_loads);
            let picks: Vec<ChunkCoord> = far_picks[next..next + n].iter().map(|p| p.1).collect();
            self.build_insert(world, &picks);
            next += n;
            far_loads += n;
            stats.loaded += n;
        }
        stats.pending += far_picks.len() - next;
        self.finish(world, at, stats, far, t0)
    }

    /// Records where the update was and whether loads were left, and evicts
    /// past the cap.
    fn finish(
        &mut self,
        world: &mut WorldData,
        at: WorldPos,
        mut stats: ResidencyStats,
        far: bool,
        t0: Option<f64>,
    ) -> ResidencyStats {
        // The draw set's LOD 3 extras (FATE-128), once the simulation's
        // chunks are all in. They never count towards the cap, and the
        // eviction below never looks at them, so the simulation's chunks
        // load and leave exactly as without them.
        if far && stats.pending == 0 && !self.extra.is_empty() {
            let _p = fate_core::prof::span("residency extras");
            self.load_extras(world, t0);
            let left = self.extra.iter().filter(|c| !world.is_loaded(**c)).count();
            self.last = Some((at, left > 0));
        } else {
            self.last = Some((at, stats.pending > 0));
        }
        let _p = fate_core::prof::span("residency evict");
        if self.over_cap(world) {
            let wanted: BTreeSet<ChunkCoord> = self.wanted.iter().copied().collect();
            let mut old: Vec<(u64, ChunkCoord)> = world
                .chunks()
                .map(|(c, _)| *c)
                .filter(|c| c.lod != 3 && !wanted.contains(c))
                .map(|c| (self.last_wanted.get(&c).copied().unwrap_or(0), c))
                .collect();
            old.sort();
            for (_, c) in old {
                if !self.over_cap(world) {
                    break;
                }
                world.evict(c);
                self.last_wanted.remove(&c);
                stats.evicted += 1;
            }
        }
        stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::FlatSource;
    use crate::voxel::Material;
    use crate::world_data::ChunkEvent;
    use fate_core::Vec3;

    fn flat() -> WorldData {
        WorldData::new(
            1,
            Box::new(FlatSource {
                height: 2.0,
                material: Material::Dirt,
            }),
        )
    }

    #[test]
    fn rings_tile_the_ground_without_overlap() {
        let w = flat();
        let r = Residency::default();
        let set = r.wanted_set(&w, WorldPos::new(I64Vec3::ZERO, Vec3::new(5.0, 0.0, 9.0)));
        // Mark every LOD 0 column each chunk column covers: each exactly once.
        // (A column may hold several layers.)
        let columns: BTreeSet<(i64, i64, u8)> = set.iter().map(|c| (c.x, c.z, c.lod)).collect();
        let mut cover: BTreeMap<(i64, i64), u8> = BTreeMap::new();
        for c in columns
            .iter()
            .map(|&(x, z, lod)| ChunkCoord::at_lod(x, 0, z, lod))
        {
            let n = 1i64 << c.lod;
            for dz in 0..n {
                for dx in 0..n {
                    *cover.entry((c.x * n + dx, c.z * n + dz)).or_default() += 1;
                }
            }
        }
        assert!(cover.values().all(|&k| k == 1), "overlap");
        // The inner ring is all LOD 0, and the far edge is LOD 2 (the draw
        // set's LOD 3 is in `lod3_only_past_its_ring`).
        assert!(columns.iter().filter(|c| c.2 == 0).count() >= 790);
        assert!(set.iter().any(|c| c.lod == 2));
        let lod_at = |x: i64, z: i64| {
            set.iter()
                .find(|c| c.lod == 0 && c.x == x && c.z == z)
                .is_some()
        };
        assert!(lod_at(0, 0) && lod_at(14, 0) && lod_at(-15, 3));
        assert!(set.len() <= 3000);
    }

    /// FATE-128: LOD 3 only in the far ring, past `lod3_from_m`; without
    /// the split, or with rings inside it, none at all, and the set is what
    /// it was before.
    #[test]
    fn lod3_only_past_its_ring() {
        let w = flat();
        let focus = WorldPos::new(I64Vec3::ZERO, Vec3::new(5.0, 0.0, 9.0));
        let mut r = Residency::new(ResidencyConfig {
            loads_per_update: usize::MAX,
            ..Default::default()
        });
        let from = r
            .config
            .lod3_from_m
            .expect("data/residency.ron splits the far ring");
        let mut w = w;
        r.update(&mut w, focus);
        // The wanted set never has LOD 3; the draw set has it past the split.
        assert!(r.wanted().iter().all(|c| c.lod <= 2));
        assert!(r.drawn().iter().any(|c| c.lod == 3));
        for c in r.drawn() {
            let size = c.size();
            let m = c.min_lod0().as_vec3() * CHUNK_SIZE;
            let d = column_distance(5.0, 9.0, m.x, m.z, size);
            match c.lod {
                3 => assert!(d >= from - 1e-3, "LOD 3 at {d} m"),
                // The children of a split LOD 3 column reach up to one
                // LOD 3 column (128 m, its diagonal) past the split.
                2 => assert!(d < from + 182.0, "LOD 2 at {d} m"),
                _ => {}
            }
        }
        // Fewer chunks drawn: four LOD 2 columns become one LOD 3 column.
        assert!(r.drawn().len() < r.wanted().len());
        let small = Residency::new(ResidencyConfig {
            rings: [64.0, 64.0, 64.0],
            ..Default::default()
        });
        assert!(small.wanted_set(&w, focus).iter().all(|c| c.lod <= 2));
    }

    /// FATE-128: the split never reaches the simulation. Walking the focus
    /// across the world with a small cap (so chunks are evicted), the
    /// simulation's chunks (LOD 0 to 2) load and leave exactly as without
    /// the split, update by update; the LOD 3 extras come on top.
    #[test]
    fn the_split_leaves_the_simulations_chunks_alone() {
        let config = ResidencyConfig {
            rings: [64.0, 128.0, 512.0],
            lod3_from_m: Some(256.0),
            cap: 400,
            loads_per_update: 40,
            ..Default::default()
        };
        let mut a = Residency::new(config);
        let mut b = Residency::new(ResidencyConfig {
            lod3_from_m: None,
            ..config
        });
        let (mut wa, mut wb) = (flat(), flat());
        let mut saw_extras = false;
        for step in 0..120 {
            let at = WorldPos::new(I64Vec3::ZERO, Vec3::new(step as f32 * 9.0, 0.0, 3.0));
            a.update(&mut wa, at);
            b.update(&mut wb, at);
            let sim = |w: &WorldData| -> Vec<ChunkCoord> {
                w.chunks().map(|(c, _)| *c).filter(|c| c.lod <= 2).collect()
            };
            assert_eq!(sim(&wa), sim(&wb), "step {step}");
            assert_eq!(a.wanted(), b.wanted(), "step {step}");
            saw_extras |= wa.chunks().any(|(c, _)| c.lod == 3);
        }
        assert!(saw_extras, "the LOD 3 extras loaded");
    }

    /// The LOD 3 extras never stall a frame: none while priming
    /// (`update_sync`), at most `EXTRA_LOADS_PER_UPDATE` an update.
    #[test]
    fn extras_load_a_few_at_a_time() {
        let mut w = flat();
        let focus = WorldPos::new(I64Vec3::ZERO, Vec3::new(5.0, 0.0, 9.0));
        let mut r = Residency::new(ResidencyConfig {
            loads_per_update: usize::MAX,
            ..Default::default()
        });
        r.update_sync(&mut w, focus);
        assert_eq!(w.chunks().filter(|(c, _)| c.lod == 3).count(), 0);
        let mut last = 0;
        for _ in 0..4 {
            r.update(&mut w, focus);
            let n = w.chunks().filter(|(c, _)| c.lod == 3).count();
            assert!(
                n - last <= EXTRA_LOADS_PER_UPDATE,
                "{} in one update",
                n - last
            );
            last = n;
        }
        assert!(last > 0, "the extras load in the end");
    }

    /// FATE-128: with a time budget, a refresh works out new columns'
    /// layers only while the clock allows, but always the synchronous
    /// ring's, so physics never waits; later updates fill in the rest.
    #[test]
    fn a_budgeted_refresh_defers_far_columns_but_not_the_ring() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static NOW: AtomicU64 = AtomicU64::new(0);
        // A clock that moves 0.25 ms each time it is read.
        fn clock() -> f64 {
            NOW.fetch_add(1, Ordering::Relaxed) as f64 * 0.25
        }
        let mut w = flat();
        let focus = WorldPos::new(I64Vec3::ZERO, Vec3::new(5.0, 0.0, 9.0));
        let mut r = Residency::new(ResidencyConfig {
            far_budget: Some((clock, 3.0)),
            ..Default::default()
        });
        r.update(&mut w, focus);
        let full = Residency::default().wanted_set(&w, focus).len();
        assert!(r.wanted().len() < full, "far columns deferred");
        // Every synchronous chunk is wanted and loaded at once.
        for c in Residency::default().wanted_set(&w, focus) {
            if r.is_near(focus, &c) {
                assert!(w.is_loaded(c), "{c:?} in the ring not loaded");
            }
        }
        for _ in 0..400 {
            r.update(&mut w, focus);
        }
        assert_eq!(r.wanted().len(), full, "the rest fills in");
        // And the draw set's far ring, in slices of its own.
        assert!(r.layers_pending.is_empty(), "the draw set fills in");
        let mut whole = Residency::default();
        whole.update(&mut flat(), focus);
        assert_eq!(r.drawn(), whole.drawn());
    }

    /// FATE-128: a refresh keeps the draw set's LOD 3 column layers, so
    /// moving on asks the generator only for the columns that came into
    /// range, not the whole far ring again.
    #[test]
    fn the_draw_sets_far_layers_stay_cached() {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static ASKED: AtomicUsize = AtomicUsize::new(0);
        struct Counting(FlatSource);
        impl crate::ChunkSource for Counting {
            fn chunk(&self, c: ChunkCoord) -> crate::Chunk {
                self.0.chunk(c)
            }
            fn surface_layers(&self, x: i64, z: i64, lod: u8) -> (i64, i64) {
                if lod == 3 {
                    ASKED.fetch_add(1, Ordering::Relaxed);
                }
                self.0.surface_layers(x, z, lod)
            }
        }
        let mut w = WorldData::new(
            1,
            Box::new(Counting(FlatSource {
                height: 2.0,
                material: Material::Dirt,
            })),
        );
        let mut r = Residency::default();
        assert_eq!(r.config.top_lod(), 3);
        let focus = WorldPos::new(I64Vec3::ZERO, Vec3::new(5.0, 0.0, 9.0));
        r.update(&mut w, focus);
        let first = ASKED.swap(0, Ordering::Relaxed);
        assert!(first > 0);
        let moved = WorldPos::new(I64Vec3::ZERO, Vec3::new(5.0 + 2.0 * REFRESH_M, 0.0, 9.0));
        r.update(&mut w, moved);
        let again = ASKED.load(Ordering::Relaxed);
        assert!(
            again < first / 10,
            "{first} LOD 3 columns, then {again} asked again"
        );
        // Only the LOD 3 columns drawn stay cached.
        let drawn: std::collections::BTreeSet<(i64, i64)> = r
            .drawn()
            .iter()
            .filter(|c| c.lod == 3)
            .map(|c| (c.x, c.z))
            .collect();
        assert_eq!(r.layers.keys().filter(|k| k.2 == 3).count(), drawn.len());
    }

    /// FATE-128: far chunks in the camera's view load before those behind.
    #[test]
    fn far_loads_in_view_go_first() {
        fn clock() -> f64 {
            0.0
        }
        let mut w = flat();
        let focus = WorldPos::new(I64Vec3::ZERO, Vec3::new(5.0, 0.0, 9.0));
        let mut r = Residency::new(ResidencyConfig {
            far_budget: Some((clock, 1e9)),
            loads_per_update: 200,
            ..Default::default()
        });
        r.view_dir = Some(fate_core::Vec2::X);
        r.update(&mut w, focus);
        let (mut ahead, mut behind) = (0, 0);
        for (c, _) in w.chunks() {
            let m = c.min_lod0().as_vec3() * CHUNK_SIZE;
            if (m.x - 5.0).abs() > 150.0 {
                if m.x > 5.0 {
                    ahead += 1;
                } else {
                    behind += 1;
                }
            }
        }
        assert!(ahead > behind, "{ahead} ahead, {behind} behind");
    }

    #[test]
    fn cap_and_lru_eviction() {
        let mut w = flat();
        let mut r = Residency::new(ResidencyConfig {
            rings: [48.0, 96.0, 192.0],
            cap: 120,
            loads_per_update: 10_000,
            ..Default::default()
        });
        let at = |x: i64| WorldPos::new(I64Vec3::new(x, 0, 0), Vec3::ZERO);
        let s = r.update(&mut w, at(0));
        assert!(s.loaded > 0 && s.loaded <= 120);
        let first = r.wanted().to_vec();
        w.drain_events();
        // Move far away: the old chunks become least recently used and go.
        let s = r.update(&mut w, at(200));
        assert!(s.evicted > 0);
        assert!(w.loaded() <= 120);
        let ev = w.drain_events();
        assert!(
            ev.iter()
                .any(|e| matches!(e, ChunkEvent::Evicted(c) if first.contains(c)))
        );
        assert!(ev.iter().any(|e| matches!(e, ChunkEvent::Loaded(_))));
        for c in r.wanted() {
            assert!(w.is_loaded(*c));
        }
    }

    #[test]
    fn loads_are_budgeted_nearest_first() {
        let mut w = flat();
        let mut r = Residency::new(ResidencyConfig {
            sync_m: 0.0,
            loads_per_update: 5,
            ..Default::default()
        });
        // The chunks touching the focus point are within 0 m; then 5 more.
        let base = r
            .clone()
            .update_sync(&mut flat(), WorldPos::default())
            .loaded;
        let s = r.update(&mut w, WorldPos::default());
        assert_eq!(s.loaded, base + 5);
        assert!(s.pending > 0);
        assert!(w.is_loaded(ChunkCoord::new(0, 0, 0)));
    }

    /// FATE-124: the synchronous ring loads whatever the far budget, so what
    /// physics reads never waits on the loader; `update_sync` loads only it.
    #[test]
    fn the_sync_ring_loads_whatever_the_budget() {
        let near = |r: &Residency, w: &WorldData, f: WorldPos| {
            r.wanted()
                .iter()
                .filter(|c| {
                    let m = c.min_lod0() - I64Vec3::new(f.chunk.x, 0, f.chunk.z);
                    column_distance(
                        f.local.x,
                        f.local.z,
                        m.x as f32 * CHUNK_SIZE,
                        m.z as f32 * CHUNK_SIZE,
                        c.size(),
                    ) <= r.config.sync_m
                })
                .all(|c| w.is_loaded(*c))
        };
        let mut w = flat();
        let mut r = Residency::new(ResidencyConfig {
            loads_per_update: 0,
            ..Default::default()
        });
        let f = WorldPos::new(I64Vec3::new(3, 0, -2), Vec3::new(5.0, 0.0, 9.0));
        let s = r.update(&mut w, f);
        assert!(near(&r, &w, f) && s.pending > 0, "{s:?}");
        let full = r.wanted().len();
        let mut w2 = flat();
        let mut r2 = Residency::default();
        let s2 = r2.update_sync(&mut w2, f);
        assert!(near(&r2, &w2, f));
        assert_eq!(s2.loaded, s.loaded);
        assert_eq!(r2.wanted().len(), full);
        // Later updates fill in the rest.
        while r2.update(&mut w2, f).pending > 0 {}
        assert!(r2.wanted().iter().all(|c| w2.is_loaded(*c)));
    }

    /// The far time budget stops loading once the clock passes it.
    #[test]
    fn the_far_time_budget_stops_loading() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static T: AtomicU64 = AtomicU64::new(0);
        // A clock that advances 1 ms per reading.
        fn clock() -> f64 {
            T.fetch_add(1, Ordering::Relaxed) as f64
        }
        let mut w = flat();
        let mut r = Residency::new(ResidencyConfig {
            sync_m: 0.0,
            loads_per_update: usize::MAX,
            far_budget: Some((clock, 3.0)),
            ..Default::default()
        });
        let base = r
            .clone()
            .update_sync(&mut flat(), WorldPos::default())
            .loaded;
        let s = r.update(&mut w, WorldPos::default());
        assert!(s.loaded <= base + 4, "{s:?} (sync ring {base})");
        assert!(s.pending > 0);
    }

    /// `async_far` spawns far chunk builds onto the background job pool and
    /// drains them over subsequent updates until the wanted set is complete.
    #[test]
    fn async_far_loads_all_wanted_chunks_without_blocking() {
        fn clock() -> f64 {
            0.0
        }
        let mut w = flat();
        let mut r = Residency::new(ResidencyConfig {
            rings: [32.0, 64.0, 128.0],
            lod3_from_m: None,
            sync_m: 16.0,
            loads_per_update: 64,
            far_budget: Some((clock, 2.0)),
            async_far: true,
            ..Default::default()
        });
        let focus = WorldPos::default();
        for _ in 0..2000 {
            let s = r.update(&mut w, focus);
            if s.pending == 0 {
                break;
            }
            std::thread::yield_now();
        }
        assert!(
            r.wanted().iter().all(|c| w.is_loaded(*c)),
            "all wanted chunks loaded via async_far"
        );
    }
}
