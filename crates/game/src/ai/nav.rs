//! The Skitters' nav grid (FATE-50): square cells of `cell_m`, grouped into
//! tiles of `tile_cells × tile_cells`, one per terrain chunk. Each cell holds
//! the ground height from a ray down and whether it is walkable (the
//! ground's normal is steep enough). Two neighbours connect when both are
//! walkable and the step between them is at most `max_step_m`. Tiles are
//! built on demand and dropped with [`NavGrid::invalidate`] when terrain
//! changes under them.
//!
//! A [`FlowField`] is a Dijkstra distance (10 per straight step, 14 per
//! diagonal) from a target cell over a square window; a Skitter steps to
//! the neighbour with the smallest distance. Integer costs and a fixed
//! neighbour order keep it deterministic.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use fate_core::Vec3;
use fate_sim::{CollisionGroups, PhysicsWorld, QueryFilter, groups};

use super::NavDef;

/// A grid cell, `(x, z)` in cells.
pub type Cell = (i32, i32);

/// One tile's cells, row-major by z then x.
#[derive(Clone, Debug, PartialEq)]
pub struct NavTile {
    /// Ground height per cell, m; `None` where the ray found nothing.
    pub height: Vec<Option<f32>>,
    /// Walkable per cell.
    pub walk: Vec<bool>,
}

/// The nav grid.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct NavGrid {
    cell_m: f32,
    tile_cells: i32,
    min_normal_y: f32,
    max_step_m: f32,
    /// Built tiles by tile coordinate.
    pub tiles: BTreeMap<(i32, i32), NavTile>,
}

impl NavGrid {
    /// A grid with the settings in `d`.
    pub fn new(d: &NavDef) -> Self {
        let mut g = Self::default();
        g.configure(d);
        g
    }

    /// Takes the settings in `d`; a change drops every tile.
    pub fn configure(&mut self, d: &NavDef) {
        let t = d.tile_cells as i32;
        if self.cell_m != d.cell_m
            || self.tile_cells != t
            || self.min_normal_y != d.min_normal_y
            || self.max_step_m != d.max_step_m
        {
            *self = Self {
                cell_m: d.cell_m,
                tile_cells: t,
                min_normal_y: d.min_normal_y,
                max_step_m: d.max_step_m,
                tiles: BTreeMap::new(),
            };
        }
    }

    /// The cell holding `p`.
    pub fn cell_of(&self, p: Vec3) -> Cell {
        if self.cell_m <= 0.0 {
            return (0, 0);
        }
        (
            libm::floorf(p.x / self.cell_m) as i32,
            libm::floorf(p.z / self.cell_m) as i32,
        )
    }

    /// The centre of `c` at height `y`.
    pub fn centre(&self, c: Cell, y: f32) -> Vec3 {
        Vec3::new(
            (c.0 as f32 + 0.5) * self.cell_m,
            y,
            (c.1 as f32 + 0.5) * self.cell_m,
        )
    }

    fn tile_of(&self, c: Cell) -> ((i32, i32), usize) {
        let t = self.tile_cells;
        let k = (c.0.div_euclid(t), c.1.div_euclid(t));
        let i = (c.1.rem_euclid(t) * t + c.0.rem_euclid(t)) as usize;
        (k, i)
    }

    /// The cell's ground height and walkability, if its tile is built.
    pub fn cell(&self, c: Cell) -> Option<(Option<f32>, bool)> {
        if self.tile_cells <= 0 {
            return None;
        }
        let (k, i) = self.tile_of(c);
        self.tiles.get(&k).map(|t| (t.height[i], t.walk[i]))
    }

    /// Ground height at `p` from the grid, if its tile is built.
    pub fn height_at(&self, p: Vec3) -> Option<f32> {
        self.cell(self.cell_of(p)).and_then(|c| c.0)
    }

    /// Can a Skitter step from `a` to its neighbour `b`?
    pub fn passable(&self, a: Cell, b: Cell) -> bool {
        match (self.cell(a), self.cell(b)) {
            (Some((Some(ha), true)), Some((Some(hb), true))) => (ha - hb).abs() <= self.max_step_m,
            _ => false,
        }
    }

