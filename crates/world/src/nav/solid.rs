//! Structures in the navmesh: convex hulls standing on, or in, the terrain.
//!
//! A hull is not mixed into the SDF samples, because a fence thinner than a
//! voxel would fall between them. Instead each cell it covers gets the
//! hull's own height range there, cut out of the air over the terrain's
//! floors, as Recast's rasteriser does with triangles. Its top is a floor
//! of its own, so ramps and roofs can be walked.

use fate_core::math::I64Vec3;
use fate_core::{CHUNK_SIZE, Vec3, WorldPos};

use super::field::{Field, NONE, Span};
use super::{NavConfig, TileCoord, Y_PER_M};
use crate::voxel::VOXEL;

/// A structure for [`super::NavTiles::place`].
#[derive(Clone, Debug, PartialEq)]
pub struct Obstacle {
    /// What its points are relative to.
    pub at: WorldPos,
    /// The corners of its convex parts, m.
    pub solids: Vec<Vec<Vec3>>,
    /// Its doors: an id for [`super::NavTiles::set_door`], and the corners
    /// of the shut door.
    pub doors: Vec<(u64, Vec<Vec3>)>,
}

/// One hull as a tile reads it: x and z in cells and y in 1/16 m, from the
/// input's corner.
#[derive(Clone, Debug, PartialEq)]
pub(super) struct Solid {
    pub points: Vec<Vec3>,
    /// The door this is, if it is one.
    pub door: Option<u64>,
}

/// Overlaps smaller than this do not count, in cells: a wall face right on
/// a cell's side is not in the cell.
const SLACK: f32 = 0.01;

impl Obstacle {
    /// The tiles that read it: those it stands in, and those whose border it
    /// reaches.
    pub(super) fn tiles(&self, cfg: &NavConfig) -> Vec<TileCoord> {
        let reach = cfg.border() as f32 * VOXEL + cfg.agent_radius_m;
        let all = self.solids.iter().chain(self.doors.iter().map(|d| &d.1));
        let mut out: Vec<TileCoord> = Vec::new();
        for hull in all {
            let (lo, hi) = bounds(hull);
            let on = |c: i64, v: f32| c + libm::floorf(v / CHUNK_SIZE) as i64;
            let (a, l) = (self.at.chunk, self.at.local);
            for x in on(a.x, l.x + lo.x - reach)..=on(a.x, l.x + hi.x + reach) {
                for z in on(a.z, l.z + lo.z - reach)..=on(a.z, l.z + hi.z + reach) {
                    out.push(TileCoord::new(x, z));
                }
            }
        }
        out.sort_unstable();
        out.dedup();
        out
    }

    /// Appends the hulls that reach into a tile whose samples start `border`
    /// cells before `coord`'s corner and are `side` cells wide.
    pub(super) fn collect(
        &self,
        coord: TileCoord,
        base: i64,
        (border, side): (usize, usize),
        cfg: &NavConfig,
        out: &mut Vec<Solid>,
    ) {
        let off = (self.at.chunk - I64Vec3::new(coord.x, base, coord.z)).as_vec3() * CHUNK_SIZE
            + self.at.local;
        let mut add = |hull: &[Vec3], door: Option<u64>| {
            let points: Vec<Vec3> = hull
                .iter()
                .map(|p| {
                    let p = *p + off;
                    let cell = |v: f32| v / VOXEL + border as f32;
                    Vec3::new(cell(p.x), p.y * Y_PER_M, cell(p.z))
                })
                .collect();
            let grow = grow(door, cfg);
            let (lo, hi) = bounds(&points);
            let in_reach = |lo: f32, hi: f32| hi + grow > 0.0 && lo - grow < side as f32;
            if !points.is_empty() && in_reach(lo.x, hi.x) && in_reach(lo.z, hi.z) {
                out.push(Solid { points, door });
            }
        };
        for h in &self.solids {
            add(h, None);
        }
        for (id, h) in &self.doors {
            add(h, Some(*id));
        }
    }
}

/// A door's area reaches an agent's radius past it, so nobody stands with
/// their nose in it. In cells.
fn grow(door: Option<u64>, cfg: &NavConfig) -> f32 {
    door.map_or(0.0, |_| cfg.agent_radius_m / VOXEL)
}

