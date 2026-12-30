//! Detached terrain islands (FATE-133): after a Remove, solid ground the edit
//! cut loose from everything else (a bridge span blown through, the roof of
//! a cave dug away under it) is found and removed, and the game drops it as
//! debris. Nothing floats.
//!
//! **Detection.** [`crate::WorldData::detached_islands`] runs a flood fill
//! over solid LOD 0 samples inside a search region: the edit's box plus
//! `islands.margin_m` (`data/terrain_edits.ron`). A component that reaches
//! the region's boundary, or a chunk that is not loaded, counts as supported
//! and stays. Anything else is an island. The fill starts from the solid
//! samples next to the edit, since only those can have been cut loose, and
//! it stops a component as soon as it is known to be supported, so a dig in
//! open ground costs little.
//!
//! **Failure case.** A piece longer than the search region in every direction
//! reaches the boundary and counts as supported, even when it has been cut
//! loose. A span longer than the edit's box plus twice the margin therefore
//! stays up. `tests/islands.rs` checks the size limit.
//!
//! **Removal.** An island is removed with [`crate::Brush::Island`] edits:
//! one per connected piece in each LOD 0 chunk it touches, each clearing the
//! solid samples connected to a seed sample within a box. Every record works
//! with only its own chunk loaded, so a persistent world (FATE-47), which
//! replays each chunk's log as the chunk loads, rebuilds the same terrain.
//! A piece wider than a record's box can hold (15.9 m half-extents) is
//! split into several records with disjoint boxes.

use std::borrow::Borrow;
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

use fate_core::{Vec3, WorldPos};

use crate::edit::{Brush, Edit};
use crate::voxel::{
    CHUNK, Chunk, ChunkCoord, I64Vec3, Material, VOXEL, dequantise, index, quantise,
};

/// Largest half-extent a record can hold, metres (15.9 m at 1/16 m).
const MAX_HALF: f32 = 15.9;

/// A detached island.
#[derive(Clone, Debug, PartialEq)]
pub struct Island {
    /// Its solid LOD 0 samples, in global sample coordinates (chunk · 32 +
    /// local), sorted.
    pub samples: Vec<I64Vec3>,
    /// Solid volume, m³ (a sample stands for one cell).
    pub volume: f32,
    /// Centroid of its samples.
    pub centroid: WorldPos,
    /// The material of most of its samples.
    pub material: Material,
    /// The edits that remove it, in chunk order.
    pub edits: Vec<Edit>,
}

/// The chunk and local index of global sample `g`, preferring the chunk
/// that holds it as an interior or low-face sample.
fn home(g: I64Vec3) -> (ChunkCoord, [usize; 3]) {
    let n = CHUNK as i64;
    let c = I64Vec3::new(g.x.div_euclid(n), g.y.div_euclid(n), g.z.div_euclid(n));
    let l = g - c * n;
    (
        ChunkCoord::new(c.x, c.y, c.z),
        [l.x as usize, l.y as usize, l.z as usize],
    )
}

/// Every LOD 0 chunk that stores global sample `g` (up to 8 on a corner, as
/// shared faces are stored in both chunks).
pub fn chunks_of(g: I64Vec3) -> Vec<ChunkCoord> {
    let n = CHUNK as i64;
    let mut out = Vec::new();
    let axis = |v: i64| {
        let c = v.div_euclid(n);
        if v.rem_euclid(n) == 0 {
            vec![c - 1, c]
        } else {
            vec![c]
        }
    };
    for z in axis(g.z) {
        for y in axis(g.y) {
            for x in axis(g.x) {
                out.push(ChunkCoord::new(x, y, z));
            }
        }
    }
    out.sort();
    out
}

/// The global LOD 0 sample nearest `p`.
pub fn sample_at(p: WorldPos) -> I64Vec3 {
    p.chunk * CHUNK as i64 + (p.local / VOXEL).round().as_i64vec3()
}

