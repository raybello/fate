//! Terrain for the clients' `terrain.*` scenes (FATE-27): residency around a
//! focus, meshing on the job pool, and mesh swaps in the renderer.
//!
//! Each frame: apply any scripted edit, turn world events into mesh
//! requests, start jobs, and upload finished meshes. A chunk keeps drawing
//! its old mesh until the new one is uploaded, then the old one is freed, so
//! nothing flashes. The renderer has no terrain shader yet (FATE-30), so each
//! chunk is split into one mesh per shown material.

use std::collections::BTreeMap;

use fate_core::{Mat4, Vec3, WorldPos};
use fate_render::{Frame, MaterialDesc, MaterialId, MeshData, MeshId, Renderer};
use fate_world::mesh_queue::MeshQueue;
use fate_world::source::TestTerrain;
use fate_world::voxel::I64Vec3;
use fate_world::{
    ChunkCoord, ChunkEvent, Edit, EditOp, Material, MaterialTable, Residency, ResidencyConfig,
    WorldData,
};

/// Wall clock in ms where one exists (native); edit latency is not timed on
/// the web.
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

/// An edit waiting to be visible: the (chunk, version) pairs it needs, the
/// start time in ms where a clock exists, and the frame it was applied.
type PendingEdit = (Vec<(ChunkCoord, u32)>, Option<f64>, u64);

struct Shown {
    version: u32,
    /// Each part's mesh, its material and the chunk's LOD.
    parts: Vec<(MeshId, Material)>,
}

/// Render meshes for a set of chunks: the meshing queue, the uploaded parts
/// and the debug materials. Shared by the terrain-only scenes and by
/// scenarios that run the game's terrain ([`GameTerrainView`]).
pub struct ChunkMeshes {
    queue: MeshQueue,
    shown: BTreeMap<ChunkCoord, Shown>,
    /// Material ids by (voxel material, variant): 0 plain, 1 to 3 tinted by
    /// LOD, 4 tinted to mark a live collider.
    materials: BTreeMap<(Material, u8), MaterialId>,
    tint_lod: bool,
}

const VARIANT_COLLIDER: u8 = 4;

impl ChunkMeshes {
    /// An empty set; `tint_lod` colours chunks by LOD.
    pub fn new(tint_lod: bool) -> Self {
        Self {
            queue: MeshQueue::new(fate_core::JobPool::global()),
            shown: BTreeMap::new(),
            materials: BTreeMap::new(),
            tint_lod,
        }
    }

    fn ensure_material(&mut self, r: &mut Renderer, m: Material, variant: u8) {
        if self.materials.contains_key(&(m, variant)) {
            return;
        }
        let p = MaterialTable::builtin().get(m);
        let mut rgb = p.map_or((1.0, 0.0, 1.0), |p| p.colour);
        let tint = match variant {
            1..=3 => {
                Some([(0.35, 0.55, 1.0), (0.45, 1.0, 0.45), (1.0, 0.7, 0.3)][variant as usize - 1])
            }
            VARIANT_COLLIDER => Some((0.15, 0.75, 1.0)),
            _ => None,
        };
        let k = if variant == VARIANT_COLLIDER {
            0.3
        } else {
            0.55
        };
        if let Some(t) = tint {
            rgb = (
                rgb.0 * (1.0 - k) + t.0 * k,
                rgb.1 * (1.0 - k) + t.1 * k,
                rgb.2 * (1.0 - k) + t.2 * k,
            );
        }
        let id = r.upload_material(&MaterialDesc {
            roughness: 0.9,
            ..MaterialDesc::solid([rgb.0, rgb.1, rgb.2])
        });
        self.materials.insert((m, variant), id);
    }

    fn variant(&self, lod: u8) -> u8 {
        if self.tint_lod { lod.min(2) + 1 } else { 0 }
    }

    /// Uploads a finished mesh for chunk `c` and frees the one it replaces.
    fn upload(&mut self, r: &mut Renderer, c: ChunkCoord, version: u32, mesh: &MeshData) {
        if self.shown.get(&c).is_some_and(|s| s.version > version) {
            return; // an older job finished late
        }
        // Split by each triangle's dominant material (`a` of its blend pair).
        let mut by: BTreeMap<Material, MeshData> = BTreeMap::new();
        let blend = mesh.blend.as_deref().unwrap_or(&[]);
        for t in mesh.indices.chunks(3) {
            let m = blend
                .get(t[0] as usize)
                .map_or(Material::Dirt, |b| Material::from_id(b[0]));
            let dst = by.entry(m).or_default();
            for &i in t {
                dst.indices.push(dst.positions.len() as u32);
                dst.positions.push(mesh.positions[i as usize]);
                dst.normals.push(mesh.normals[i as usize]);
                dst.uvs.push(mesh.uvs[i as usize]);
            }
        }
        let mut parts = Vec::new();
        let variant = self.variant(c.lod);
        for (m, part) in by {
            self.ensure_material(r, m, variant);
            self.ensure_material(r, m, VARIANT_COLLIDER);
            parts.push((r.upload_mesh(&part), m));
        }
        // Swap: the new parts are live; now free the old ones.
        if let Some(old) = self.shown.insert(c, Shown { version, parts }) {
            for (id, _) in old.parts {
                r.remove_mesh(id);
            }
        }
    }

