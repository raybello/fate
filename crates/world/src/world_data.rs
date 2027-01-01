//! [`WorldData`]: the loaded chunks, the edit log and the chunk event stream
//! (FATE-26, spec 06b §5).
//!
//! A world is a seed, a [`ChunkSource`] that turns the seed into terrain, and
//! the ordered edit list. Loading a chunk generates it and replays every edit
//! that overlaps it, so a chunk that is evicted and reloaded comes back
//! bit-identical, and so do the shared apron samples in both of its
//! neighbours: every sample position is computed from integer sample indices,
//! never from a chunk's float origin.

use std::collections::BTreeMap;
use std::sync::{Arc, Weak};

use fate_core::{Vec3, WorldPos};
use smallvec::SmallVec;

use crate::edit::{Edit, EditOp};
use crate::materials::MaterialTable;
use crate::voxel::{CHUNK, Chunk, ChunkCoord, I64Vec3, Material, dequantise, index, quantise};

/// Produces base terrain for a chunk. Must be a pure function of the source's
/// seed and the coordinate, identical on every platform.
pub trait ChunkSource: Send + Sync {
    /// The chunk at `coord`, before edits.
    fn chunk(&self, coord: ChunkCoord) -> Chunk;

    /// The chunk layers (y range, inclusive, in chunks of `lod`) that may hold
    /// the surface in the column of LOD `lod` chunks at `(x, z)`. The
    /// residency manager loads only these layers.
    fn surface_layers(&self, x: i64, z: i64, lod: u8) -> (i64, i64);

    /// [`Self::surface_layers`] plus the layers below that may hold caves
    /// (FATE-133). Residency loads these only near the focus, within its
    /// `sync_m`, where the player can dig and drive into them; farther out
    /// only the surface layers load, so caves never push the far rings out.
    fn deep_layers(&self, x: i64, z: i64, lod: u8) -> (i64, i64) {
        self.surface_layers(x, z, lod)
    }

    /// Makes the terrain of generator version `v` from now on (FATE-133): a
    /// saved world keeps the ground it was made with. Sources with a single
    /// version ignore it. Returns whether that changes the terrain it makes.
    fn set_gen_version(&mut self, _v: u32) -> bool {
        false
    }

    /// Which terrain this is (FATE-128), recorded in a new world's header
    /// ([`crate::persist::WorldMeta::profile`]). Sources other than the
    /// open-world generator are mission terrain.
    fn profile(&self) -> crate::persist::WorldProfile {
        crate::persist::WorldProfile::Mission
    }

    /// The water grid [`ChunkSource::chunk`] gives chunk `c` (FATE-137), for
    /// a chunk built from a saved snapshot, which keeps no water. Sources
    /// with no water give none.
    fn water(&self, _c: ChunkCoord) -> Option<Box<crate::water::WaterGrid>> {
        None
    }
}

/// What [`WorldData::attach_save`] did.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Attached {
    /// The loaded chunks, now as the save has them and reported dirty.
    pub chunks: Vec<ChunkCoord>,
    /// The save was made with another generator version: anything kept from
    /// the generator, such as column layers, is out of date.
    pub new_ground: bool,
}

/// A change to the set of loaded chunks or their contents.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ChunkEvent {
    /// The chunk was generated (with edits replayed) and is now resident.
    Loaded(ChunkCoord),
    /// An edit changed the chunk or a neighbour its mesh reads: remesh it.
    Dirty(ChunkCoord),
    /// The chunk was dropped from memory.
    Evicted(ChunkCoord),
}

/// The dirty set returned by [`WorldData::apply`].
pub type DirtySet = SmallVec<[ChunkCoord; 8]>;

/// Loaded terrain plus the edit log.
pub struct WorldData {
    /// World seed.
    pub seed: u64,
    chunks: BTreeMap<ChunkCoord, Arc<Chunk>>,
    shared_chunks: Option<BTreeMap<u64, Weak<Chunk>>>,
    /// Every edit applied so far, in order.
    pub edits: Vec<Edit>,
    source: Arc<dyn ChunkSource>,
    events: Vec<ChunkEvent>,
    /// A world that persists (FATE-47): its saved chunks and pending
    /// records. `None` for activity maps and test scenes, which keep exact
    /// edits and save nothing.
    pub saved: Option<crate::persist::SavedWorld>,
    /// LOD 0 chunks [`WorldData::sample_exact`] built because they were not
    /// loaded (FATE-128), the newest last. An edit drops the ones it
    /// touches; a save attached or a compaction drops them all.
    exact: std::sync::Mutex<Vec<(ChunkCoord, Arc<Chunk>)>>,
    /// Chunks [`WorldData::sample_exact`] has built on demand since the last
    /// [`WorldData::take_exact_builds`].
    exact_builds: std::sync::atomic::AtomicU32,
}

/// How many chunks [`WorldData::sample_exact`] keeps that residency had
/// not loaded.
const EXACT_CACHE: usize = 16;

impl std::fmt::Debug for WorldData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorldData")
            .field("seed", &self.seed)
            .field("chunks", &self.chunks.len())
            .field("edits", &self.edits.len())
            .finish()
    }
}

/// The absolute sample index of sample `(x, y, z)` of chunk `c`, in samples of
/// `c`'s LOD. Shared apron samples get the same index from both chunks.
#[inline]
pub fn sample_index(c: ChunkCoord, x: usize, y: usize, z: usize) -> I64Vec3 {
    c.xyz() * CHUNK as i64 + I64Vec3::new(x as i64, y as i64, z as i64)
}