fn sample_pos(g: I64Vec3) -> WorldPos {
    WorldPos::new(I64Vec3::ZERO, g.as_vec3() * VOXEL)
}

/// Applies an [`Brush::Island`] edit to the LOD 0 chunk `c`: clears the
/// solid samples connected to the seed within the edit's box. Coarser LODs
/// are left (a far view cannot be flood-filled; it refreshes when the chunk
/// is rebuilt). Returns true if any sample changed.
pub fn apply_to_chunk(chunk: &mut Chunk, c: ChunkCoord, e: &Edit) -> bool {
    debug_assert_eq!(e.brush, Brush::Island);
    if c.lod != 0 {
        return false;
    }
    let n = CHUNK as i64;
    let seed = sample_at(e.pos);
    let base = c.xyz() * n;
    let local = seed - base;
    let inside =
        |l: I64Vec3| (0..=n).contains(&l.x) && (0..=n).contains(&l.y) && (0..=n).contains(&l.z);
    if !inside(local) {
        return false;
    }
    let half = (e.size / VOXEL).ceil().as_i64vec3();
    let (lo, hi) = (seed - half, seed + half);
    let at = |l: I64Vec3| index(l.x as usize, l.y as usize, l.z as usize);
    if chunk.sdf[at(local)] > 0 {
        return false;
    }
    let mut seen = HashSet::from([local]);
    let mut queue = VecDeque::from([local]);
    let mut changed = false;
    while let Some(l) = queue.pop_front() {
        let i = at(l);
        let d = dequantise(chunk.sdf[i]);
        chunk.sdf[i] = quantise((-d).max(1.0 / 63.5));
        chunk.mat[i] = Material::Air as u8;
        changed = true;
        for step in [
            I64Vec3::X,
            I64Vec3::NEG_X,
            I64Vec3::Y,
            I64Vec3::NEG_Y,
            I64Vec3::Z,
            I64Vec3::NEG_Z,
        ] {
            let m = l + step;
            let g = m + base;
            if !inside(m) || g.cmplt(lo).any() || g.cmpgt(hi).any() || !seen.insert(m) {
                continue;
            }
            if chunk.sdf[at(m)] <= 0 {
                queue.push_back(m);
            }
        }
    }
    if changed {
        chunk.version = chunk.version.wrapping_add(1);
    }
    changed
}

/// The island-search tuning.
pub fn margin_m() -> f32 {
    crate::tuning::EditTuning::builtin().islands.margin_m
}