fn bounds(p: &[Vec3]) -> (Vec3, Vec3) {
    p.iter()
        .fold((Vec3::MAX, Vec3::MIN), |(l, h), p| (l.min(*p), h.max(*p)))
}

/// The heights a hull covers in a cell.
#[derive(Copy, Clone)]
struct Cover {
    lo: f32,
    hi: f32,
    /// Its top's rise per cell along x and z.
    slope: (f32, f32),
}

/// A convex outline in (s, y): its lower and its upper side, by s.
#[derive(Default)]
struct Outline {
    lower: Vec<(f32, f32)>,
    upper: Vec<(f32, f32)>,
}

impl Outline {
    /// The outline around `p`.
    fn new(mut p: Vec<(f32, f32)>) -> Self {
        p.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
        let side = |sign: f32| {
            let mut out: Vec<(f32, f32)> = Vec::new();
            for &c in &p {
                while let [.., a, b] = out[..] {
                    let turn = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
                    if turn * sign > 0.0 {
                        break;
                    }
                    out.pop();
                }
                out.push(c);
            }
            out
        };
        Self {
            lower: side(1.0),
            upper: side(-1.0),
        }
    }

    /// The stretch of `a..b` it covers.
    fn clip(&self, a: f32, b: f32) -> Option<(f32, f32)> {
        let (first, last) = (self.lower.first()?.0, self.lower.last()?.0);
        let (a, b) = (a.max(first), b.min(last));
        (a <= b).then_some((a, b))
    }

    /// The highest (`sign` 1) or lowest (−1) point of `side` over `a..=b`.
    fn most(side: &[(f32, f32)], a: f32, b: f32, sign: f32) -> f32 {
        let mut best = f32::MIN;
        for p in side.iter().filter(|p| p.0 >= a && p.0 <= b) {
            best = best.max(p.1 * sign);
        }
        for w in side.windows(2) {
            for s in [a, b] {
                if w[0].0 < s && s < w[1].0 {
                    let y = w[0].1 + (w[1].1 - w[0].1) * ((s - w[0].0) / (w[1].0 - w[0].0));
                    best = best.max(y * sign);
                }
            }
        }
        best * sign
    }

    /// How steeply the top rises over `a..=b`.
    fn rise(&self, a: f32, b: f32) -> f32 {
        if b - a < 0.05 {
            return 0.0;
        }
        let at = |s: f32| Self::most(&self.upper, s, s, 1.0);
        (at(b) - at(a)) / (b - a)
    }
}

/// Everything of the hull with its `axis` (0: x, 2: z) in `lo..hi`, seen
/// along that axis.
fn slab(p: &[Vec3], axis: usize, lo: f32, hi: f32) -> Outline {
    let other = 2 - axis;
    let mut out: Vec<(f32, f32)> = p
        .iter()
        .filter(|q| q[axis] >= lo && q[axis] <= hi)
        .map(|q| (q[other], q.y))
        .collect();
    // Where the lines between its corners cross the slab's two faces.
    for (i, a) in p.iter().enumerate() {
        for b in &p[i + 1..] {
            for face in [lo, hi] {
                let (s, t) = (a[axis] - face, b[axis] - face);
                if (s < 0.0) != (t < 0.0) && s != t {
                    let q = *a + (*b - *a) * (s / (s - t));
                    out.push((q[other], q.y));
                }
            }
        }
    }
    Outline::new(out)
}