/// The edit position split into a whole number of samples at `lod` and a
/// metre offset, so brush maths uses small, chunk-independent numbers.
fn edit_anchor(e: &Edit, lod: u8) -> I64Vec3 {
    // CHUNK >> lod samples per LOD 0 chunk; exact for lod <= 5.
    e.pos.chunk * (CHUNK as i64 >> lod)
}

/// Sub-samples per cell edge when [`WorldData::mined_yield`] integrates the
/// removed volume: 4³ points per cell, each solid before and inside the brush.
const YIELD_SUB: usize = 4;

/// Trilinear interpolation of the eight cell corners `d` (bit 0 = x, bit 1 =
/// y, bit 2 = z) at fraction `f` of the cell.
#[inline]
fn trilinear(d: &[f32; 8], f: Vec3) -> f32 {
    let x00 = d[0] + (d[1] - d[0]) * f.x;
    let x10 = d[2] + (d[3] - d[2]) * f.x;
    let x01 = d[4] + (d[5] - d[4]) * f.x;
    let x11 = d[6] + (d[7] - d[6]) * f.x;
    let y0 = x00 + (x10 - x00) * f.y;
    let y1 = x01 + (x11 - x01) * f.y;
    y0 + (y1 - y0) * f.z
}

/// The sample range `[lo, hi]` of chunk `c` that an edit can touch, or `None`.
/// `pad` widens it by whole samples.
fn touched_range(c: ChunkCoord, e: &Edit, pad: f32, max: i64) -> Option<([usize; 3], [usize; 3])> {
    let h = c.voxel();
    let centre = (edit_anchor(e, c.lod) - c.xyz() * CHUNK as i64).as_vec3() + e.pos.local / h;
    let ext = e.half_extent() / h + Vec3::splat(2.0 + pad);
    let lo = (centre - ext).floor();
    let hi = (centre + ext).ceil();
    let mut a = [0usize; 3];
    let mut b = [0usize; 3];
    for k in 0..3 {
        let l = (lo[k] as i64).max(0);
        let u = (hi[k] as i64).min(max);
        if l > u {
            return None;
        }
        a[k] = l as usize;
        b[k] = u as usize;
    }
    Some((a, b))
}

/// The LOD 0 chunks whose samples `e` can change, in coordinate order: the
/// logs a persistent world writes it to (FATE-47).
pub fn lod0_chunks(e: &Edit) -> Vec<ChunkCoord> {
    // An island record belongs to every chunk that stores its seed sample,
    // so each of them clears its own copy of the piece on reload (FATE-133).
    if e.brush == crate::edit::Brush::Island {
        return crate::islands::chunks_of(crate::islands::sample_at(e.pos));
    }
    let reach = e.half_extent().max_element() + 2.0 * crate::voxel::VOXEL;
    let n = (reach / (CHUNK as f32 * crate::voxel::VOXEL)).ceil() as i64 + 1;
    let home = e.pos.chunk;
    let mut out = Vec::new();
    for z in -n..=n {
        for y in -n..=n {
            for x in -n..=n {
                let c = ChunkCoord::new(home.x + x, home.y + y, home.z + z);
                if touched_range(c, e, 0.0, CHUNK as i64).is_some() {
                    out.push(c);
                }
            }
        }
    }
    out.sort();
    out
}

/// Applies `e` to one chunk at `c`. Returns true if any sample changed.
pub fn apply_to_chunk(chunk: &mut Chunk, c: ChunkCoord, e: &Edit) -> bool {
    if e.brush == crate::edit::Brush::Island {
        return crate::islands::apply_to_chunk(chunk, c, e);
    }
    let Some((lo, hi)) = touched_range(c, e, 0.0, CHUNK as i64) else {
        return false;
    };
    let h = c.voxel();
    let anchor = edit_anchor(e, c.lod);
    let smooth_src = (e.op == EditOp::Smooth).then(|| chunk.sdf.clone());
    let mut changed = false;
    for z in lo[2]..=hi[2] {
        for y in lo[1]..=hi[1] {
            for x in lo[0]..=hi[0] {
                let rel = (sample_index(c, x, y, z) - anchor).as_vec3() * h - e.pos.local;
                let db = e.brush_distance(rel);
                let i = index(x, y, z);
                let d = dequantise(chunk.sdf[i]) * h;
                let old_mat = chunk.mat[i];
                let (nd, nm) = match e.op {
                    EditOp::Add => {
                        let nd = d.min(db);
                        let m = if nd >= 0.0 {
                            Material::Air as u8
                        } else if db < d {
                            e.material as u8
                        } else {
                            old_mat
                        };
                        (nd, m)
                    }
                    // A tool weaker than the material leaves it (FATE-133).
                    EditOp::Remove
                        if e.strength != crate::edit::FULL_STRENGTH
                            && crate::tuning::EditTuning::builtin()
                                .hardness(Material::from_id(old_mat))
                                > e.strength =>
                    {
                        continue;
                    }
                    EditOp::Remove => {
                        let nd = d.max(-db);
                        (
                            nd,
                            if nd >= 0.0 {
                                Material::Air as u8
                            } else {
                                old_mat
                            },
                        )
                    }
                    EditOp::Paint => {
                        let m = if db < 0.0 && d < 0.0 {
                            e.material as u8
                        } else {
                            old_mat
                        };
                        (d, m)
                    }
                    EditOp::Smooth => {
                        let src = smooth_src.as_ref().expect("smooth copy");
                        let w = (-db / h).clamp(0.0, 1.0) * 0.5;
                        if w <= 0.0 {
                            continue;
                        }
                        let at = |dx: i64, dy: i64, dz: i64| {
                            let cl =
                                |v: usize, dv: i64| (v as i64 + dv).clamp(0, CHUNK as i64) as usize;
                            dequantise(src[index(cl(x, dx), cl(y, dy), cl(z, dz))]) * h
                        };
                        let avg = (at(-1, 0, 0)
                            + at(1, 0, 0)
                            + at(0, -1, 0)
                            + at(0, 1, 0)
                            + at(0, 0, -1)
                            + at(0, 0, 1))
                            / 6.0;
                        let nd = d + (avg - d) * w;
                        let m = if nd >= 0.0 {
                            Material::Air as u8
                        } else if old_mat == Material::Air as u8 {
                            solid_neighbour_material(chunk, x, y, z).unwrap_or(Material::Dirt) as u8
                        } else {
                            old_mat
                        };
                        (nd, m)
                    }
                };
                let q = quantise(nd / h);
                if q != chunk.sdf[i] || nm != old_mat {
                    chunk.sdf[i] = q;
                    chunk.mat[i] = nm;
                    changed = true;
                }
            }
        }
    }
    if changed {
        chunk.version = chunk.version.wrapping_add(1);
    }
    changed
}

