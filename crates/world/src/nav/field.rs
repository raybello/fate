//! Floors from the SDF: Recast's compact heightfield, without rasterising.
//!
//! A cell's column is the mean of its four corner columns. Where the column
//! goes from solid to air is a floor, at the interpolated zero, and the next
//! solid sample above it is the ceiling.

use crate::voxel::{CHUNK, ChunkCoord, SAMPLES, index};
use crate::world_data::WorldData;

use super::solid::{self, Obstacle, Solid};
use super::{NavConfig, TileCoord, Y_PER_M};

/// A sample nobody has loaded. Stored distances never go below −127.
const UNKNOWN: i8 = i8::MIN;
/// Height steps per voxel.
const Y_PER_CELL: i32 = 8;
/// No connection.
pub const NONE: u8 = u8::MAX;
/// Cell offsets of the four directions: −x, +z, +x, −z.
pub const DIRS: [(i32, i32); 4] = [(-1, 0), (0, 1), (1, 0), (0, -1)];

/// The SDF samples a tile reads: its chunk column and a border, y fastest.
/// Owned, so a build can move to a worker.
#[derive(Clone, Debug)]
pub struct TileInput {
    /// Which tile.
    pub coord: TileCoord,
    /// The lowest chunk layer.
    pub base: i64,
    /// Border cells on each side.
    border: usize,
    /// Samples along x and z.
    side: usize,
    /// Samples along y.
    high: usize,
    sdf: Vec<i8>,
    /// The structures standing in it.
    solids: Vec<Solid>,
}

impl TileInput {
    fn empty(coord: TileCoord, base: i64, layers: usize, border: usize) -> Self {
        let side = CHUNK + 2 * border + 1;
        let high = layers * CHUNK + 1;
        Self {
            coord,
            base,
            border,
            side,
            high,
            sdf: vec![UNKNOWN; side * side * high],
            solids: Vec::new(),
        }
    }

    /// Fills a tile from `f(x, y, z)`, the quantised distance at absolute
    /// LOD 0 sample `(x, y, z)`: for ground that is not voxels.
    pub fn from_fn(
        coord: TileCoord,
        layers: std::ops::RangeInclusive<i64>,
        cfg: &NavConfig,
        mut f: impl FnMut(i64, i64, i64) -> i8,
    ) -> Self {
        let n = (layers.end() - layers.start() + 1).max(0) as usize;
        let mut t = Self::empty(coord, *layers.start(), n, cfg.border());
        let c = CHUNK as i64;
        let b = t.border as i64;
        let mut i = 0;
        for z in 0..t.side as i64 {
            for x in 0..t.side as i64 {
                for y in 0..t.high as i64 {
                    t.sdf[i] =
                        f(coord.x * c + x - b, t.base * c + y, coord.z * c + z - b).max(-127);
                    i += 1;
                }
            }
        }
        t
    }

    /// Copies the tile's samples out of the loaded LOD 0 chunks. `None` if
    /// no chunk of its own column is loaded. Neighbours that are not loaded
    /// count as no ground: build the tile again when they arrive.
    pub fn gather(world: &WorldData, coord: TileCoord, cfg: &NavConfig) -> Option<Self> {
        Self::gather_with(world, coord, cfg, |x, z| {
            world.source().deep_layers(x, z, 0)
        })
    }

