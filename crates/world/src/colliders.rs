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

use fate_core::{CHUNK_SIZE, IVec3, JobHandle, JobPool, Vec3};
use fate_sim::{
    BodyDesc, BodyHandle, BodyKind, ColliderDesc, PhysicsWorld, PreparedCollider, Shape,
};
use serde::{Deserialize, Serialize};

use crate::mesher::{MeshInput, MeshOptions, input_version, surface_nets};
use crate::tuning::{ColliderBudget, EditTuning};
use crate::voxel::ChunkCoord;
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
}

struct Live {
    body: Option<BodyHandle>,
    version: u32,
}

/// A finished collider, relative to its chunk's minimum corner: the mesh
/// and its engine geometry (the trimesh BVH), both built in the job so the
/// main thread only inserts it.
struct Built {
    coord: ChunkCoord,
    version: u32,
    triangles: u32,
    collider: Option<PreparedCollider>,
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
    surface: BTreeMap<ChunkCoord, (u32, bool)>,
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
            pool: JobPool::global(),
            live: BTreeMap::new(),
            building: std::sync::Mutex::new(BTreeMap::new()),
            follow_at: 0,
            prepared: std::sync::Mutex::new(Vec::new()),
            surface: BTreeMap::new(),
        }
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

    /// The loaded LOD 0 chunks with a surface within `radius` of any focus.
    /// Whether a chunk has a surface is cached per chunk version, since the
    /// check scans every sample.
    fn wanted(
        &mut self,
        world: &WorldData,
        origin: IVec3,
        focus: &[Focus],
        radius: f32,
    ) -> BTreeSet<ChunkCoord> {
        if focus.is_empty() {
            return BTreeSet::new();
        }
        // One box around every focus, padded by the radius.
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for f in focus {
            lo = lo.min(f.pos);
            hi = hi.max(f.pos);
        }
        let o = origin.as_i64vec3();
        let lo = ((lo - Vec3::splat(radius)) / CHUNK_SIZE)
            .floor()
            .as_i64vec3()
            + o;
        let hi = ((hi + Vec3::splat(radius)) / CHUNK_SIZE)
            .floor()
            .as_i64vec3()
            + o;
        let near = (lo.z..=hi.z).flat_map(move |z| {
            (lo.y..=hi.y).flat_map(move |y| (lo.x..=hi.x).map(move |x| ChunkCoord::new(x, y, z)))
        });
        if self.surface.len() > 8192 {
            self.surface.clear();
        }
        let mut out = BTreeSet::new();
        for c in near {
            let Some(ch) = world.chunk(c) else { continue };
            if !focus
                .iter()
                .any(|f| chunk_distance(c, origin, f.pos) <= radius)
            {
                continue;
            }
            let has = match self.surface.get(&c) {
                Some((v, has)) if *v == ch.version => *has,
                _ => {
                    let has = !ch.is_uniform();
                    self.surface.insert(c, (ch.version, has));
                    has
                }
            };
            if has {
                out.insert(c);
            }
        }
        out
    }

    fn swap(&mut self, b: Built, origin: IVec3, physics: &mut dyn PhysicsWorld) -> u32 {
        let tris = b.triangles;
        let body = b.collider.map(|collider| {
            let pos = (b.coord.xyz() - origin.as_i64vec3()).as_vec3() * CHUNK_SIZE;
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
        // `radius_m`.
        let keep = self.wanted(world, origin, focus, b.radius_m + b.free_margin_m);
        let wanted: BTreeSet<ChunkCoord> = keep
            .iter()
            .filter(|c| {
                focus
                    .iter()
                    .any(|f| chunk_distance(**c, origin, f.pos) <= b.radius_m)
            })
            .copied()
            .collect();
        let mut stats = TickStats {
            wanted: wanted.len() as u32,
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

        let version = |c: &ChunkCoord| input_version(world, *c);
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
            let mut v: Vec<(bool, f32, ChunkCoord)> = wanted
                .iter()
                .filter(|c| live.get(c).map(|l| l.version) != version(c))
                .map(|c| (!under_wheel(*c), nearest(*c), *c))
                .collect();
            v.sort_by(|a, b| a.0.cmp(&b.0).then(a.1.total_cmp(&b.1)).then(a.2.cmp(&b.2)));
            v
        };

        let mut swapped = Vec::new();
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
                        || !wanted.contains(&built.coord)
                    {
                        continue;
                    }
                    swapped.push((built.coord, built.version));
                    stats.triangles += self.swap(built, origin, physics);
                }
                let next: Vec<JobHandle<Built>> = stale_list(&self.live)
                    .into_iter()
                    .take(b.max_rebuilds_per_frame as usize)
                    .filter_map(|(_, _, c)| MeshInput::gather(world, c))
                    .map(|input| self.pool.spawn(move || build(input)))
                    .collect();
                *self.prepared.get_mut().unwrap_or_else(|e| e.into_inner()) = next;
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
                let inputs: Vec<MeshInput> = due
                    .iter()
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
                building.retain(|c, _| wanted.contains(c));
                *self.building.get_mut().unwrap_or_else(|e| e.into_inner()) = building;
            }
        }
        if !matches!(self.mode, SwapMode::Live) {
            stats.rebuilds = swapped.len() as u32;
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
        stats.stale_under_wheels = after.iter().filter(|s| !s.0).count() as u32;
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
        let mut m = ColliderManager::default();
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
            m.history.iter().map(|h| h.rebuilds as usize).sum::<usize>()
        );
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