/// The material of the most solid of the six neighbours of sample `(x, y, z)`.
fn solid_neighbour_material(chunk: &Chunk, x: usize, y: usize, z: usize) -> Option<Material> {
    let mut best: Option<(i8, u8)> = None;
    let n = CHUNK as i64;
    for (dx, dy, dz) in [
        (-1, 0, 0),
        (1, 0, 0),
        (0, -1, 0),
        (0, 1, 0),
        (0, 0, -1),
        (0, 0, 1),
    ] {
        let (a, b, c) = (x as i64 + dx, y as i64 + dy, z as i64 + dz);
        if !(0..=n).contains(&a) || !(0..=n).contains(&b) || !(0..=n).contains(&c) {
            continue;
        }
        let i = index(a as usize, b as usize, c as usize);
        if chunk.sdf[i] < 0 && best.is_none_or(|(d, _)| chunk.sdf[i] < d) {
            best = Some((chunk.sdf[i], chunk.mat[i]));
        }
    }
    best.map(|(_, m)| Material::from_id(m))
}

impl WorldData {
    /// An empty world: nothing loaded, no edits.
    pub fn new(seed: u64, source: Box<dyn ChunkSource>) -> Self {
        Self {
            seed,
            chunks: BTreeMap::new(),
            shared_chunks: None,
            edits: Vec::new(),
            source: Arc::from(source),
            events: Vec::new(),
            saved: None,
            exact: std::sync::Mutex::new(Vec::new()),
            exact_builds: std::sync::atomic::AtomicU32::new(0),
        }
    }

    /// Share identical chunks as they load in a bounded scenario with repeated
    /// terrain. Each coordinate still owns its changes and version.
    pub fn share_identical_chunks(mut self) -> Self {
        self.shared_chunks = Some(BTreeMap::new());
        self
    }

    /// A world that persists (FATE-47), opened from its save state: its
    /// saved chunks build from their snapshots and edits, and every edit
    /// from now on is quantised and journaled. An activity world's save
    /// state is ignored.
    pub fn persistent(mut source: Box<dyn ChunkSource>, saved: crate::persist::SavedWorld) -> Self {
        source.set_gen_version(saved.meta.gen_version);
        let mut w = Self::new(saved.meta.seed, source);
        if saved.meta.kind.persists() {
            w.saved = Some(saved);
        }
        w
    }

    /// The terrain source.
    pub fn source(&self) -> &dyn ChunkSource {
        &*self.source
    }

    /// Spawns chunk generation on [`fate_core::JobPool::global`] when the
    /// build has background threads and no persistent save is attached.
    /// Returns `None` if the caller should build synchronously.
    pub fn spawn_build(&self, c: ChunkCoord) -> Option<fate_core::JobHandle<Chunk>> {
        if !fate_core::jobs::THREADED || self.saved.is_some() {
            return None;
        }
        let source = Arc::clone(&self.source);
        let edits = self.edits.clone();
        Some(fate_core::JobPool::global().spawn(move || build_chunk(&*source, &edits, c)))
    }

    /// The loaded chunk at `c`.
    pub fn chunk(&self, c: ChunkCoord) -> Option<&Chunk> {
        self.chunks.get(&c).map(Arc::as_ref)
    }

    /// The ground `e` (just applied) cut loose: islands no longer joined to
    /// anything within the search region ([`crate::islands`], FATE-133).
    /// Remove each with its [`crate::islands::Island::edits`].
    pub fn detached_islands(&self, e: &Edit) -> Vec<crate::islands::Island> {
        if e.op != EditOp::Remove || e.brush == crate::edit::Brush::Island {
            return Vec::new();
        }
        crate::islands::detect(&self.chunks, e)
    }

    /// Every loaded chunk, in coordinate order.
    pub fn chunks(&self) -> impl Iterator<Item = (&ChunkCoord, &Chunk)> {
        self.chunks
            .iter()
            .map(|(coord, chunk)| (coord, chunk.as_ref()))
    }

    /// Number of loaded chunks.
    pub fn loaded(&self) -> usize {
        self.chunks.len()
    }

    /// True if `c` is loaded.
    pub fn is_loaded(&self, c: ChunkCoord) -> bool {
        self.chunks.contains_key(&c)
    }

    /// Generates `c` and replays the edit log onto it. Does nothing if it is
    /// already loaded.
    pub fn load(&mut self, c: ChunkCoord) {
        if self.chunks.contains_key(&c) {
            return;
        }
        let chunk = self.build(c);
        self.insert(c, chunk);
    }

