//! The navmesh debug overlay (FATE-126): polygon edges in cyan, walls and
//! drops in orange, over the game's terrain near the camera. A tile is
//! rebuilt when one of its chunks changes, at most [`PER_FRAME`] a frame.
//! This is the view's own copy of the mesh, so it never touches the sim.

use std::collections::{BTreeMap, BTreeSet};

use fate_core::Mat4;
use fate_core::math::I64Vec3;
use fate_render::{Frame, MaterialDesc, MaterialId, MeshId, Renderer};
use fate_world::nav::{self, TileCoord, TileInput};
use fate_world::{ChunkEvent, WorldData};

/// Tiles shown on each side of the focus's.
const RADIUS: i64 = 3;
/// Tiles built per frame.
const PER_FRAME: usize = 4;
/// Height off the ground, m.
const LIFT: f32 = 0.12;

struct Shown {
    origin: I64Vec3,
    meshes: Vec<(MeshId, MaterialId)>,
}

/// The overlay's tiles.
pub struct NavView {
    inner: MaterialId,
    walls: MaterialId,
    tiles: BTreeMap<TileCoord, Shown>,
    stale: BTreeSet<TileCoord>,
}

impl NavView {
    /// An empty overlay.
    pub fn new(r: &mut Renderer) -> Self {
        let mut glow = |c: [f32; 3]| {
            r.upload_material(&MaterialDesc {
                emissive: c,
                ..MaterialDesc::solid([0.0; 3])
            })
        };
        Self {
            inner: glow([0.0, 0.7, 0.9]),
            walls: glow([1.6, 0.45, 0.0]),
            tiles: BTreeMap::new(),
            stale: BTreeSet::new(),
        }
    }

    /// Notes what changed, then builds missing and stale tiles around LOD 0
    /// chunk `focus`.
    pub fn update(
        &mut self,
        r: &mut Renderer,
        world: &WorldData,
        events: &[ChunkEvent],
        focus: I64Vec3,
    ) {
        for e in events {
            let (ChunkEvent::Loaded(c) | ChunkEvent::Dirty(c) | ChunkEvent::Evicted(c)) = e;
            if c.lod == 0 {
                // A tile reads its neighbours' border samples.
                for z in -1..=1 {
                    for x in -1..=1 {
                        self.stale.insert(TileCoord::new(c.x + x, c.z + z));
                    }
                }
            }
        }
        let near =
            |t: &TileCoord| (t.x - focus.x).abs() <= RADIUS && (t.z - focus.z).abs() <= RADIUS;
        let far: Vec<TileCoord> = self.tiles.keys().filter(|t| !near(t)).copied().collect();
        for t in far {
            self.remove(r, t);
        }
        let mut todo: Vec<TileCoord> = (-RADIUS..=RADIUS)
            .flat_map(|z| (-RADIUS..=RADIUS).map(move |x| (x, z)))
            .map(|(x, z)| TileCoord::new(focus.x + x, focus.z + z))
            .filter(|t| self.stale.contains(t) || !self.tiles.contains_key(t))
            .collect();
        todo.sort_by_key(|t| (t.x - focus.x).pow(2) + (t.z - focus.z).pow(2));
        for t in todo.into_iter().take(PER_FRAME) {
            self.stale.remove(&t);
            self.remove(r, t);
            let Some(input) = TileInput::gather(world, t, nav::config()) else {
                continue;
            };
            let tile = nav::build_tile(&input, nav::config());
            let o = nav::debug::overlay(&tile, LIFT);
            let meshes = [(&o.inner, self.inner), (&o.walls, self.walls)]
                .into_iter()
                .filter(|(m, _)| !m.indices.is_empty())
                .map(|(m, mat)| (r.upload_mesh(m), mat))
                .collect();
            self.tiles.insert(
                t,
                Shown {
                    origin: tile.origin().chunk,
                    meshes,
                },
            );
        }
        self.stale.retain(near);
    }

    fn remove(&mut self, r: &mut Renderer, t: TileCoord) {
        if let Some(s) = self.tiles.remove(&t) {
            for (m, _) in s.meshes {
                r.remove_mesh(m);
            }
        }
    }

    /// Draws the tiles relative to LOD 0 chunk `origin`.
    pub fn draw(&self, f: &mut Frame, origin: I64Vec3) {
        for s in self.tiles.values() {
            let at = (s.origin - origin).as_vec3() * fate_core::CHUNK_SIZE;
            for (m, mat) in &s.meshes {
                f.draw(*m, *mat, Mat4::from_translation(at));
            }
        }
    }
}
