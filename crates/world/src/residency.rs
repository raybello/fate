//! Chunk residency (FATE-26, spec 06b §5): which chunks to keep loaded around
//! the focus, at which LOD, and which to evict.
//!
//! The wanted set is a quadtree over chunk columns. Start from LOD 2 columns
//! (64 m) within the outer ring; split a column into its four LOD 1 children
//! while it is nearer than the middle ring, and those into LOD 0 children
//! while nearer than the inner ring. Distance is horizontal, from the focus
//! to the nearest point of the column. The result tiles the ground with no
//! overlaps or gaps. Each column then loads only the layers its
//! [`ChunkSource::surface_layers`] says can hold the surface.
//!
//! Chunks that leave the wanted set stay cached until the resident count
//! passes the cap; then the least recently wanted go first (LRU).

use std::collections::{BTreeMap, BTreeSet};

use fate_core::{CHUNK_SIZE, WorldPos};

use crate::voxel::{ChunkCoord, I64Vec3, MAX_LOD};
use crate::world_data::WorldData;

/// Residency settings. Defaults are 06b §5.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct ResidencyConfig {
    /// Outer radius, metres, of LOD 0, 1 and 2.
    pub rings: [f32; 3],
    /// Most chunks kept loaded.
    pub cap: usize,
    /// Most chunks generated per [`Residency::update`], nearest first.
    pub loads_per_update: usize,
}

impl Default for ResidencyConfig {
    fn default() -> Self {
        Self {
            rings: [256.0, 512.0, 1024.0],
            cap: 3000,
            loads_per_update: 64,
        }
    }
}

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
        // Work relative to the focus chunk, so distances stay small floats.
        let base = focus.chunk;
        let fx = focus.local.x;
        let fz = focus.local.z;
        let top = MAX_LOD;
        let top_size = CHUNK_SIZE * (1u32 << top) as f32;
        let r = self.config.rings[top as usize];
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
            if d > self.config.rings[lod as usize] && lod == top {
                continue;
            }
            if lod > 0 && d < self.config.rings[lod as usize - 1] {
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
        let mut out = Vec::new();
        for (_, x, z, lod) in cols {
            let (lo, hi) = world.source().surface_layers(x, z, lod);
            for y in lo..=hi {
                out.push(ChunkCoord::at_lod(x, y, z, lod));
            }
        }
        out.truncate(self.config.cap);
        out
    }

    /// The chunks the last update wanted, nearest first. Renderers draw the
    /// loaded ones among these.
    pub fn wanted(&self) -> &[ChunkCoord] {
        &self.wanted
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
        if let Some((at, false)) = self.last {
            let d = (focus.chunk - at.chunk).as_vec3() * CHUNK_SIZE + focus.local - at.local;
            if d.length() <= REFRESH_M && world.loaded() <= self.config.cap {
                return ResidencyStats {
                    wanted: self.wanted.len(),
                    ..Default::default()
                };
            }
        }
        self.generation += 1;
        self.wanted = self.wanted_set(world, focus);
        for c in &self.wanted {
            self.last_wanted.insert(*c, self.generation);
        }
        let mut stats = ResidencyStats {
            wanted: self.wanted.len(),
            ..Default::default()
        };
        for c in &self.wanted {
            if world.is_loaded(*c) {
                continue;
            }
            if stats.loaded >= self.config.loads_per_update {
                stats.pending += 1;
                continue;
            }
            world.load(*c);
            stats.loaded += 1;
        }
        self.last = Some((focus, stats.pending > 0));
        if world.loaded() > self.config.cap {
            let wanted: BTreeSet<ChunkCoord> = self.wanted.iter().copied().collect();
            let mut old: Vec<(u64, ChunkCoord)> = world
                .chunks()
                .map(|(c, _)| *c)
                .filter(|c| !wanted.contains(c))
                .map(|c| (self.last_wanted.get(&c).copied().unwrap_or(0), c))
                .collect();
            old.sort();
            for (_, c) in old {
                if world.loaded() <= self.config.cap {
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
        // The inner ring is all LOD 0, and the far edge is LOD 2.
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

    #[test]
    fn cap_and_lru_eviction() {
        let mut w = flat();
        let mut r = Residency::new(ResidencyConfig {
            rings: [48.0, 96.0, 192.0],
            cap: 120,
            loads_per_update: 10_000,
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
            loads_per_update: 5,
            ..Default::default()
        });
        let s = r.update(&mut w, WorldPos::default());
        assert_eq!(s.loaded, 5);
        assert!(s.pending > 0);
        assert!(w.is_loaded(ChunkCoord::new(0, 0, 0)));
    }
}