    /// The chunk `c` would have if loaded now: generated, then edited. Pure,
    /// so it can run on a worker; pass the result to [`WorldData::insert`].
    pub fn build(&self, c: ChunkCoord) -> Chunk {
        let Some(saved) = &self.saved else {
            return build_chunk(&*self.source, &self.edits, c);
        };
        if c.lod == 0 {
            // Its snapshot (or the generator), its saved edits, then the
            // session's not yet folded into the snapshot. Every saved edit
            // that touches a chunk is in that chunk's own log.
            let Some(sc) = saved.chunks.get(&(c.x, c.y, c.z)) else {
                return build_chunk(&*self.source, &self.edits, c);
            };
            let mut chunk = match &sc.base {
                // A snapshot keeps no water: the generator's, as for a
                // chunk built fresh (FATE-137).
                Some(base) => Chunk {
                    water: self.source.water(c),
                    ..base.clone()
                },
                None => self.source.chunk(c),
            };
            for e in &sc.edits {
                apply_to_chunk(&mut chunk, c, e);
            }
            for e in &self.edits[sc.folded_session.min(self.edits.len())..] {
                apply_to_chunk(&mut chunk, c, e);
            }
            return chunk;
        }
        // Coarser LODs: the generator plus every saved edit still in a log
        // (each once, though several chunks log it), then the session's.
        // Edits already compacted into a snapshot show at LOD 0 only.
        let mut seen = std::collections::BTreeSet::new();
        let mut chunk = self.source.chunk(c);
        for (&(x, y, z), sc) in &saved.chunks {
            let _ = (x, y, z);
            for e in &sc.edits {
                let k = (
                    e.pos.chunk.x,
                    e.pos.chunk.y,
                    e.pos.chunk.z,
                    e.pos.local.to_array().map(f32::to_bits),
                    e.size.to_array().map(f32::to_bits),
                    e.op as u8,
                    e.material as u8,
                );
                if seen.insert(k) {
                    apply_to_chunk(&mut chunk, c, e);
                }
            }
        }
        for e in &self.edits {
            apply_to_chunk(&mut chunk, c, e);
        }
        chunk
    }

    /// Inserts a chunk built by [`WorldData::build`] (or [`build_chunk`]) and
    /// emits [`ChunkEvent::Loaded`].
    pub fn insert(&mut self, c: ChunkCoord, chunk: Chunk) {
        let chunk = match &mut self.shared_chunks {
            Some(cache) => {
                let hash = chunk.hash();
                if let Some(shared) = cache.get(&hash).and_then(Weak::upgrade)
                    && *shared == chunk
                {
                    shared
                } else {
                    let chunk = Arc::new(chunk);
                    cache.insert(hash, Arc::downgrade(&chunk));
                    chunk
                }
            }
            None => Arc::new(chunk),
        };
        self.chunks.insert(c, chunk);
        self.events.push(ChunkEvent::Loaded(c));
    }

    /// Drops chunk `c` and emits [`ChunkEvent::Evicted`].
    pub fn evict(&mut self, c: ChunkCoord) {
        if self.chunks.remove(&c).is_some() {
            if let Some(cache) = &mut self.shared_chunks {
                cache.retain(|_, chunk| chunk.strong_count() > 0);
            }
            self.events.push(ChunkEvent::Evicted(c));
        }
    }

    /// Takes the events since the last call, oldest first.
    pub fn drain_events(&mut self) -> Vec<ChunkEvent> {
        std::mem::take(&mut self.events)
    }

    /// Applies an edit: records it in the log (assigning [`Edit::seq`]),
    /// changes every loaded chunk it touches, at every LOD, and returns the
    /// loaded chunks whose meshes must be rebuilt. That includes neighbours
    /// across chunk borders: a mesh reads one sample past its positive faces,
    /// so a change at a chunk's first sample row dirties the chunk below it.
    pub fn apply(&mut self, e: &Edit) -> DirtySet {
        {
            let cache = self.exact.get_mut().expect("exact cache");
            if !cache.is_empty() {
                let touched = lod0_chunks(e);
                cache.retain(|(c, _)| !touched.contains(c));
            }
        }
        let mut e = *e;
        e.seq = self.edits.len() as u64;
        // A world that persists applies the edit as its record reads back,
        // and journals it in every LOD 0 chunk it touches (FATE-47).
        if let Some(saved) = &mut self.saved {
            if let Ok(q) = crate::persist::quantize(&e) {
                e = q;
            }
            for c in lod0_chunks(&e) {
                if let Ok(r) = crate::persist::EditRecord::from_edit(&e, c.xyz()) {
                    saved
                        .chunks
                        .entry((c.x, c.y, c.z))
                        .or_default()
                        .pending
                        .push(r);
                }
            }
        }
        self.edits.push(e);

        let mut dirty = DirtySet::new();
        for (c, chunk) in self.chunks.iter_mut() {
            // Mesh dependency: samples 0..=CHUNK+1, so one extra row.
            if touched_range(*c, &e, 0.0, CHUNK as i64 + 1).is_none() {
                continue;
            }
            apply_to_chunk(Arc::make_mut(chunk), *c, &e);
            dirty.push(*c);
        }
        for c in &dirty {
            self.events.push(ChunkEvent::Dirty(*c));
        }
        dirty
    }

