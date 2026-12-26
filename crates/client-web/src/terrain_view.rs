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
    ChunkCoord, Edit, EditOp, Material, MaterialTable, Residency, ResidencyConfig, WorldData,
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
    parts: Vec<(MeshId, MaterialId)>,
}

/// A live terrain view.
pub struct TerrainView {
    /// The world.
    pub world: WorldData,
    residency: Residency,
    queue: MeshQueue,
    focus: WorldPos,
    shown: BTreeMap<ChunkCoord, Shown>,
    materials: BTreeMap<(Material, u8), MaterialId>,
    tint_lod: bool,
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
        let mut queue = MeshQueue::new(fate_core::JobPool::global());
        let ev = world.drain_events();
        queue.handle_events(&world, &ev);
        Self {
            world,
            residency,
            queue,
            focus,
            shown: BTreeMap::new(),
            materials: BTreeMap::new(),
            tint_lod,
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
        let done = self.queue.finish(&self.world, self.focus);
        for res in done {
            self.upload(r, res.coord, res.version, &res.mesh);
        }
    }

    fn material(&mut self, r: &mut Renderer, m: Material, lod: u8) -> MaterialId {
        let key = (m, if self.tint_lod { lod } else { 0 });
        if let Some(id) = self.materials.get(&key) {
            return *id;
        }
        let p = MaterialTable::builtin().get(m);
        let mut rgb = p.map_or((1.0, 0.0, 1.0), |p| p.colour);
        if self.tint_lod {
            let t = [(0.35, 0.55, 1.0), (0.45, 1.0, 0.45), (1.0, 0.7, 0.3)][lod.min(2) as usize];
            rgb = (
                rgb.0 * 0.4 + t.0 * 0.6,
                rgb.1 * 0.4 + t.1 * 0.6,
                rgb.2 * 0.4 + t.2 * 0.6,
            );
        }
        let id = r.upload_material(&MaterialDesc {
            roughness: 0.9,
            ..MaterialDesc::solid([rgb.0, rgb.1, rgb.2])
        });
        self.materials.insert(key, id);
        id
    }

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
        for (m, part) in by {
            let mat = self.material(r, m, c.lod);
            parts.push((r.upload_mesh(&part), mat));
        }
        // Swap: the new parts are live; now free the old ones.
        if let Some(old) = self.shown.insert(c, Shown { version, parts }) {
            for (id, _) in old.parts {
                r.remove_mesh(id);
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
        self.queue.handle_events(&self.world, &ev);
        for c in ev.iter().filter_map(|e| match e {
            fate_world::ChunkEvent::Evicted(c) => Some(*c),
            _ => None,
        }) {
            if let Some(old) = self.shown.remove(&c) {
                for (id, _) in old.parts {
                    r.remove_mesh(id);
                }
            }
        }
        self.queue.pump(&self.world, self.focus);
        #[cfg(not(target_arch = "wasm32"))]
        let results = self.queue.poll_dirty();
        #[cfg(target_arch = "wasm32")]
        let results = self.queue.poll();
        for res in results {
            self.upload(r, res.coord, res.version, &res.mesh);
        }
        // An edit is visible once every chunk it dirtied shows its version.
        let (frame, shown) = (self.frame, &self.shown);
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
        for c in self.residency.wanted() {
            if let Some(s) = self.shown.get(c) {
                let o = (c.min_lod0() - self.focus.chunk).as_vec3() * fate_core::CHUNK_SIZE;
                for (mesh, mat) in &s.parts {
                    f.draw(*mesh, *mat, Mat4::from_translation(o));
                }
            }
        }
    }

    /// A status line for the overlay.
    pub fn status(&self) -> String {
        let last = self.latencies.last().copied().unwrap_or(0.0);
        format!(
            "CHUNKS {} MESHED {} QUEUE {}  EDIT->SCREEN {:.1} MS",
            self.residency.wanted().len(),
            self.shown.len(),
            self.queue.pending() + self.queue.in_flight(),
            last
        )
    }
}