/// Calls `f(x, z, cover)` for every cell of a `w`-wide field that the hull
/// comes within `grow` cells of.
fn cells(points: &[Vec3], w: usize, grow: f32, mut f: impl FnMut(usize, usize, Cover)) {
    let (lo, hi) = bounds(points);
    let range = |a: f32, b: f32| {
        let from = libm::floorf(a - grow).max(0.0) as usize;
        let to = libm::ceilf(b + grow).clamp(0.0, w as f32) as usize;
        from..to
    };
    let (xs, zs) = (range(lo.x, hi.x), range(lo.z, hi.z));
    // The part of a cell's side that counts.
    let span = |k: usize| (k as f32 - grow + SLACK, (k + 1) as f32 + grow - SLACK);
    let rows: Vec<Outline> = zs
        .clone()
        .map(|z| slab(points, 2, span(z).0, span(z).1))
        .collect();
    for x in xs {
        let (x0, x1) = span(x);
        let column = slab(points, 0, x0, x1);
        for (z, row) in zs.clone().zip(&rows) {
            let (z0, z1) = span(z);
            // Convex, so the hull is in the cell when the slab's shadow is.
            let (Some((c, d)), Some((a, b))) = (column.clip(z0, z1), row.clip(x0, x1)) else {
                continue;
            };
            let cover = Cover {
                lo: Outline::most(&column.lower, c, d, -1.0),
                hi: Outline::most(&column.upper, c, d, 1.0),
                slope: (row.rise(a, b), column.rise(c, d)),
            };
            f(x, z, cover);
        }
    }
}

/// Cuts the solids out of the field's air and marks the doors' floors.
/// Returns the doors, whose areas count from 1.
pub(super) fn apply(f: &mut Field, solids: &[Solid], cfg: &NavConfig) -> Vec<u64> {
    let mut doors: Vec<u64> = Vec::new();
    if solids.is_empty() {
        return doors;
    }
    let height = (cfg.agent_height_m * Y_PER_M).ceil() as i32;
    let ny2 = cfg.min_normal_y * cfg.min_normal_y;
    let w = f.w;
    let mut all: Vec<Vec<Span>> = (0..w * w)
        .map(|c| f.spans[f.cell(c % w, c / w)].to_vec())
        .collect();
    for s in solids.iter().filter(|s| s.door.is_none()) {
        cells(&s.points, w, 0.0, |x, z, c| {
            // Rises are in 1/16 m per cell.
            let per = VOXEL * Y_PER_M;
            let (gx, gz) = (c.slope.0 / per, c.slope.1 / per);
            let walk = 1.0 >= ny2 * (1.0 + gx * gx + gz * gz);
            // The top in the cell's middle, as the terrain's floors are.
            let top = if walk {
                c.hi - 0.5 * (c.slope.0.abs() + c.slope.1.abs())
            } else {
                c.hi
            };
            let limit = |v: f32| libm::floorf(v + 0.5).clamp(0.0, u16::MAX as f32) as i32;
            let (lo, hi) = (limit(c.lo), limit(top).max(limit(c.lo)));
            cut(&mut all[x + z * w], (lo, hi, walk), height);
        });
    }
    for s in solids {
        let Some(id) = s.door else { continue };
        // More doors in one tile than areas: the rest stay open.
        let k = doors.iter().position(|d| *d == id).unwrap_or(doors.len());
        if k >= u8::MAX as usize {
            continue;
        }
        if k == doors.len() {
            doors.push(id);
        }
        cells(&s.points, w, grow(s.door, cfg), |x, z, c| {
            for p in &mut all[x + z * w] {
                let y = p.y as f32;
                if y >= c.lo - 2.0 * f.climb as f32 && y < c.hi {
                    p.area = k as u8 + 1;
                }
            }
        });
    }
    f.spans.clear();
    f.start.clear();
    for c in &all {
        f.start.push(f.spans.len() as u32);
        f.spans.extend_from_slice(c);
    }
    f.start.push(f.spans.len() as u32);
    doors
}

/// Takes `lo..hi` out of the air above a cell's floors.
fn cut(cell: &mut Vec<Span>, (lo, hi, walk): (i32, i32, bool), height: i32) {
    let mut out: Vec<Span> = Vec::with_capacity(cell.len() + 1);
    for s in cell.iter() {
        let (y, top) = (s.y as i32, s.y as i32 + s.clear as i32);
        if hi <= y || lo >= top {
            out.push(*s);
            continue;
        }
        if lo > y {
            out.push(Span {
                clear: (lo - y) as u16,
                walk: s.walk && lo - y >= height,
                ..*s
            });
        }
        if hi < top {
            out.push(Span {
                y: hi as u16,
                clear: (top - hi) as u16,
                walk: walk && top - hi >= height,
                con: [NONE; 4],
                reg: 0,
                area: 0,
            });
        }
    }
    *cell = out;
}