    /// Makes a live world persist from now on (FATE-47): every loaded chunk
    /// is rebuilt from `saved` and reported dirty, and every edit from now
    /// on is quantised and journaled. Attach before play: edits applied
    /// before are not journaled. An activity world's save is ignored.
    pub fn attach_save(&mut self, saved: crate::persist::SavedWorld) -> Attached {
        self.exact.get_mut().expect("exact cache").clear();
        if !saved.meta.kind.persists() {
            return Attached::default();
        }
        // As loaded, with no edit of any kind: a chunk the save says nothing
        // of would come out of the generator the same, so it stays (FATE-65;
        // making all of them again held up a web frame for 0.12 s).
        let untouched = self.saved.is_none() && self.edits.is_empty();
        // The ground it was made with: a version 1 world has no caves.
        let new_ground = Arc::get_mut(&mut self.source)
            .is_some_and(|s| s.set_gen_version(saved.meta.gen_version));
        let edited = |c: &ChunkCoord| match c.lod {
            0 => saved.chunks.contains_key(&(c.x, c.y, c.z)),
            _ => !saved.chunks.is_empty(),
        };
        let chunks: Vec<ChunkCoord> = self.chunks.keys().copied().collect();
        let build: Vec<ChunkCoord> = chunks
            .iter()
            .filter(|c| new_ground || !untouched || edited(c))
            .copied()
            .collect();
        self.saved = Some(saved);
        for c in build {
            let chunk = self.build(c);
            self.chunks.insert(c, Arc::new(chunk));
        }
        self.events
            .extend(chunks.iter().map(|c| ChunkEvent::Dirty(*c)));
        Attached { chunks, new_ground }
    }

    /// Advances a persistent world's save by `dt` seconds: flushes the
    /// journal when it is due and compacts chunks with many edits
    /// (`data/world_saves.ron`). Does nothing for a world that does not
    /// persist. A failed flush keeps the records for the next try.
    pub fn tick_save(
        &mut self,
        dt: f32,
        store: &mut dyn crate::persist::WorldStore,
        rules: &crate::persist::SaveRules,
    ) -> Result<(), crate::persist::StoreError> {
        let Some(saved) = &mut self.saved else {
            return Ok(());
        };
        saved.since_flush_s += dt;
        if !saved.due(rules) {
            return Ok(());
        }
        self.save_now(store, rules)
    }

    /// Flushes every pending record now and compacts (shutdown, autosave).
    pub fn save_now(
        &mut self,
        store: &mut dyn crate::persist::WorldStore,
        rules: &crate::persist::SaveRules,
    ) -> Result<(), crate::persist::StoreError> {
        let Some(saved) = &mut self.saved else {
            return Ok(());
        };
        let refetched = saved.flush(store)?;
        for k in refetched {
            let c = ChunkCoord::new(k.x, k.y, k.z);
            if self.chunks.contains_key(&c) {
                let chunk = self.build(c);
                self.chunks.insert(c, Arc::new(chunk));
                self.events.push(ChunkEvent::Dirty(c));
            }
        }
        self.compact(store, rules)
    }

    /// Compacts every saved chunk with more than `compact_after_edits`
    /// edits since its snapshot: stores a snapshot covering them and prunes
    /// them. Only chunks with nothing pending.
    pub fn compact(
        &mut self,
        store: &mut dyn crate::persist::WorldStore,
        rules: &crate::persist::SaveRules,
    ) -> Result<(), crate::persist::StoreError> {
        self.exact.get_mut().expect("exact cache").clear();
        let Some(saved) = &self.saved else {
            return Ok(());
        };
        let id = saved.meta.id.clone();
        let due: Vec<(i64, i64, i64)> = saved
            .chunks
            .iter()
            .filter(|((x, y, z), sc)| {
                let (x, y, z) = (*x, *y, *z);
                let c = ChunkCoord::new(x, y, z);
                let session = self.edits[sc.folded_session.min(self.edits.len())..]
                    .iter()
                    .filter(|e| touched_range(c, e, 0.0, CHUNK as i64).is_some())
                    .count();
                sc.pending.is_empty()
                    && sc.next_seq > 0
                    && sc.edits.len() + session > rules.compact_after_edits
            })
            .map(|(k, _)| *k)
            .collect();
        for (x, y, z) in due {
            let c = ChunkCoord::new(x, y, z);
            let chunk = self.build(c);
            let bytes = crate::serial::encode(c, &chunk);
            let k = I64Vec3::new(x, y, z);
            let n = self.edits.len();
            let saved = self.saved.as_mut().expect("persistent");
            let sc = saved.chunks.get_mut(&(x, y, z)).expect("due chunk");
            let upto = sc.next_seq - 1;
            store.put_snapshot(&id, k, upto, &bytes)?;
            store.prune(&id, k, upto)?;
            sc.base = Some(chunk);
            sc.edits.clear();
            sc.folded_session = n;
        }
        Ok(())
    }

    /// The signed distance (metres) and material at `p`, interpolated
    /// trilinearly from the finest loaded chunk that contains it. The
    /// material is that of the solid sample nearest the surface among the
    /// eight around `p` (what a wheel touching the surface reads), or air. Unloaded
    /// space reads as air far from the surface.
    ///
    /// Only LOD 0 to 2: LOD 3 chunks (FATE-128) are loaded for drawing
    /// alone, so what the simulation reads never depends on them.
    pub fn sample(&self, p: WorldPos) -> (f32, Material) {
        for lod in 0..=crate::voxel::SIM_MAX_LOD {
            let c = ChunkCoord::containing(p.chunk, lod);
            if let Some(chunk) = self.chunks.get(&c) {
                return sample_chunk(chunk, c, p);
            }
        }
        (f32::MAX, Material::Air)
    }