/// Finds the islands `e` cut loose in `chunks` (see the module docs).
pub fn detect(chunks: &BTreeMap<ChunkCoord, impl Borrow<Chunk>>, e: &Edit) -> Vec<Island> {
    // The chunk of the last lookup: consecutive fill steps nearly always
    // stay in one chunk, so this saves a map lookup per sample.
    let last: std::cell::Cell<Option<(ChunkCoord, &Chunk)>> = std::cell::Cell::new(None);
    let chunk_of = |c: ChunkCoord| -> Option<&Chunk> {
        if let Some((lc, ch)) = last.get()
            && lc == c
        {
            return Some(ch);
        }
        let ch = chunks.get(&c)?.borrow();
        last.set(Some((c, ch)));
        Some(ch)
    };
    let solid = |g: I64Vec3| -> Option<bool> {
        let (c, l) = home(g);
        // On-surface samples (distance 0) count: two solids that meet
        // exactly on a sample plane are joined there, as the mesh joins them.
        chunk_of(c).map(|ch| ch.sdf[index(l[0], l[1], l[2])] <= 0)
    };
    let mat_of = |g: I64Vec3| -> u8 {
        let (c, l) = home(g);
        chunks
            .get(&c)
            .map_or(0, |ch| ch.borrow().mat[index(l[0], l[1], l[2])])
    };
    let centre = sample_at(e.pos);
    let ext = (e.half_extent() / VOXEL).ceil().as_i64vec3() + I64Vec3::splat(2);
    let margin = I64Vec3::splat((margin_m() / VOXEL).ceil() as i64);
    let (lo, hi) = (centre - ext - margin, centre + ext + margin);
    // Dense bookkeeping over the region: 0 unknown, 1 held, 2 island, and
    // the fill number for "seen in this fill".
    let dim = (hi - lo + I64Vec3::ONE).as_uvec3();
    let cell = |g: I64Vec3| -> usize {
        let r = (g - lo).as_uvec3();
        ((r.z * dim.y + r.y) * dim.x + r.x) as usize
    };
    let mut state = vec![0u8; (dim.x * dim.y * dim.z) as usize];
    let mut seen_in = vec![0u32; state.len()];
    let inside = |g: I64Vec3| g.cmpgt(lo).all() && g.cmplt(hi).all();
    // Seeds: solid samples next to the cut, in the edit's own box.
    let (slo, shi) = (centre - ext, centre + ext);
    let mut islands = Vec::new();
    let mut fill = 0u32;
    for z in slo.z..=shi.z {
        for y in slo.y..=shi.y {
            for x in slo.x..=shi.x {
                let g = I64Vec3::new(x, y, z);
                // Only ground the cut touches can have been cut loose: seed
                // from the solid samples in a thin shell just outside the
                // brush (a 12 m crater: 21 ms when every solid sample in its
                // box seeded a fill).
                let rel = (g - e.pos.chunk * CHUNK as i64).as_vec3() * VOXEL - e.pos.local;
                let db = e.brush_distance(rel);
                if !(-0.5 * VOXEL..=1.5 * VOXEL).contains(&db) {
                    continue;
                }
                if state[cell(g)] != 0 || solid(g) != Some(true) {
                    continue;
                }
                // Fill this component until it proves held.
                fill += 1;
                seen_in[cell(g)] = fill;
                let mut comp = vec![g];
                let mut queue = VecDeque::from([g]);
                let mut held = false;
                'fill: while let Some(p) = queue.pop_front() {
                    for step in [
                        I64Vec3::X,
                        I64Vec3::NEG_X,
                        I64Vec3::Y,
                        I64Vec3::NEG_Y,
                        I64Vec3::Z,
                        I64Vec3::NEG_Z,
                    ] {
                        let q = p + step;
                        // The region's edge holds whatever reaches it.
                        if !inside(q) {
                            held = true;
                            break 'fill;
                        }
                        let k = cell(q);
                        if seen_in[k] == fill {
                            continue;
                        }
                        if state[k] == 1 {
                            held = true;
                            break 'fill;
                        }
                        match solid(q) {
                            None => {
                                held = true;
                                break 'fill;
                            }
                            Some(true) => {
                                seen_in[k] = fill;
                                comp.push(q);
                                queue.push_back(q);
                            }
                            Some(false) => {}
                        }
                    }
                }
                let mark = if held { 1 } else { 2 };
                for q in &comp {
                    state[cell(*q)] = mark;
                }
                if !held {
                    comp.sort_by_key(|g| g.to_array());
                    islands.push(island(comp, &mat_of));
                }
            }
        }
    }
    islands
}

fn island(samples: Vec<I64Vec3>, mat_of: &dyn Fn(I64Vec3) -> u8) -> Island {
    let count = samples.len() as f32;
    let sum = samples.iter().fold(Vec3::ZERO, |a, g| a + g.as_vec3());
    let mut votes: BTreeMap<u8, u32> = BTreeMap::new();
    // On-surface samples carry Air; the solid ones say what it is made of.
    for g in &samples {
        let m = mat_of(*g);
        if m != Material::Air as u8 {
            *votes.entry(m).or_default() += 1;
        }
    }
    let material = votes
        .iter()
        .max_by_key(|(m, c)| (**c, std::cmp::Reverse(**m)))
        .map_or(Material::Air, |(m, _)| Material::from_id(*m));
    let edits = removal(&samples);
    let solid: u32 = votes.values().sum();
    Island {
        // Only solid samples hold volume (on-surface ones carry Air).
        volume: solid as f32 * VOXEL * VOXEL * VOXEL,
        centroid: WorldPos::new(I64Vec3::ZERO, sum / count * VOXEL),
        material,
        samples,
        edits,
    }
}