    /// [`Self::gather`], with the generated layers of a chunk column from
    /// `layers`: asking the generator takes longer than the copy.
    pub(super) fn gather_with(
        world: &WorldData,
        coord: TileCoord,
        cfg: &NavConfig,
        mut layers: impl FnMut(i64, i64) -> (i64, i64),
    ) -> Option<Self> {
        let around = || (-1..=1).flat_map(|dz| (-1..=1).map(move |dx| (dx, dz)));
        let any = |y: i64| {
            around().any(|(dx, dz)| world.is_loaded(ChunkCoord::new(coord.x + dx, y, coord.z + dz)))
        };
        let (mut lo, mut hi) = (i64::MAX, i64::MIN);
        for (dx, dz) in around() {
            let (a, b) = layers(coord.x + dx, coord.z + dz);
            lo = lo.min(a);
            hi = hi.max(b);
        }
        // Digs and piles load layers past the generated ones.
        while any(lo - 1) {
            lo -= 1;
        }
        while any(hi + 1) {
            hi += 1;
        }
        while lo <= hi && !any(lo) {
            lo += 1;
        }
        while lo <= hi && !any(hi) {
            hi -= 1;
        }
        if !(lo..=hi).any(|y| world.is_loaded(ChunkCoord::new(coord.x, y, coord.z))) {
            return None;
        }
        let mut t = Self::empty(coord, lo, (hi - lo + 1) as usize, cfg.border());
        let b = t.border;
        for (dx, dz) in around() {
            // Which of the chunk's samples fall in the tile, and where.
            let range = |d: i64| match d {
                -1 => (CHUNK - b, CHUNK, 0),
                0 => (0, SAMPLES, b),
                _ => (1, b + 1, b + CHUNK + 1),
            };
            let (x0, x1, tx) = range(dx);
            let (z0, z1, tz) = range(dz);
            for y in lo..=hi {
                let Some(ch) = world.chunk(ChunkCoord::new(coord.x + dx, y, coord.z + dz)) else {
                    continue;
                };
                let ty = (y - lo) as usize * CHUNK;
                for z in z0..z1 {
                    for x in x0..x1 {
                        let at = t.high * (tx + x - x0 + t.side * (tz + z - z0)) + ty;
                        let col = &mut t.sdf[at..at + SAMPLES];
                        let mut s = index(x, 0, z);
                        for v in col {
                            *v = ch.sdf[s];
                            s += SAMPLES;
                        }
                    }
                }
            }
        }
        Some(t)
    }

    /// Adds the parts of structure `o` that reach into the tile.
    pub fn add(&mut self, o: &Obstacle, cfg: &NavConfig) {
        let size = (self.border, self.side - 1);
        o.collect(self.coord, self.base, size, cfg, &mut self.solids);
    }

    /// Hash of everything the build reads.
    pub fn hash(&self) -> u64 {
        let mut h = fate_core::hash::StateHasher::new();
        h.bytes(&self.base.to_le_bytes());
        let mut b = [0u8; 1024];
        for part in self.sdf.chunks(b.len()) {
            for (d, s) in b.iter_mut().zip(part) {
                *d = *s as u8;
            }
            h.bytes(&b[..part.len()]);
        }
        for s in &self.solids {
            h.bytes(&[s.door.is_some() as u8]);
            h.bytes(&s.door.unwrap_or(0).to_le_bytes());
            h.bytes(&(s.points.len() as u32).to_le_bytes());
            for v in s.points.iter().flat_map(|p| p.to_array()) {
                h.bytes(&v.to_bits().to_le_bytes());
            }
        }
        // 0 means "no ground".
        h.finish().max(1)
    }

    fn column(&self, x: usize, z: usize) -> &[i8] {
        let i = self.high * (x + self.side * z);
        &self.sdf[i..i + self.high]
    }
}

/// A floor in a cell.
#[derive(Copy, Clone, Debug)]
pub struct Span {
    /// Floor height, 1/16 m from the tile's base.
    pub y: u16,
    /// Air above it, 1/16 m.
    pub clear: u16,
    /// Can an agent stand here?
    pub walk: bool,
    /// The connected floor's place in each neighbour cell, or [`NONE`].
    pub con: [u8; 4],
    /// The region, 0 for none.
    pub reg: u16,
    /// The door it is in, counted from 1; 0 for none.
    pub area: u8,
}

/// The tile's floors, with the border.
#[derive(Clone, Debug)]
pub struct Field {
    /// Cells along a side, border included.
    pub w: usize,
    /// Border cells.
    pub border: usize,
    /// Each cell's first span; one more entry closes the last cell.
    pub start: Vec<u32>,
    /// Spans, bottom up within a cell.
    pub spans: Vec<Span>,
    /// The largest step, 1/16 m.
    pub climb: u16,
    /// The doors that areas name.
    pub doors: Vec<u64>,
}