    /// The signed distance (metres) and material at `p` from the
    /// authoritative field (FATE-128): LOD 0, the generator plus every
    /// edit, whatever residency has loaded. The loaded LOD 0 chunk when
    /// there is one, else the chunk [`WorldData::build`] makes, kept in a
    /// small cache until an edit touches it. Simulation code reads the ground
    /// with this, so its results never depend on which chunks streaming
    /// loaded, which differs between a server, its clients and their views.
    pub fn sample_exact(&self, p: WorldPos) -> (f32, Material) {
        let c = ChunkCoord::containing(p.chunk, 0);
        if let Some(chunk) = self.chunks.get(&c) {
            return sample_chunk(chunk, c, p);
        }
        let mut cache = self.exact.lock().expect("exact cache");
        if let Some(i) = cache.iter().position(|(k, _)| *k == c) {
            let hit = cache.remove(i);
            let out = sample_chunk(&hit.1, c, p);
            cache.push(hit);
            return out;
        }
        let chunk = Arc::new(self.build(c));
        self.exact_builds
            .fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let out = sample_chunk(&chunk, c, p);
        if cache.len() >= EXACT_CACHE {
            cache.remove(0);
        }
        cache.push((c, chunk));
        out
    }

    /// How many chunks [`WorldData::sample_exact`] built on demand since the
    /// last call, and starts counting again (for the per-tick cost checks).
    pub fn take_exact_builds(&self) -> u32 {
        self.exact_builds
            .swap(0, std::sync::atomic::Ordering::Relaxed)
    }

    /// The solid volume, m³ per material, that a [`EditOp::Remove`] edit
    /// would take out of the loaded LOD 0 chunks (empty for other
    /// operations). Does not change the world.
    pub fn removed_volumes(&self, e: &Edit) -> BTreeMap<Material, f32> {
        if e.op != EditOp::Remove {
            return BTreeMap::new();
        }
        let mut volume: BTreeMap<Material, f32> = BTreeMap::new();
        for (c, chunk) in self.chunks.iter().filter(|(c, _)| c.lod == 0) {
            // Cells 0..CHUNK-1 belong to this chunk, so each counts once.
            let Some((lo, hi)) = touched_range(*c, e, 0.0, CHUNK as i64 - 1) else {
                continue;
            };
            let h = c.voxel();
            let step = h / YIELD_SUB as f32;
            let sub_volume = step * step * step;
            let anchor = edit_anchor(e, c.lod);
            for z in lo[2]..=hi[2] {
                for y in lo[1]..=hi[1] {
                    for x in lo[0]..=hi[0] {
                        let mut d = [0f32; 8];
                        let mut best: Option<(i8, u8)> = None;
                        for (k, dk) in d.iter_mut().enumerate() {
                            let i = index(x + (k & 1), y + ((k >> 1) & 1), z + ((k >> 2) & 1));
                            *dk = dequantise(chunk.sdf[i]) * h;
                            if chunk.sdf[i] < 0 && best.is_none_or(|(b, _)| chunk.sdf[i] < b) {
                                best = Some((chunk.sdf[i], chunk.mat[i]));
                            }
                        }
                        let Some((_, mat)) = best else { continue };
                        let corner =
                            (sample_index(*c, x, y, z) - anchor).as_vec3() * h - e.pos.local;
                        let centre = e.brush_distance(corner + Vec3::splat(0.5 * h));
                        if centre > 0.87 * h {
                            continue;
                        }
                        // Every brush distance is exact (1-Lipschitz), and no
                        // sub-sample is farther than 0.866·h from the cell's
                        // centre: deeper inside than that, every sub-sample is
                        // in the brush, and with all eight corners solid every
                        // one is solid too (FATE-133: a 12 m crater spent
                        // 6.5 ms here). The count is the same either way.
                        let inside = centre < -0.87 * h;
                        let n = if inside && d.iter().all(|v| *v < 0.0) {
                            (YIELD_SUB * YIELD_SUB * YIELD_SUB) as u32
                        } else {
                            let mut n = 0u32;
                            for sz in 0..YIELD_SUB {
                                for sy in 0..YIELD_SUB {
                                    for sx in 0..YIELD_SUB {
                                        let f = (Vec3::new(sx as f32, sy as f32, sz as f32) + 0.5)
                                            / YIELD_SUB as f32;
                                        if trilinear(&d, f) < 0.0
                                            && (inside || e.brush_distance(corner + f * h) < 0.0)
                                        {
                                            n += 1;
                                        }
                                    }
                                }
                            }
                            n
                        };
                        if n > 0 {
                            *volume.entry(Material::from_id(mat)).or_default() +=
                                n as f32 * sub_volume;
                        }
                    }
                }
            }
        }
        volume
    }

    /// What a [`EditOp::Remove`] edit would dig out of the loaded LOD 0
    /// chunks: kilograms per output material, from removed volume × density,
    /// split by each material's yields. Other operations yield nothing.
    /// Does not change the world.
    pub fn mined_yield(&self, e: &Edit) -> Vec<(Material, f32)> {
        let table = MaterialTable::builtin();
        let volume = self.removed_volumes(e);
        let mut out: BTreeMap<Material, f32> = BTreeMap::new();
        for (m, v) in volume {
            let Some(p) = table.get(m) else { continue };
            for (ym, frac) in &p.yields {
                *out.entry(*ym).or_default() += v * p.density * frac;
            }
        }
        out.into_iter().collect()
    }

    /// Stable hash over the loaded chunks' coordinates and contents, in
    /// coordinate order.
    pub fn hash(&self) -> u64 {
        let mut h = fate_core::hash::StateHasher::new();
        for (c, chunk) in &self.chunks {
            h.u64(c.x as u64)
                .u64(c.y as u64)
                .u64(c.z as u64)
                .u32(c.lod as u32)
                .u64(chunk.hash());
        }
        h.finish()
    }
}