    /// Meshes everything queued, blocking; for the first frame.
    fn prime(&mut self, r: &mut Renderer, world: &WorldData, focus: WorldPos) {
        for res in self.queue.finish(world, focus) {
            self.upload(r, res.coord, res.version, &res.mesh);
        }
    }

    /// Queues remeshing for `events`, frees evicted chunks, starts jobs and
    /// uploads what finished.
    fn update(
        &mut self,
        r: &mut Renderer,
        world: &WorldData,
        events: &[ChunkEvent],
        focus: WorldPos,
    ) {
        self.queue.handle_events(world, events);
        for c in events.iter().filter_map(|e| match e {
            ChunkEvent::Evicted(c) => Some(*c),
            _ => None,
        }) {
            if let Some(old) = self.shown.remove(&c) {
                for (id, _) in old.parts {
                    r.remove_mesh(id);
                }
            }
        }
        self.queue.pump(world, focus);
        #[cfg(not(target_arch = "wasm32"))]
        let results = self.queue.poll_dirty();
        #[cfg(target_arch = "wasm32")]
        let results = self.queue.poll();
        for res in results {
            self.upload(r, res.coord, res.version, &res.mesh);
        }
    }

    /// Draws `chunks` that have meshes, relative to LOD 0 chunk `origin`.
    /// Chunks for which `collider` is true are tinted.
    fn draw<'a>(
        &self,
        f: &mut Frame,
        chunks: impl Iterator<Item = &'a ChunkCoord>,
        origin: I64Vec3,
        collider: impl Fn(ChunkCoord) -> bool,
    ) {
        for c in chunks {
            let Some(s) = self.shown.get(c) else { continue };
            let o = (c.min_lod0() - origin).as_vec3() * fate_core::CHUNK_SIZE;
            let variant = if collider(*c) {
                VARIANT_COLLIDER
            } else {
                self.variant(c.lod)
            };
            for (mesh, m) in &s.parts {
                if let Some(mat) = self.materials.get(&(*m, variant)) {
                    f.draw(*mesh, *mat, Mat4::from_translation(o));
                }
            }
        }
    }
}

/// A live terrain view.
pub struct TerrainView {
    /// The world.
    pub world: WorldData,
    residency: Residency,
    meshes: ChunkMeshes,
    focus: WorldPos,
    terrain: TestTerrain,
    /// Edits waiting for their chunks' meshes: (chunks, start ms, frame).
    waiting: Vec<PendingEdit>,
    dig: Option<u64>,
    frame: u64,
    /// Edit-to-upload latencies, ms (native) or frames (web).
    pub latencies: Vec<f64>,
}

impl TerrainView {
    /// The test terrain for `seed`, with residency rings scaled to `rings`
    /// (metres for LOD 0, 1, 2). `tint_lod` colours chunks by LOD; `dig`
    /// digs a trench, one shovel every that many frames.
    pub fn new(seed: u64, rings: [f32; 3], tint_lod: bool, dig: Option<u64>) -> Self {
        let terrain = TestTerrain::new(seed);
        let mut world = WorldData::new(seed, Box::new(terrain));
        let mut residency = Residency::new(ResidencyConfig {
            rings,
            loads_per_update: usize::MAX,
            ..Default::default()
        });
        let focus = WorldPos::default();
        residency.update(&mut world, focus);
        let at = |x: f32, z: f32, dy: f32| {
            WorldPos::new(I64Vec3::ZERO, Vec3::new(x, terrain.height(x, z) + dy, z))
        };
        // A crater, a trench of shovel digs, and a rock pile, as in FATE-26.
        world.apply(&Edit::sphere(
            at(-18.0, 10.0, 0.5),
            5.0,
            EditOp::Remove,
            Material::Air,
        ));
        for k in 0..14 {
            let x = 6.0 + k as f32 * 1.2;
            world.apply(&Edit::sphere(
                at(x, 14.0, 0.0),
                1.0,
                EditOp::Remove,
                Material::Air,
            ));
        }
        world.apply(&Edit::sphere(
            at(-6.0, 22.0, 0.0),
            3.0,
            EditOp::Add,
            Material::Rock,
        ));
        let mut meshes = ChunkMeshes::new(tint_lod);
        let ev = world.drain_events();
        meshes.queue.handle_events(&world, &ev);
        Self {
            world,
            residency,
            meshes,
            focus,
            terrain,
            waiting: Vec::new(),
            dig,
            frame: 0,
            latencies: Vec::new(),
        }
    }

    /// Meshes everything queued before the first frame, so screenshots and
    /// the first view are complete.
    pub fn prime(&mut self, r: &mut Renderer) {
        self.meshes.prime(r, &self.world, self.focus);
    }