/// The [`Brush::Island`] edits that remove `samples` (global, one island):
/// per chunk, one per connected piece, split where a piece is too wide for
/// one record's box.
pub fn removal(samples: &[I64Vec3]) -> Vec<Edit> {
    let n = CHUNK as i64;
    // Group by every chunk that stores the sample (faces are shared).
    let mut per_chunk: BTreeMap<ChunkCoord, BTreeSet<[i64; 3]>> = BTreeMap::new();
    for g in samples {
        for c in chunks_of(*g) {
            per_chunk.entry(c).or_default().insert(g.to_array());
        }
    }
    let mut out = Vec::new();
    for (c, set) in per_chunk {
        let base = c.xyz() * n;
        for piece in components(&set) {
            emit(&piece, base, &mut out);
        }
    }
    out
}

/// Connected pieces of `set` (6-neighbour), each sorted.
fn components(set: &BTreeSet<[i64; 3]>) -> Vec<Vec<I64Vec3>> {
    let mut left = set.clone();
    let mut out = Vec::new();
    while let Some(&s) = left.iter().next() {
        left.remove(&s);
        let s = I64Vec3::from_array(s);
        let mut comp = vec![s];
        let mut queue = VecDeque::from([s]);
        while let Some(p) = queue.pop_front() {
            for step in [
                I64Vec3::X,
                I64Vec3::NEG_X,
                I64Vec3::Y,
                I64Vec3::NEG_Y,
                I64Vec3::Z,
                I64Vec3::NEG_Z,
            ] {
                let q = p + step;
                if left.remove(&q.to_array()) {
                    comp.push(q);
                    queue.push_back(q);
                }
            }
        }
        comp.sort_by_key(|g| g.to_array());
        out.push(comp);
    }
    out
}

/// Emits records for one connected piece in the chunk at `base`, splitting it
/// along its longest axis while its box would exceed [`MAX_HALF`].
fn emit(piece: &[I64Vec3], base: I64Vec3, out: &mut Vec<Edit>) {
    let n = CHUNK as i64;
    // A seed inside the chunk proper where there is one (index < 32 on
    // every axis), so its record also lives in this chunk's own log.
    let seed = piece
        .iter()
        .copied()
        .find(|g| (*g - base).cmplt(I64Vec3::splat(n)).all())
        .unwrap_or(piece[0]);
    let lo = piece.iter().fold(seed, |a, g| a.min(*g));
    let hi = piece.iter().fold(seed, |a, g| a.max(*g));
    let reach = (seed - lo).max(hi - seed);
    let half = reach.as_vec3() * VOXEL + Vec3::splat(VOXEL * 0.5);
    if half.max_element() <= MAX_HALF {
        out.push(Edit::island(sample_pos(seed), half));
        return;
    }
    // Split at the middle of the longest axis; each side's pieces get their
    // own records. Every sample is in some record's box; where two boxes
    // overlap, both clear only samples of this island.
    let span = hi - lo;
    let axis = if span.x >= span.y && span.x >= span.z {
        0
    } else if span.y >= span.z {
        1
    } else {
        2
    };
    let mid = (lo[axis] + hi[axis]) / 2;
    let (a, b): (BTreeSet<[i64; 3]>, BTreeSet<[i64; 3]>) = piece
        .iter()
        .map(|g| g.to_array())
        .partition(|g| g[axis] <= mid);
    for side in [a, b] {
        for p in components(&side) {
            emit(&p, base, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_face_sample_lives_in_both_chunks() {
        assert_eq!(chunks_of(I64Vec3::new(5, 5, 5)).len(), 1);
        assert_eq!(chunks_of(I64Vec3::new(32, 5, 5)).len(), 2);
        assert_eq!(chunks_of(I64Vec3::new(0, 0, 0)).len(), 8);
    }
}