impl Field {
    /// Finds and connects the floors.
    pub fn new(input: &TileInput, cfg: &NavConfig) -> Self {
        let w = input.side - 1;
        let height = (cfg.agent_height_m * Y_PER_M).ceil() as u16;
        let climb = (cfg.max_climb_m * Y_PER_M) as u16;
        let ny2 = cfg.min_normal_y * cfg.min_normal_y;
        let mut start = Vec::with_capacity(w * w + 1);
        let mut spans: Vec<Span> = Vec::with_capacity(w * w * 2);
        for z in 0..w {
            for x in 0..w {
                start.push(spans.len() as u32);
                let c = [
                    input.column(x, z),
                    input.column(x + 1, z),
                    input.column(x, z + 1),
                    input.column(x + 1, z + 1),
                ];
                column(&c, height, ny2, &mut spans);
            }
        }
        start.push(spans.len() as u32);
        let mut f = Self {
            w,
            border: input.border,
            start,
            spans,
            climb,
            doors: Vec::new(),
        };
        f.doors = solid::apply(&mut f, &input.solids, cfg);
        f.connect(height);
        f
    }

    /// The spans of cell `(x, z)`.
    pub fn cell(&self, x: usize, z: usize) -> std::ops::Range<usize> {
        let i = x + z * self.w;
        self.start[i] as usize..self.start[i + 1] as usize
    }

    /// The span connected to span `i` of cell `(x, z)` in direction `d`.
    #[inline]
    pub fn next(&self, x: usize, z: usize, i: usize, d: usize) -> Option<usize> {
        let k = self.spans[i].con[d];
        if k == NONE {
            return None;
        }
        let (dx, dz) = DIRS[d];
        let c = (x as i32 + dx) as usize + (z as i32 + dz) as usize * self.w;
        Some(self.start[c] as usize + k as usize)
    }

    fn connect(&mut self, height: u16) {
        let w = self.w as i32;
        for z in 0..w {
            for x in 0..w {
                for i in self.cell(x as usize, z as usize) {
                    let (y, top) = {
                        let s = &self.spans[i];
                        (s.y, s.y.saturating_add(s.clear))
                    };
                    for (d, (dx, dz)) in DIRS.into_iter().enumerate() {
                        let (nx, nz) = (x + dx, z + dz);
                        if nx < 0 || nz < 0 || nx >= w || nz >= w {
                            continue;
                        }
                        let r = self.cell(nx as usize, nz as usize);
                        // The closest floor within a step, with room to pass.
                        let mut best = (u16::MAX, NONE);
                        for (k, n) in self.spans[r].iter().enumerate() {
                            let gap = n.y.abs_diff(y);
                            let lo = n.y.max(y);
                            let hi = n.y.saturating_add(n.clear).min(top);
                            if gap <= self.climb && hi.saturating_sub(lo) >= height && gap < best.0
                            {
                                best = (gap, k as u8);
                            }
                        }
                        self.spans[i].con[d] = best.1;
                    }
                }
            }
        }
    }

    /// Clears `walk` on every floor closer than `radius` (half cells) to a
    /// wall, a drop or an unwalkable floor: two chamfer passes.
    pub fn erode(&mut self, radius: u16) {
        let mut dist = vec![u16::MAX; self.spans.len()];
        for z in 0..self.w {
            for x in 0..self.w {
                for i in self.cell(x, z) {
                    // All eight neighbours count: seeding from the four
                    // straight ones leaves corners a ring too close.
                    let open = self.spans[i].walk
                        && (0..4).all(|d| {
                            let Some(n) = self.next(x, z, i, d) else {
                                return false;
                            };
                            let (dx, dz) = DIRS[d];
                            let (nx, nz) = ((x as i32 + dx) as usize, (z as i32 + dz) as usize);
                            self.spans[n].walk
                                && self
                                    .next(nx, nz, n, (d + 1) & 3)
                                    .is_some_and(|m| self.spans[m].walk)
                        });
                    if !open {
                        dist[i] = 0;
                    }
                }
            }
        }
        // Forward: −x and −x−z, −z and −z+x. Backward: the opposites.
        for (back, pairs) in [(false, [(0, 3), (3, 2)]), (true, [(2, 1), (1, 0)])] {
            for c in 0..self.w * self.w {
                let c = if back { self.w * self.w - 1 - c } else { c };
                let (x, z) = (c % self.w, c / self.w);
                for i in self.cell(x, z) {
                    for (a, b) in pairs {
                        let Some(n) = self.next(x, z, i, a) else {
                            continue;
                        };
                        dist[i] = dist[i].min(dist[n].saturating_add(2));
                        let (dx, dz) = DIRS[a];
                        let (nx, nz) = ((x as i32 + dx) as usize, (z as i32 + dz) as usize);
                        if let Some(m) = self.next(nx, nz, n, b) {
                            dist[i] = dist[i].min(dist[m].saturating_add(3));
                        }
                    }
                }
            }
        }
        for (s, d) in self.spans.iter_mut().zip(dist) {
            s.walk &= d >= radius;
        }
    }