/// The signed distance and material at `p` in chunk `c`, trilinear; the
/// material is that of the solid sample nearest the surface among the eight
/// around `p`, or air.
fn sample_chunk(chunk: &Chunk, c: ChunkCoord, p: WorldPos) -> (f32, Material) {
    let h = c.voxel();
    let g = (c.local(p) / h).clamp(Vec3::ZERO, Vec3::splat(CHUNK as f32));
    let i0 = g.floor().min(Vec3::splat(CHUNK as f32 - 1.0));
    let f = g - i0;
    let (x, y, z) = (i0.x as usize, i0.y as usize, i0.z as usize);
    let mut d = 0.0;
    let mut best = (i8::MIN, Material::Air as u8);
    for k in 0..8usize {
        let (dx, dy, dz) = (k & 1, (k >> 1) & 1, (k >> 2) & 1);
        let i = index(x + dx, y + dy, z + dz);
        let w = (if dx == 1 { f.x } else { 1.0 - f.x })
            * (if dy == 1 { f.y } else { 1.0 - f.y })
            * (if dz == 1 { f.z } else { 1.0 - f.z });
        d += w * dequantise(chunk.sdf[i]) * h;
        if chunk.sdf[i] < 0 && chunk.sdf[i] > best.0 {
            best = (chunk.sdf[i], chunk.mat[i]);
        }
    }
    (d, Material::from_id(best.1))
}