    /// Builds tile `k` from rays down against terrain.
    pub fn build_tile<W: PhysicsWorld + ?Sized>(&mut self, world: &W, k: (i32, i32), top_y: f32) {
        let t = self.tile_cells;
        let n = (t * t) as usize;
        let mut height = Vec::with_capacity(n);
        let mut walk = Vec::with_capacity(n);
        let filter = QueryFilter {
            groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
            exclude_body: None,
            exclude_sensors: true,
            exclude_fixed: false,
        };
        for z in 0..t {
            for x in 0..t {
                let c = (k.0 * t + x, k.1 * t + z);
                let o = self.centre(c, top_y);
                match world.raycast(o, Vec3::NEG_Y, 400.0, filter) {
                    Some(h) => {
                        height.push(Some(h.point.y));
                        walk.push(h.normal.y >= self.min_normal_y);
                    }
                    None => {
                        height.push(None);
                        walk.push(false);
                    }
                }
            }
        }
        self.tiles.insert(k, NavTile { height, walk });
    }

    /// Builds every missing tile within `radius_m` of `p`. Returns how many
    /// it built.
    pub fn ensure<W: PhysicsWorld + ?Sized>(&mut self, world: &W, p: Vec3, radius_m: f32) -> u32 {
        let span = self.cell_m * self.tile_cells as f32;
        if span <= 0.0 {
            return 0;
        }
        let lo = (
            libm::floorf((p.x - radius_m) / span) as i32,
            libm::floorf((p.z - radius_m) / span) as i32,
        );
        let hi = (
            libm::floorf((p.x + radius_m) / span) as i32,
            libm::floorf((p.z + radius_m) / span) as i32,
        );
        let mut built = 0;
        for tz in lo.1..=hi.1 {
            for tx in lo.0..=hi.0 {
                if !self.tiles.contains_key(&(tx, tz)) {
                    self.build_tile(world, (tx, tz), p.y + 200.0);
                    built += 1;
                }
            }
        }
        built
    }

    /// The cells of the box `min..max`, lowest and highest.
    pub fn cells_of(&self, min: Vec3, max: Vec3) -> (Cell, Cell) {
        (self.cell_of(min), self.cell_of(max))
    }

    /// Drops the tiles overlapping the box `min..max` (terrain changed).
    pub fn invalidate(&mut self, min: Vec3, max: Vec3) {
        let span = self.cell_m * self.tile_cells as f32;
        if span <= 0.0 {
            return;
        }
        let lo = (
            libm::floorf(min.x / span) as i32,
            libm::floorf(min.z / span) as i32,
        );
        let hi = (
            libm::floorf(max.x / span) as i32,
            libm::floorf(max.z / span) as i32,
        );
        self.tiles
            .retain(|k, _| k.0 < lo.0 || k.0 > hi.0 || k.1 < lo.1 || k.1 > hi.1);
    }
}

/// Neighbours in a fixed order: straight first, then diagonal, with costs.
const NEIGHBOURS: [(i32, i32, u32); 8] = [
    (1, 0, 10),
    (-1, 0, 10),
    (0, 1, 10),
    (0, -1, 10),
    (1, 1, 14),
    (-1, 1, 14),
    (1, -1, 14),
    (-1, -1, 14),
];

/// Distances to a target cell over a square window around it.
#[derive(Clone, Debug, PartialEq)]
pub struct FlowField {
    /// The target cell.
    pub target: Cell,
    /// Half the window side, cells.
    pub half: i32,
    /// Distance per window cell, row-major; `u32::MAX` where unreachable.
    pub dist: Vec<u32>,
}

impl FlowField {
    fn index(&self, c: Cell) -> Option<usize> {
        let x = c.0 - self.target.0 + self.half;
        let z = c.1 - self.target.1 + self.half;
        let side = 2 * self.half + 1;
        (x >= 0 && z >= 0 && x < side && z < side).then_some((z * side + x) as usize)
    }

    /// The distance at `c`, if reachable.
    pub fn at(&self, c: Cell) -> Option<u32> {
        self.index(c)
            .map(|i| self.dist[i])
            .filter(|d| *d != u32::MAX)
    }

    /// True if its window overlaps the cells `lo..=hi`.
    pub fn overlaps(&self, lo: Cell, hi: Cell) -> bool {
        let (t, h) = (self.target, self.half);
        t.0 + h >= lo.0 && t.0 - h <= hi.0 && t.1 + h >= lo.1 && t.1 - h <= hi.1
    }

