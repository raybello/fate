//! Terrain for the clients' `terrain.*` scenes (FATE-27): residency around a
//! focus, meshing on the job pool, and mesh swaps in the renderer.
//!
//! Each frame: apply any scripted edit, turn world events into mesh
//! requests, start jobs, and upload finished meshes. A chunk keeps drawing
//! its old mesh until the new one is uploaded, then the old one is freed, so
//! nothing flashes. Each chunk is one mesh drawn by the terrain shader, which
//! blends the two materials each triangle carries (FATE-30).

use std::collections::BTreeMap;

use fate_core::{Mat4, Vec3, WorldPos};
use fate_render::{Frame, MaterialDesc, MaterialId, MeshData, MeshId, Renderer};
use fate_world::mesh_queue::{MeshQueue, MeshResult};
use fate_world::voxel::{I64Vec3, MAX_LOD};
use fate_world::worldgen::Generator;
use fate_world::{
    ChunkCoord, ChunkEvent, Edit, EditOp, Material, Residency, ResidencyConfig, WorldData,
};

// Native only: the web client never shows it, and it costs 38 KB gzipped.
#[cfg(not(target_arch = "wasm32"))]
#[path = "nav_view.rs"]
mod nav_view;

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

/// Whether chunks draw their water (FATE-137). Off only for before-and-after
/// captures and frame-time comparisons (`fate-client-native --no-water`).
pub static DRAW_WATER: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Whether game scenes draw the navmesh overlay (FATE-126,
/// `fate-client-native --nav`).
pub static SHOW_NAV: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

struct Shown {
    version: u32,
    mesh: MeshId,
    /// The chunk's water surface, if it keeps one (FATE-137).
    water: Option<MeshId>,
}

/// Render meshes for a set of chunks: the meshing queue and the uploaded
/// meshes. Shared by the terrain-only scenes and by scenarios that run the
/// game's terrain ([`GameTerrainView`]).
pub struct ChunkMeshes {
    queue: MeshQueue,
    shown: BTreeMap<ChunkCoord, Shown>,
    tint_lod: bool,
    /// Finished meshes waiting for the frame's upload budget.
    #[cfg(any(not(target_arch = "wasm32"), target_feature = "atomics"))]
    ready: std::collections::VecDeque<fate_world::mesh_queue::MeshResult>,
}

/// Native time per frame for uploading new chunks' meshes, ms (FATE-131):
/// after a burst of chunk loads, every finished mesh uploading in one
/// frame took up to 125 ms. Remeshes of chunks on screen (edits) are not
/// held back.
#[cfg(not(target_arch = "wasm32"))]
pub const NATIVE_UPLOAD_BUDGET_MS: f64 = 3.0;

/// Debug tints: LOD 0, 1, 2, 3 (FATE-128), and a chunk with a live collider.
const LOD_TINTS: [[f32; 4]; 4] = [
    [0.35, 0.55, 1.0, 0.55],
    [0.45, 1.0, 0.45, 0.55],
    [1.0, 0.7, 0.3, 0.55],
    [0.95, 0.4, 0.75, 0.55],
];
const COLLIDER_TINT: [f32; 4] = [0.15, 0.75, 1.0, 0.3];

impl ChunkMeshes {
    /// An empty set; `tint_lod` colours chunks by LOD.
    pub fn new(tint_lod: bool) -> Self {
        let mut queue = MeshQueue::new(fate_core::JobPool::global());
        // A coarser level per LOD 0 chunk, drawn far away (FATE-128).
        queue.coarse = true;
        Self {
            queue,
            shown: BTreeMap::new(),
            tint_lod,
            #[cfg(any(not(target_arch = "wasm32"), target_feature = "atomics"))]
            ready: Default::default(),
        }
    }

    /// Uploads a finished chunk (its terrain, and its water if any) and
    /// frees the meshes it replaces.
    fn upload(&mut self, r: &mut Renderer, res: &MeshResult) {
        let (c, version) = (res.coord, res.version);
        if self.shown.get(&c).is_some_and(|s| s.version > version) {
            return; // an older job finished late
        }
        let mesh = r.upload_terrain_mesh(&res.mesh);
        let water = res.water.as_ref().map(|w| r.upload_water_mesh(w));
        // Swap: the new meshes are live; now free the old ones.
        if let Some(old) = self.shown.insert(
            c,
            Shown {
                version,
                mesh,
                water,
            },
        ) {
            Self::free(r, &old);
        }
    }

    fn free(r: &mut Renderer, s: &Shown) {
        r.remove_mesh(s.mesh);
        if let Some(w) = s.water {
            r.remove_mesh(w);
        }
    }

    /// Starts the first terrain meshes. The threaded browser uploads their
    /// results as the frame loop polls the queue.
    fn prime(&mut self, r: &mut Renderer, world: &WorldData, focus: WorldPos) {
        #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
        let ready = {
            self.queue.pump(world, focus);
            self.queue.poll()
        };
        #[cfg(not(all(target_arch = "wasm32", target_feature = "atomics")))]
        let ready = self.queue.finish(world, focus);
        for res in ready {
            self.upload(r, &res);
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
                Self::free(r, &old);
            }
        }
        // Headless captures (`WAIT_FOR_MODELS`) mesh and upload everything
        // pending before the frame, as `prime` does at start: a captured frame
        // must not depend on how fast the machine meshes or uploads. On CI's
        // software Vulkan, chunks a residency refresh loaded a few ticks
        // earlier were still meshing at the visual check's capture tick.
        #[cfg(not(target_arch = "wasm32"))]
        if crate::demo::showcase::WAIT_FOR_MODELS.load(std::sync::atomic::Ordering::Relaxed) {
            for res in self.ready.drain(..).collect::<Vec<_>>() {
                if world.is_loaded(res.coord) {
                    self.upload(r, &res);
                }
            }
            for res in self.queue.finish(world, focus) {
                self.upload(r, &res);
            }
            return;
        }
        #[cfg(not(target_arch = "wasm32"))]
        {
            {
                let _p = fate_core::prof::span("terrain mesh pump");
                self.queue.pump(world, focus);
            }
            let _p = fate_core::prof::span("terrain mesh upload");
            for res in self.queue.poll_dirty() {
                if self.shown.contains_key(&res.coord) {
                    self.upload(r, &res);
                } else {
                    self.ready.push_back(res);
                }
            }
            let t0 = crate::demo::clock_ms();
            while crate::demo::clock_ms() - t0 < NATIVE_UPLOAD_BUDGET_MS {
                let Some(res) = self.ready.pop_front() else {
                    break;
                };
                if world.is_loaded(res.coord) {
                    self.upload(r, &res);
                }
            }
        }
        #[cfg(all(target_arch = "wasm32", target_feature = "atomics"))]
        {
            self.ready.extend(self.queue.poll());
            let budget = crate::demo::stream_budget(crate::demo::WEB_MESH_BUDGET_MS);
            let t0 = crate::demo::clock_ms();
            while crate::demo::clock_ms() - t0 < budget {
                let Some(res) = self.ready.pop_front() else {
                    self.queue.pump(world, focus);
                    break;
                };
                if world.is_loaded(res.coord) {
                    self.upload(r, &res);
                }
            }
        }
        // The single-threaded web build meshes inline, so it meshes within
        // the frame's shared streaming deadline (FATE-124, FATE-131).
        #[cfg(all(target_arch = "wasm32", not(target_feature = "atomics")))]
        {
            let budget = crate::demo::stream_budget(crate::demo::WEB_MESH_BUDGET_MS);
            if budget <= 0.0 {
                return;
            }
            let t0 = crate::demo::clock_ms();
            loop {
                let started = self.queue.pump(world, focus);
                for res in self.queue.poll() {
                    self.upload(r, &res);
                }
                if started == 0 || crate::demo::clock_ms() - t0 >= budget {
                    break;
                }
            }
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
            let tint = if collider(*c) {
                COLLIDER_TINT
            } else if self.tint_lod {
                LOD_TINTS[usize::from(c.lod.min(3))]
            } else {
                [0.0; 4]
            };
            f.draw_terrain_tinted(s.mesh, Mat4::from_translation(o), tint);
            if let Some(w) = s.water
                && DRAW_WATER.load(std::sync::atomic::Ordering::Relaxed)
            {
                f.draw_water(w, Mat4::from_translation(o));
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
    terrain: Generator,
    /// Prefab pieces as boxes: mesh, material, transform relative to the focus chunk.
    prefabs: Vec<(MeshId, MaterialId, Mat4)>,
    /// Whether [`TerrainView::prime`] uploads the generator's prefabs.
    /// Edits waiting for their chunks' meshes: (chunks, start ms, frame).
    waiting: Vec<PendingEdit>,
    dig: Option<u64>,
    frame: u64,
    /// Edit-to-upload latencies, ms (native) or frames (web).
    pub latencies: Vec<f64>,
}

impl TerrainView {
    /// Where the showcase edits are (a crater, a trench and a rock pile), on
    /// open ground east of the Dead Town.
    pub const SHOWCASE: (f32, f32) = (230.0, 40.0);

    /// The generated world for `seed`, around `(x, z)`, with residency rings
    /// scaled to `rings` (metres for LOD 0, 1, 2). `tint_lod` colours chunks
    /// by LOD; `dig` digs a trench in the town, one shovel every that many
    /// frames.
    pub fn new(
        seed: u64,
        at: (f32, f32),
        rings: [f32; 3],
        tint_lod: bool,
        dig: Option<u64>,
    ) -> Self {
        let terrain = Generator::new(seed);
        let mut world = WorldData::new(seed, Box::new(terrain.clone()));
        let mut residency = Residency::new(ResidencyConfig {
            rings,
            loads_per_update: usize::MAX,
            ..Default::default()
        });
        let focus = WorldPos::new(
            I64Vec3::ZERO,
            Vec3::new(at.0, terrain.column(at.0, at.1).height, at.1),
        );
        residency.update(&mut world, focus);
        let ground = |x: f32, z: f32, dy: f32| {
            WorldPos::new(
                I64Vec3::ZERO,
                Vec3::new(x, terrain.column(x, z).height + dy, z),
            )
        };
        // A crater, a trench of shovel digs, and a rock pile, as in FATE-26.
        let (ex, ez) = Self::SHOWCASE;
        world.apply(&Edit::sphere(
            ground(ex - 18.0, ez + 10.0, 0.5),
            5.0,
            EditOp::Remove,
            Material::Air,
        ));
        for k in 0..14 {
            let x = ex + 6.0 + k as f32 * 1.2;
            world.apply(&Edit::sphere(
                ground(x, ez + 14.0, 0.0),
                1.0,
                EditOp::Remove,
                Material::Air,
            ));
        }
        world.apply(&Edit::sphere(
            ground(ex - 6.0, ez + 22.0, 0.0),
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
            prefabs: Vec::new(),
            waiting: Vec::new(),
            dig,
            frame: 0,
            latencies: Vec::new(),
        }
    }

    /// Ground height at `(x, z)`, metres.
    pub fn height(&self, x: f32, z: f32) -> f32 {
        self.ground(x, z)
    }

    /// Ground height at `(x, z)`.
    pub fn ground(&self, x: f32, z: f32) -> f32 {
        self.terrain.column(x, z).height
    }

    /// Where the generator placed prefabs whose id starts with `prefix`, in
    /// view metres (relative to [`TerrainView::origin_offset`]), with their
    /// rotation.
    pub fn placements(&self, prefix: &str) -> Vec<(Vec3, fate_core::Quat)> {
        self.terrain
            .placements()
            .iter()
            .filter(|p| p.prefab_id.starts_with(prefix))
            .map(|p| {
                let at = (p.pos.chunk - self.focus.chunk).as_vec3() * fate_core::CHUNK_SIZE
                    + p.pos.local;
                (at, p.rot)
            })
            .collect()
    }

    /// The focus chunk's minimum corner, which the view's metres are relative to.
    pub fn origin_offset(&self) -> Vec3 {
        self.focus.chunk.as_vec3() * fate_core::CHUNK_SIZE
    }

    /// Meshes everything queued before the first frame, so screenshots and
    /// the first view are complete.
    pub fn prime(&mut self, r: &mut Renderer) {
        self.meshes.prime(r, &self.world, self.focus);
        // The generator's prefab placements, as boxes until the art arrives.
        let mut mats: BTreeMap<[u32; 3], MaterialId> = BTreeMap::new();
        let placements = self.terrain.placements();
        for pl in placements {
            let Some(def) = fate_world::prefab::get(&pl.prefab_id) else {
                continue;
            };
            let base =
                (pl.pos.chunk - self.focus.chunk).as_vec3() * fate_core::CHUNK_SIZE + pl.pos.local;
            let at = Mat4::from_rotation_translation(pl.rot, base);
            for piece in &def.pieces {
                let (cr, cg, cb) = piece.colour;
                let key = [cr.to_bits(), cg.to_bits(), cb.to_bits()];
                let mat = *mats.entry(key).or_insert_with(|| {
                    r.upload_material(&MaterialDesc {
                        roughness: 0.85,
                        ..MaterialDesc::solid([cr, cg, cb])
                    })
                });
                let mesh = r.upload_mesh(&MeshData::cuboid(piece.half));
                self.prefabs
                    .push((mesh, mat, at * Mat4::from_translation(piece.offset)));
            }
        }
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
            let p = WorldPos::new(I64Vec3::ZERO, Vec3::new(x, self.ground(x, z), z));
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
            .draw(f, self.residency.drawn().iter(), self.focus.chunk, |_| {
                false
            });
        for (mesh, mat, m) in &self.prefabs {
            f.draw(*mesh, *mat, *m);
        }
    }

    /// A status line for the overlay.
    pub fn status(&self) -> String {
        let last = self.latencies.last().copied().unwrap_or(0.0);
        format!(
            "CHUNKS {} MESHED {} QUEUE {}  EDIT->SCREEN {:.1} MS",
            self.residency.drawn().len(),
            self.meshes.shown.len(),
            self.meshes.queue.pending() + self.meshes.queue.in_flight(),
            last
        )
    }
}

/// The chunks to draw for the `wanted` set: each one that has a mesh, and for
/// one still loading, whatever covered its ground before (the coarser chunk
/// around it, or the finer ones inside), so a chunk changing LOD leaves no
/// hole while its new mesh is made.
fn standing_in(wanted: &[ChunkCoord], has: impl Fn(ChunkCoord) -> bool) -> Vec<ChunkCoord> {
    let mut out = std::collections::BTreeSet::new();
    for &c in wanted {
        if has(c) {
            out.insert(c);
            continue;
        }
        let coarser = (1..=MAX_LOD - c.lod)
            .map(|k| ChunkCoord::at_lod(c.x >> k, c.y >> k, c.z >> k, c.lod + k))
            .find(|p| has(*p));
        if let Some(p) = coarser {
            out.insert(p);
            continue;
        }
        if c.lod > 0 {
            let finer = (0..8).map(|i| {
                let at = |v: i64, bit: i64| v * 2 + ((i >> bit) & 1);
                ChunkCoord::at_lod(at(c.x, 0), at(c.y, 1), at(c.z, 2), c.lod - 1)
            });
            out.extend(finer.filter(|f| has(*f)));
        }
    }
    out.into_iter().collect()
}

/// Terrain within this distance of the view is meshed before the first
/// frame, m (FATE-124); farther chunks are meshed over the next frames.
pub const FIRST_FRAME_MESH_M: f32 = 48.0;

/// The game's terrain in a scenario that runs it (`test.dig.drive`): meshes
/// the [`fate_game::terrain::Terrain`] world as it changes, and tints chunks
/// that have a live collider.
pub struct GameTerrainView {
    meshes: ChunkMeshes,
    /// Until it is primed: how many chunks that meshes, those to queue after
    /// it, and the time it has taken, ms.
    near: usize,
    far_chunks: Vec<ChunkCoord>,
    prime_ms: f64,
    /// Tint chunks with a live collider (a debug view for the dig tests; off
    /// in Mission 1, where it hid the roads).
    pub tint_colliders: bool,
    /// Draw past LOD 0, out to the last residency ring (FATE-128,
    /// `far_terrain` in `data/graphics.ron`).
    pub far: bool,
    /// The navmesh overlay (FATE-126), when shown.
    #[cfg(not(target_arch = "wasm32"))]
    nav: Option<nav_view::NavView>,
}

impl GameTerrainView {
    /// Starts viewing the terrain in `app`, if it has any, with the chunks
    /// around the view queued: [`prime`](Self::prime) meshes them.
    pub fn queued(app: &mut fate_core::App) -> Option<Self> {
        let mut t = app
            .world
            .get_resource_mut::<fate_game::terrain::Terrain>()?;
        t.keep_events = true;
        t.events.clear();
        let mut meshes = ChunkMeshes::new(false);
        // Only the chunks around the view are meshed before the first frame
        // (FATE-124); the rest arrive over the next frames, nearest first.
        let focus = WorldPos::default();
        let (near, far): (Vec<ChunkCoord>, Vec<ChunkCoord>) = t
            .world
            .chunks()
            .map(|(c, _)| *c)
            .partition(|c| fate_world::mesh_queue::distance(focus, *c) <= FIRST_FRAME_MESH_M);
        for c in &near {
            meshes.queue.request(*c, false);
        }
        Some(Self {
            meshes,
            near: near.len(),
            far_chunks: far,
            prime_ms: 0.0,
            tint_colliders: true,
            far: fate_render::GraphicsTable::builtin().far_terrain,
            #[cfg(not(target_arch = "wasm32"))]
            nav: None,
        })
    }

    /// Meshes the chunks around the view until `slice` is over; true once
    /// they are all in, and the rest are queued.
    pub fn prime(
        &mut self,
        r: &mut Renderer,
        app: &fate_core::App,
        slice: &fate_core::Slice,
    ) -> bool {
        let Some(t) = app.world.get_resource::<fate_game::terrain::Terrain>() else {
            return true;
        };
        let focus = WorldPos::default();
        let t0 = crate::demo::clock_ms();
        if slice.is_whole() {
            self.meshes.prime(r, &t.world, focus);
        }
        // Whole, `prime` did them all; a threaded browser polls for them in
        // the frames to come instead of waiting here.
        while !slice.is_whole() && !self.meshes.queue.is_idle() {
            self.meshes.queue.pump(&t.world, focus);
            for res in self.meshes.queue.poll() {
                self.meshes.upload(r, &res);
            }
            if slice.over() {
                self.prime_ms += crate::demo::clock_ms() - t0;
                return false;
            }
        }
        self.prime_ms += crate::demo::clock_ms() - t0;
        let far = std::mem::take(&mut self.far_chunks);
        tracing::info!(
            "terrain: {} chunks meshed before the first frame in {:.0} ms, {} queued",
            self.near,
            self.prime_ms,
            far.len()
        );
        for c in far {
            self.meshes.queue.request(c, false);
        }
        #[cfg(not(target_arch = "wasm32"))]
        if SHOW_NAV.load(std::sync::atomic::Ordering::Relaxed) {
            self.nav = Some(nav_view::NavView::new(r));
        }
        true
    }

    /// Remeshes what changed since the last frame. The navmesh
    /// overlay shows the tiles around `focus`, or around the player.
    pub fn frame(&mut self, r: &mut Renderer, app: &mut fate_core::App, focus: Option<Vec3>) {
        let Some(mut t) = app.world.get_resource_mut::<fate_game::terrain::Terrain>() else {
            return;
        };
        let events = std::mem::take(&mut t.events);
        let origin = *app.world.resource::<fate_core::WorldOrigin>();
        let t = app.world.resource::<fate_game::terrain::Terrain>();
        // Dug channels fill once the camp has water (FATE-137).
        self.meshes
            .queue
            .set_channels(&t.world, fate_game::channel::water_channels(&app.world));
        self.meshes
            .update(r, &t.world, &events, origin.to_world(Vec3::ZERO));
        #[cfg(target_arch = "wasm32")]
        let _ = focus;
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(n) = self.nav.as_mut() {
            let player = || {
                use fate_sim::PhysicsWorld;
                let (body, _) = t.focus.first()?;
                let p = app.world.get_resource::<fate_game::physics::Physics>()?;
                Some(p.world.body_state(*body).pos)
            };
            let at = focus.or_else(player).unwrap_or(Vec3::ZERO);
            n.update(r, &t.world, &events, origin.to_world(at).chunk);
        }
    }

    /// Draws the loaded LOD 0 chunks, or with [`far`](Self::far) every ring's,
    /// tinting those with a live collider.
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
        let chunks: Vec<ChunkCoord> = if self.far {
            standing_in(t.residency.drawn(), |c| self.meshes.shown.contains_key(&c))
        } else {
            t.world
                .chunks()
                .map(|(c, _)| *c)
                .filter(|c| c.lod == 0)
                .collect()
        };
        self.meshes.draw(f, chunks.iter(), origin, |c| {
            self.tint_colliders && live.contains(&c)
        });
        #[cfg(not(target_arch = "wasm32"))]
        if let Some(n) = &self.nav {
            n.draw(f, origin);
        }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_chunk_changing_lod_is_stood_in_for() {
        let near = ChunkCoord::at_lod(-3, 0, 5, 0);
        let mid = ChunkCoord::at_lod(-2, 0, 2, 1);
        let far = ChunkCoord::at_lod(4, 0, 4, 2);
        // All there: each draws itself.
        assert_eq!(standing_in(&[near, far], |_| true), [near, far]);
        // Driving towards it: the coarse chunk stays until the fine one is in.
        assert_eq!(standing_in(&[near], |c| c == mid), [mid]);
        // Driving away: the fine ones stay until the coarse one is in.
        assert_eq!(standing_in(&[mid], |c| c == near), [near]);
        // Nothing yet.
        assert!(standing_in(&[near, far], |_| false).is_empty());
    }
}