/// Generates chunk `c` from `source` and replays `edits` onto it. Pure; the
/// residency manager and later the job pool call it.
pub fn build_chunk(source: &dyn ChunkSource, edits: &[Edit], c: ChunkCoord) -> Chunk {
    let mut chunk = source.chunk(c);
    for e in edits {
        apply_to_chunk(&mut chunk, c, e);
    }
    chunk
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::source::{FlatSource, TestTerrain};
    use crate::voxel::SAMPLES;

    fn flat_world(height: f32, mat: Material) -> WorldData {
        WorldData::new(
            1,
            Box::new(FlatSource {
                height,
                material: mat,
            }),
        )
    }

    fn pos(x: f32, y: f32, z: f32) -> WorldPos {
        WorldPos::new(I64Vec3::ZERO, Vec3::new(x, y, z))
    }

    #[test]
    fn sample_interpolates_between_samples() {
        let mut w = flat_world(4.2, Material::Dirt);
        w.load(ChunkCoord::new(0, 0, 0));
        // A plane: the field is linear in y, so interpolation is exact up to
        // quantisation (1/127 m).
        for y in [3.6, 4.0, 4.2, 4.45, 4.9] {
            let (d, m) = w.sample(pos(7.3, y, 2.9));
            assert!((d - (y - 4.2)).abs() < 0.01, "y {y}: {d}");
            // Any point in a cell with a solid corner reads that solid (wheels touch
            // the surface from above).
            assert_eq!(
                m,
                if y < 4.5 {
                    Material::Dirt
                } else {
                    Material::Air
                },
                "y {y}"
            );
        }
        assert_eq!(w.sample(pos(7.0, 100.0, 2.0)).1, Material::Air);
    }

    #[test]
    fn add_and_remove_flip_the_sign() {
        let mut w = flat_world(4.0, Material::Dirt);
        for c in [ChunkCoord::new(0, 0, 0), ChunkCoord::new(0, -1, 0)] {
            w.load(c);
        }
        let dig = pos(8.0, 4.0, 8.0);
        assert!(w.sample(pos(8.0, 3.5, 8.0)).0 < 0.0);
        w.apply(&Edit::sphere(dig, 1.0, EditOp::Remove, Material::Air));
        let (d, m) = w.sample(pos(8.0, 3.5, 8.0));
        assert!(d > 0.0, "dug out: {d}");
        assert_eq!(m, Material::Air);
        assert!(
            w.sample(pos(8.0, 2.5, 8.0)).0 < 0.0,
            "below the hole is solid"
        );

        let pile = pos(2.0, 5.0, 2.0);
        assert!(w.sample(pile).0 > 0.0);
        w.apply(&Edit::sphere(pile, 1.0, EditOp::Add, Material::Rock));
        let (d, m) = w.sample(pile);
        assert!(d < 0.0, "piled up: {d}");
        assert_eq!(m, Material::Rock);
        assert_eq!(w.edits.len(), 2);
        assert_eq!(w.edits[1].seq, 1);
    }

    #[test]
    fn paint_changes_material_not_shape() {
        let mut w = flat_world(4.0, Material::Dirt);
        w.load(ChunkCoord::new(0, 0, 0));
        let before = w.chunk(ChunkCoord::new(0, 0, 0)).unwrap().sdf.clone();
        w.apply(&Edit::sphere(
            pos(8.0, 4.0, 8.0),
            2.0,
            EditOp::Paint,
            Material::Asphalt,
        ));
        let c = w.chunk(ChunkCoord::new(0, 0, 0)).unwrap();
        assert_eq!(c.sdf, before);
        assert_eq!(w.sample(pos(8.0, 3.7, 8.0)).1, Material::Asphalt);
    }

    #[test]
    fn smooth_relaxes_a_step() {
        let mut w = flat_world(4.0, Material::Dirt);
        w.load(ChunkCoord::new(0, 0, 0));
        w.apply(&Edit {
            brush: crate::edit::Brush::Box,
            size: Vec3::new(1.0, 1.0, 1.0),
            ..Edit::sphere(pos(8.0, 4.0, 8.0), 1.0, EditOp::Remove, Material::Air)
        });
        let edge = pos(9.0, 3.6, 8.0);
        let before = w.sample(edge).0;
        for _ in 0..4 {
            w.apply(&Edit::sphere(
                pos(9.0, 3.5, 8.0),
                1.5,
                EditOp::Smooth,
                Material::Air,
            ));
        }
        assert_ne!(w.sample(edge).0, before);
    }

    #[test]
    fn dirty_set_covers_neighbours_across_borders() {
        let mut w = flat_world(15.9, Material::Dirt);
        for z in -1..=1 {
            for y in -1..=1 {
                for x in -1..=1 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        w.drain_events();
        // On the corner shared by eight chunks (0 or −1 on every axis).
        let dirty = w.apply(&Edit::sphere(
            pos(0.0, 0.0, 0.0),
            1.0,
            EditOp::Remove,
            Material::Air,
        ));
        let mut want: Vec<ChunkCoord> = Vec::new();
        for z in -1..=0 {
            for y in -1..=0 {
                for x in -1..=0 {
                    want.push(ChunkCoord::new(x, y, z));
                }
            }
        }
        let mut got = dirty.to_vec();
        got.sort();
        want.sort();
        assert_eq!(got, want);
        let events = w.drain_events();
        assert_eq!(events.len(), 8);
        assert!(events.iter().all(|e| matches!(e, ChunkEvent::Dirty(_))));

        // Near a face but inside chunk 0: the chunk below reads row 0 and 1
        // of chunk 0 for its mesh, so it is dirty too.
        let dirty = w.apply(&Edit::sphere(
            pos(8.0, 2.4, 8.0),
            1.0,
            EditOp::Remove,
            Material::Air,
        ));
        assert!(dirty.contains(&ChunkCoord::new(0, 0, 0)));
        assert!(dirty.contains(&ChunkCoord::new(0, -1, 0)));
        assert!(!dirty.contains(&ChunkCoord::new(1, 0, 0)));
    }

    #[test]
    fn shared_apron_samples_agree() {
        let mut w = WorldData::new(7, Box::new(TestTerrain::new(7)));
        let a = ChunkCoord::new(0, 0, 0);
        let b = ChunkCoord::new(1, 0, 0);
        w.load(a);
        w.load(b);
        // An edit across the border.
        w.apply(&Edit::sphere(
            pos(16.1, 3.0, 7.7),
            2.3,
            EditOp::Remove,
            Material::Air,
        ));
        let (ca, cb) = (w.chunk(a).unwrap(), w.chunk(b).unwrap());
        for z in 0..SAMPLES {
            for y in 0..SAMPLES {
                assert_eq!(ca.sdf[index(CHUNK, y, z)], cb.sdf[index(0, y, z)]);
                assert_eq!(ca.mat[index(CHUNK, y, z)], cb.mat[index(0, y, z)]);
            }
        }
    }

    #[test]
    fn reloading_replays_edits_exactly() {
        let mut w = WorldData::new(3, Box::new(TestTerrain::new(3)));
        let c = ChunkCoord::new(0, 0, 0);
        w.load(c);
        w.apply(&Edit::sphere(
            pos(5.0, 2.0, 5.0),
            2.0,
            EditOp::Remove,
            Material::Air,
        ));
        w.apply(&Edit::sphere(
            pos(9.0, 4.0, 5.0),
            1.5,
            EditOp::Add,
            Material::Concrete,
        ));
        let live = w.chunk(c).unwrap().hash();
        w.evict(c);
        w.load(c);
        assert_eq!(w.chunk(c).unwrap().hash(), live);
    }

    #[test]
    fn mined_yield_matches_volume_times_density() {
        // Deep solid dirt, so the whole sphere is inside the ground.
        let mut w = flat_world(100.0, Material::Dirt);
        for z in -1..=0 {
            for y in -1..=0 {
                for x in -1..=0 {
                    w.load(ChunkCoord::new(x, y, z));
                }
            }
        }
        for (r, centre) in [
            (1.0, pos(0.3, 0.1, -0.2)),
            (2.0, pos(0.0, 0.0, 0.0)),
            (3.0, pos(-1.7, 0.4, 2.2)),
        ] {
            let e = Edit::sphere(centre, r, EditOp::Remove, Material::Air);
            let y = w.mined_yield(&e);
            assert_eq!(y.len(), 1);
            assert_eq!(y[0].0, Material::Dirt);
            let want = e.volume() * 1500.0;
            let err = (y[0].1 - want).abs() / want;
            assert!(
                err < 0.02,
                "r {r}: {} kg vs {want} kg ({:.2}%)",
                y[0].1,
                err * 100.0
            );
        }
    }

    #[test]
    fn ore_yields_split_by_purity() {
        let mut w = flat_world(100.0, Material::OreIron);
        w.load(ChunkCoord::new(0, 0, 0));
        let e = Edit::sphere(pos(8.0, 8.0, 8.0), 2.0, EditOp::Remove, Material::Air);
        let y = w.mined_yield(&e);
        let get = |m| y.iter().find(|(k, _)| *k == m).map(|v| v.1).unwrap();
        let total = e.volume() * 2600.0;
        assert!((get(Material::OreIron) / total - 0.3).abs() < 0.01);
        assert!((get(Material::Rock) / total - 0.7).abs() < 0.02);
    }

    #[test]
    fn lod_chunks_take_edits_too() {
        let mut w = flat_world(4.0, Material::Dirt);
        let c = ChunkCoord::at_lod(0, 0, 0, 1);
        w.load(c);
        let before = w.chunk(c).unwrap().hash();
        let dirty = w.apply(&Edit::sphere(
            pos(10.0, 4.0, 10.0),
            3.0,
            EditOp::Remove,
            Material::Air,
        ));
        assert_eq!(dirty.as_slice(), &[c]);
        assert_ne!(w.chunk(c).unwrap().hash(), before);
    }
}