    /// Dijkstra from `target` over the grid, `half` cells each way. A
    /// diagonal step needs both straight steps beside it open (no corner
    /// cutting).
    pub fn build(grid: &NavGrid, target: Cell, half: i32) -> Self {
        let half = half.max(1);
        let side = 2 * half + 1;
        let n = (side * side) as usize;
        let mut f = Self {
            target,
            half,
            dist: vec![u32::MAX; n],
        };
        // The window's cells, copied once: NaN where not walkable.
        let mut h = vec![f32::NAN; n];
        for z in 0..side {
            for x in 0..side {
                let c = (target.0 - half + x, target.1 - half + z);
                if let Some((Some(y), true)) = grid.cell(c) {
                    h[(z * side + x) as usize] = y;
                }
            }
        }
        let step = grid.max_step_m;
        let open = |a: usize, b: usize| {
            let (ha, hb) = (h[a], h[b]);
            !ha.is_nan() && !hb.is_nan() && (ha - hb).abs() <= step
        };
        let start = (half * side + half) as usize;
        f.dist[start] = 0;
        let mut heap = BinaryHeap::new();
        heap.push(Reverse((0u32, start)));
        while let Some(Reverse((d, i))) = heap.pop() {
            if f.dist[i] < d {
                continue;
            }
            let (x, z) = (i as i32 % side, i as i32 / side);
            for (dx, dz, cost) in NEIGHBOURS {
                let (nx, nz) = (x + dx, z + dz);
                if nx < 0 || nz < 0 || nx >= side || nz >= side {
                    continue;
                }
                let ni = (nz * side + nx) as usize;
                if !open(i, ni) {
                    continue;
                }
                if dx != 0
                    && dz != 0
                    && !(open(i, (z * side + nx) as usize) && open(i, (nz * side + x) as usize))
                {
                    continue;
                }
                let nd = d + cost;
                if nd < f.dist[ni] {
                    f.dist[ni] = nd;
                    heap.push(Reverse((nd, ni)));
                }
            }
        }
        f
    }

    /// The neighbour of `from` one step closer to the target, or `None` when
    /// `from` is outside the field, unreachable or the target itself.
    pub fn next_step(&self, grid: &NavGrid, from: Cell) -> Option<Cell> {
        let here = self.at(from)?;
        let mut best: Option<(u32, Cell)> = None;
        for (dx, dz, _) in NEIGHBOURS {
            let n = (from.0 + dx, from.1 + dz);
            if let Some(d) = self.at(n)
                && d < here
                && grid.passable(from, n)
                && best.is_none_or(|b| d < b.0)
            {
                best = Some((d, n));
            }
        }
        best.map(|b| b.1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(walls: &[Cell]) -> NavGrid {
        let d = crate::ai::hollow().nav;
        let mut g = NavGrid::new(&d);
        let t = d.tile_cells as i32;
        for tz in -2..2 {
            for tx in -2..2 {
                let mut tile = NavTile {
                    height: vec![Some(0.0); (t * t) as usize],
                    walk: vec![true; (t * t) as usize],
                };
                for z in 0..t {
                    for x in 0..t {
                        let c = (tx * t + x, tz * t + z);
                        if walls.contains(&c) {
                            tile.height[(z * t + x) as usize] = Some(3.0);
                        }
                    }
                }
                g.tiles.insert((tx, tz), tile);
            }
        }
        g
    }

    #[test]
    fn the_field_goes_around_a_wall() {
        // A wall along x = 2 from z = -6 to 6.
        let walls: Vec<Cell> = (-6..=6).map(|z| (2, z)).collect();
        let g = grid(&walls);
        let f = FlowField::build(&g, (6, 0), 12);
        assert_eq!(f.at((6, 0)), Some(0));
        // Straight across would be 6 cells (60); around the wall is longer.
        let d = f.at((0, 0)).expect("reachable");
        assert!(d > 60, "{d}");
        // Following the field reaches the target without crossing the wall.
        let mut c = (0, 0);
        for _ in 0..60 {
            let Some(n) = f.next_step(&g, c) else { break };
            assert!(!walls.contains(&n));
            c = n;
        }
        assert_eq!(c, (6, 0));
        // A wall cell is unreachable.
        assert_eq!(f.at((2, 0)), None);
    }

    #[test]
    fn invalidate_drops_only_the_overlapping_tiles() {
        let mut g = grid(&[]);
        let n = g.tiles.len();
        g.invalidate(Vec3::new(1.0, 0.0, 1.0), Vec3::new(2.0, 0.0, 2.0));
        assert_eq!(g.tiles.len(), n - 1);
        assert!(!g.tiles.contains_key(&(0, 0)));
    }
}