    /// One frame: edits, residency, jobs, uploads, then draw calls into `f`.
    pub fn frame(&mut self, r: &mut Renderer) {
        self.frame += 1;
        if let Some(every) = self.dig
            && self.frame.is_multiple_of(every)
        {
            let k = (self.frame / every) as f32;
            let (x, z) = (
                -10.0 + (k * 0.9) % 40.0,
                2.0 + (k * 0.9 / 40.0).floor() * 3.0,
            );
            let p = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, self.terrain.height(x, z), z));
            let dirty = self
                .world
                .apply(&Edit::sphere(p, 1.0, EditOp::Remove, Material::Air));
            let want: Vec<(ChunkCoord, u32)> = dirty
                .iter()
                .filter_map(|c| self.world.chunk(*c).map(|ch| (*c, ch.version)))
                .collect();
            self.waiting.push((want, now_ms(), self.frame));
        }
        self.residency.update(&mut self.world, self.focus);
        let ev = self.world.drain_events();
        self.meshes.update(r, &self.world, &ev, self.focus);
        // An edit is visible once every chunk it dirtied shows its version.
        let (frame, shown) = (self.frame, &self.meshes.shown);
        let mut done = Vec::new();
        self.waiting.retain(|(want, start, at)| {
            let ok = want
                .iter()
                .all(|(c, v)| shown.get(c).is_some_and(|s| s.version >= *v));
            if ok {
                done.push(match (start, now_ms()) {
                    (Some(s), Some(n)) => n - s,
                    _ => (frame - at) as f64,
                });
            }
            !ok
        });
        self.latencies.extend(done);
    }

    /// Draws the wanted chunks that have meshes.
    pub fn draw(&self, f: &mut Frame) {
        self.meshes
            .draw(f, self.residency.wanted().iter(), self.focus.chunk, |_| {
                false
            });
    }

    /// A status line for the overlay.
    pub fn status(&self) -> String {
        let last = self.latencies.last().copied().unwrap_or(0.0);
        format!(
            "CHUNKS {} MESHED {} QUEUE {}  EDIT->SCREEN {:.1} MS",
            self.residency.wanted().len(),
            self.meshes.shown.len(),
            self.meshes.queue.pending() + self.meshes.queue.in_flight(),
            last
        )
    }
}

/// The game's terrain in a scenario that runs it (`test.dig.drive`): meshes
/// the [`fate_game::terrain::Terrain`] world as it changes, and tints chunks
/// that have a live collider.
pub struct GameTerrainView {
    meshes: ChunkMeshes,
}

impl GameTerrainView {
    /// Starts viewing the terrain in `app` and meshes what is loaded.
    pub fn new(r: &mut Renderer, app: &mut fate_core::App) -> Option<Self> {
        let mut t = app
            .world
            .get_resource_mut::<fate_game::terrain::Terrain>()?;
        t.keep_events = true;
        let mut meshes = ChunkMeshes::new(false);
        let chunks: Vec<ChunkCoord> = t.world.chunks().map(|(c, _)| *c).collect();
        for c in chunks {
            meshes.queue.request(c, false);
        }
        t.events.clear();
        meshes.prime(r, &t.world, WorldPos::default());
        Some(Self { meshes })
    }

    /// Remeshes what changed since the last frame.
    pub fn frame(&mut self, r: &mut Renderer, app: &mut fate_core::App) {
        let Some(mut t) = app.world.get_resource_mut::<fate_game::terrain::Terrain>() else {
            return;
        };
        let events = std::mem::take(&mut t.events);
        let origin = *app.world.resource::<fate_core::WorldOrigin>();
        let t = app.world.resource::<fate_game::terrain::Terrain>();
        self.meshes
            .update(r, &t.world, &events, origin.to_world(Vec3::ZERO));
    }

    /// Draws the loaded LOD 0 chunks, tinting those with a live collider.
    pub fn draw(&self, f: &mut Frame, app: &fate_core::App) {
        let Some(t) = app.world.get_resource::<fate_game::terrain::Terrain>() else {
            return;
        };
        let origin = app
            .world
            .resource::<fate_core::WorldOrigin>()
            .0
            .as_i64vec3();
        let live: std::collections::BTreeSet<ChunkCoord> =
            t.colliders.live().map(|(c, _)| c).collect();
        let chunks: Vec<ChunkCoord> = t
            .world
            .chunks()
            .map(|(c, _)| *c)
            .filter(|c| c.lod == 0)
            .collect();
        self.meshes
            .draw(f, chunks.iter(), origin, |c| live.contains(&c));
    }

    /// A status line for the overlay.
    pub fn status(&self, app: &fate_core::App) -> String {
        let Some(t) = app.world.get_resource::<fate_game::terrain::Terrain>() else {
            return String::new();
        };
        let last = t.colliders.history.last().copied().unwrap_or_default();
        format!(
            "COLLIDERS {} REBUILDS {} {:.2} MS  EDITS {}  CLUMPS {}/{}",
            t.colliders.live().count(),
            last.rebuilds,
            last.ms,
            t.stats.edits,
            t.clumps.len(),
            t.stats.clumps_spawned
        )
    }
}