    /// The ground height (1/16 m) at `(x, z)` in cells from the tile's
    /// corner, on the floor nearest `near`: bilinear between cell centres.
    pub fn height(&self, x: f32, z: f32, near: f32) -> f32 {
        let (gx, gz) = (x + self.border as f32 - 0.5, z + self.border as f32 - 0.5);
        let (ix, iz) = (gx as usize, gz as usize);
        let (fx, fz) = (gx - ix as f32, gz - iz as f32);
        let reach = 2.0 * self.climb as f32;
        let (mut sum, mut weight) = (0.0, 0.0);
        for (dx, dz, k) in [
            (0, 0, (1.0 - fx) * (1.0 - fz)),
            (1, 0, fx * (1.0 - fz)),
            (0, 1, (1.0 - fx) * fz),
            (1, 1, fx * fz),
        ] {
            if k <= 0.0 || ix + dx >= self.w || iz + dz >= self.w {
                continue;
            }
            let mut best = (reach, None);
            for s in &self.spans[self.cell(ix + dx, iz + dz)] {
                let gap = (s.y as f32 - near).abs();
                if gap < best.0 {
                    best = (gap, Some(s.y as f32));
                }
            }
            if let Some(y) = best.1 {
                sum += k * y;
                weight += k;
            }
        }
        if weight > 0.0 { sum / weight } else { near }
    }
}

/// Appends the floors of one cell, from its four corner columns.
fn column(c: &[&[i8]; 4], height: u16, ny2: f32, out: &mut Vec<Span>) {
    let n = c[0].len();
    let at = |y: usize| -> Option<i32> {
        let v = [c[0][y], c[1][y], c[2][y], c[3][y]];
        (!v.contains(&UNKNOWN)).then(|| v.iter().map(|&q| q as i32).sum())
    };
    // The floor waiting for its ceiling: height and walkable slope.
    let mut open: Option<(i32, bool)> = None;
    let mut close = |open: &mut Option<(i32, bool)>, top: i32| {
        if let Some((y, walk)) = open.take() {
            let clear = (top - y).clamp(0, u16::MAX as i32) as u16;
            out.push(Span {
                y: y as u16,
                clear,
                walk: walk && clear >= height,
                con: [NONE; 4],
                reg: 0,
                area: 0,
            });
        }
    };
    let mut below = at(0);
    for y in 1..n {
        let here = at(y);
        match (below, here) {
            (Some(a), Some(b)) if a < 0 && b >= 0 => {
                let whole = b - a;
                let up = (y as i32 - 1) * Y_PER_CELL + (Y_PER_CELL * -a + whole / 2) / whole;
                // The SDF's gradient at the surface, both rows weighted.
                let slope = |p: [usize; 2], m: [usize; 2]| {
                    let row = |y: usize| {
                        p.iter().map(|&k| c[k][y] as i32).sum::<i32>()
                            - m.iter().map(|&k| c[k][y] as i32).sum::<i32>()
                    };
                    2.0 * (row(y - 1) * b - row(y) * a) as f32 / whole as f32
                };
                // The two pairs differ by 2 samples' sums over 1 cell, the
                // up difference by 4.
                let (gx, gz) = (slope([1, 3], [0, 2]), slope([2, 3], [0, 1]));
                let gy = whole as f32;
                let walk = gy * gy >= ny2 * (gx * gx + gy * gy + gz * gz);
                open = Some((up, walk));
            }
            (Some(a), Some(b)) if a >= 0 && b < 0 => {
                let whole = a - b;
                close(
                    &mut open,
                    (y as i32 - 1) * Y_PER_CELL + Y_PER_CELL * a / whole,
                );
            }
            // Nothing is known above: open sky.
            (Some(_), None) => close(&mut open, i32::MAX / 2),
            _ => {}
        }
        below = here;
    }
    close(&mut open, i32::MAX / 2);
}
