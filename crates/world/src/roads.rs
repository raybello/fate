//! Open-world roads and tunnels (FATE-128): a road network generated from
//! the seed, as a pure function of it.
//!
//! 1. **Points of interest**: the town and the settlement, plus `pois`
//!    seeded sites between `poi_min_m` and `poi_max_m` from spawn, on dry
//!    land, apart from each other and from the mission route.
//! 2. **Links**: pairs nearest first (Kruskal), each kept when it joins two
//!    parts of the network and can be built, until every site is joined
//!    (the town and the settlement already share their dirt road); then up
//!    to `extra_links` more, so the network has loops.
//! 3. **Paths**: A* on a `grid_m` grid of ground heights, each step costing
//!    its length times `1 + slope_cost · grade²`, so roads follow valleys
//!    and contour round hills. Water costs `water_cost` more.
//! 4. **Shape**: Chaikin corner cutting, `smooth_passes` times, then points
//!    every `step_m`.
//! 5. **Profile**: the ground heights averaged over `profile_window_m`,
//!    then clamped to `max_grade` between neighbours with both ends pinned
//!    to the ground (cut and fill). A link whose ends are too far apart in
//!    height for the grade is dropped.
//! 6. **Tunnels**: where the cut is deeper than `tunnel_depth_m` for at
//!    least `tunnel_min_m`, the road goes through the hill instead: the
//!    ground above stays, and the chunks carve the tunnel out of the voxels
//!    (so it can still be dug, widened or blasted).
//!
//! Everything uses `+ − × ÷`, `sqrt`, `floor` and integer A* keys, with
//! ties broken by cell index, so every platform builds the same network.

use std::cmp::Reverse;
use std::collections::{BTreeMap, BinaryHeap};

use fate_core::Vec2;
use fate_core::rng::{self, Rng};
use serde::Deserialize;

/// Road generation (`data/worldgen.ron` `open_world.roads`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RoadParams {
    /// Seeded points of interest besides the town and the settlement.
    pub pois: u32,
    /// Their distance from spawn, m.
    pub poi_min_m: f32,
    /// See `poi_min_m`.
    pub poi_max_m: f32,
    /// Least distance between two points of interest, m.
    pub poi_gap_m: f32,
    /// Least distance from the mission route, m.
    pub poi_route_clear_m: f32,
    /// Extra links beyond the spanning tree.
    pub extra_links: u32,
    /// A* grid cell, m.
    pub grid_m: f32,
    /// How far beyond a link's two ends A* may search, m.
    pub search_margin_m: f32,
    /// Step cost factor on the square of the grade.
    pub slope_cost: f32,
    /// Extra cost factor for a step through water.
    pub water_cost: f32,
    /// Steps steeper than this (rise over run) cost `steep_cost` times
    /// more again, so roads go round hills rather than over them.
    pub steep_grade: f32,
    /// See `steep_grade`.
    pub steep_cost: f32,
    /// Corner-cutting passes.
    pub smooth_passes: u32,
    /// Spacing of the road's points, m.
    pub step_m: f32,
    /// Window of the height average, m.
    pub profile_window_m: f32,
    /// Steepest grade between two points (rise over run).
    pub max_grade: f32,
    /// Asphalt width, m.
    pub width_m: f32,
    /// Dirt shoulder each side, m.
    pub shoulder_m: f32,
    /// Distance over which cut and fill blend back to the ground, m.
    pub blend_m: f32,
    /// A cut deeper than this becomes a tunnel, m.
    pub tunnel_depth_m: f32,
    /// Shortest tunnel, m; shorter deep cuts stay open.
    pub tunnel_min_m: f32,
    /// Longest tunnel, m: a link that would need a longer one is dropped.
    pub tunnel_max_m: f32,
    /// No caves within this of a road's centre line, m (they fade in over
    /// [`CAVE_FADE_M`] beyond).
    pub cave_clear_m: f32,
    /// Tunnel width at the floor, m.
    pub tunnel_width_m: f32,
    /// Wall height before the arch starts, m.
    pub tunnel_wall_m: f32,
    /// Height at the crown, m.
    pub tunnel_height_m: f32,
}

/// One point of a road.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RoadPoint {
    /// Position, m.
    pub pos: Vec2,
    /// Road surface height, m.
    pub h: f32,
    /// The ground height there before the road, m.
    pub ground: f32,
    /// In a tunnel.
    pub tunnel: bool,
}

/// One road between two points of interest.
#[derive(Clone, Debug, PartialEq)]
pub struct Road {
    /// Index of its start in [`RoadNetwork::pois`].
    pub from: usize,
    /// Index of its end.
    pub to: usize,
    /// Its points, `step_m` apart.
    pub points: Vec<RoadPoint>,
}

impl Road {
    /// Its tunnels: index ranges of points, each `[first, last]`.
    pub fn tunnels(&self) -> Vec<(usize, usize)> {
        tunnels_of(&self.points)
    }

    /// Its length, m.
    pub fn length(&self) -> f32 {
        self.points
            .windows(2)
            .map(|w| (w[1].pos - w[0].pos).length())
            .sum()
    }
}

/// What a column sees of the nearest road.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct RoadHit {
    /// Horizontal distance from the centre line, m.
    pub dist: f32,
    /// Road surface height there, m.
    pub height: f32,
    /// Whether that stretch is a tunnel.
    pub tunnel: bool,
}

/// The generated network.
#[derive(Clone, Debug, PartialEq)]
pub struct RoadNetwork {
    /// Points of interest: 0 is the town, 1 the settlement, then the seeded
    /// sites.
    pub pois: Vec<Vec2>,
    /// The roads.
    pub roads: Vec<Road>,
    /// Parameters it was built with.
    pub params: RoadParams,
    /// Segments `(road, first point)` by grid cell of [`LOOKUP_M`].
    lookup: BTreeMap<(i32, i32), Vec<(u32, u32)>>,
}

/// Lookup grid cell, m.
const LOOKUP_M: f32 = 64.0;

/// Points either side of a tunnel mouth that are made a straight line, so
/// its portal (17.5 m long) stands along the road.
const MOUTH_STRAIGHT: usize = 3;

/// The tunnel runs of `points`, each `[first, last]`.
fn tunnels_of(points: &[RoadPoint]) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, p) in points.iter().enumerate() {
        match (p.tunnel, start) {
            (true, None) => start = Some(i),
            (false, Some(s)) => {
                out.push((s, i - 1));
                start = None;
            }
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, points.len() - 1));
    }
    out
}

/// Caves fade back in over this beyond `cave_clear_m`, m.
pub const CAVE_FADE_M: f32 = 20.0;

/// Distance from `p` to segment `a`–`b` and how far along it, 0..1.
fn to_segment(p: Vec2, a: Vec2, b: Vec2) -> (f32, f32) {
    let ab = b - a;
    let l2 = ab.length_squared();
    let t = if l2 > 0.0 {
        ((p - a).dot(ab) / l2).clamp(0.0, 1.0)
    } else {
        0.0
    };
    ((p - (a + ab * t)).length(), t)
}

/// What [`RoadNetwork::build`] needs from the world.
pub struct RoadSite<'a> {
    /// Ground height at `(x, z)` before roads, m.
    pub ground: &'a dyn Fn(f32, f32) -> f32,
    /// True where a road may not end: water, the mission route.
    pub blocked: &'a dyn Fn(Vec2) -> bool,
    /// True where the ground is water.
    pub wet: &'a dyn Fn(f32, f32) -> bool,
    /// Where roads leave the town, and its radius, m.
    pub town_radius_m: f32,
    /// The settlement's centre and pad radius, m.
    pub settlement: (Vec2, f32),
}

impl RoadNetwork {
    /// Builds the network for `seed`.
    pub fn build(seed: u64, p: &RoadParams, site: &RoadSite) -> Self {
        // A stream of its own, so the generator's streams stay as they were.
        let mut r = rng::stream(seed ^ 0x0f3e_0128_0000_0000, rng::WORLDGEN);
        let mut pois = vec![Vec2::ZERO, site.settlement.0];
        let mut tries = 0;
        while pois.len() < 2 + p.pois as usize && tries < 400 {
            tries += 1;
            let a = (r.next_u64() >> 40) as f32 / (1u32 << 24) as f32 * core::f32::consts::TAU;
            let t = (r.next_u64() >> 40) as f32 / (1u32 << 24) as f32;
            let d = p.poi_min_m + (p.poi_max_m - p.poi_min_m) * t;
            let at = Vec2::new(libm::cosf(a), libm::sinf(a)) * d;
            if (site.blocked)(at) || pois.iter().any(|q| (*q - at).length() < p.poi_gap_m) {
                continue;
            }
            pois.push(at);
        }
        // Kruskal with fallback: try pairs nearest first, keep a road when
        // it joins two parts of the network and can be built, until all are
        // joined; then up to `extra_links` more roads for loops. The town
        // and the settlement start joined by the mission road.
        let n = pois.len();
        let mut part: Vec<usize> = (0..n).collect();
        part[1] = 0;
        fn root(part: &mut [usize], mut a: usize) -> usize {
            while part[a] != a {
                part[a] = part[part[a]];
                a = part[a];
            }
            a
        }
        let mut pairs: Vec<(f32, usize, usize)> = (0..n)
            .flat_map(|a| (a + 1..n).map(move |b| (a, b)))
            .filter(|&(a, b)| (a, b) != (0, 1))
            .map(|(a, b)| ((pois[a] - pois[b]).length(), a, b))
            .collect();
        pairs.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        let mut roads = Vec::new();
        let mut extra = 0;
        for &(_, a, b) in &pairs {
            let joins = root(&mut part, a) != root(&mut part, b);
            if !joins && extra >= p.extra_links {
                continue;
            }
            let start = Self::gate(&pois, a, b, site);
            let end = Self::gate(&pois, b, a, site);
            if let Some(points) = Self::route(p, site, start, end) {
                if joins {
                    let (ra, rb) = (root(&mut part, a), root(&mut part, b));
                    part[ra] = rb;
                } else {
                    extra += 1;
                }
                roads.push(Road {
                    from: a,
                    to: b,
                    points,
                });
            }
        }
        let mut net = Self {
            pois,
            roads,
            params: p.clone(),
            lookup: BTreeMap::new(),
        };
        net.index();
        net
    }

    /// Where a road from point `a` towards `b` starts: the town's edge, the
    /// settlement pad's edge, or the site itself.
    fn gate(pois: &[Vec2], a: usize, b: usize, site: &RoadSite) -> Vec2 {
        let dir = (pois[b] - pois[a]).normalize_or(Vec2::X);
        match a {
            0 => dir * site.town_radius_m,
            1 => pois[1] + dir * site.settlement.1,
            _ => pois[a],
        }
    }

    /// The road from `a` to `b`, or `None` if it cannot meet the grade.
    fn route(p: &RoadParams, site: &RoadSite, a: Vec2, b: Vec2) -> Option<Vec<RoadPoint>> {
        let cells = Self::astar(p, site, a, b)?;
        let mut line = vec![a];
        line.extend(cells.iter().skip(1).take(cells.len().saturating_sub(2)));
        line.push(b);
        for _ in 0..p.smooth_passes {
            line = chaikin(&line);
        }
        let (mut line, ds) = resample(&line, p.step_m);
        let points = Self::shape(p, site, &line, ds)?;
        // Straight across every tunnel mouth: `MOUTH_STRAIGHT` points either
        // side become a straight line, so the portal stands along the road.
        // Then the profile and the tunnels again, on the straightened line.
        let mut mouths: Vec<usize> = Vec::new();
        for (a, b) in tunnels_of(&points) {
            mouths.push(a);
            mouths.push(b);
        }
        if mouths.is_empty() {
            return Some(points);
        }
        let last = line.len() - 1;
        for m in mouths {
            // The straight line through the points `MOUTH_STRAIGHT` either
            // side; points that far from the mouth lie on it, and it eases
            // back to the curve over as many again, with no kink.
            let (i, j) = (
                m.saturating_sub(MOUTH_STRAIGHT),
                (m + MOUTH_STRAIGHT).min(last),
            );
            let (pa, pb) = (line[i], line[j]);
            let axis = (pb - pa).normalize_or(Vec2::X);
            let orig = line.clone();
            let reach = 2 * MOUTH_STRAIGHT;
            for k in m.saturating_sub(reach)..=(m + reach).min(last) {
                let off = k.abs_diff(m);
                let w = if off <= MOUTH_STRAIGHT {
                    1.0
                } else {
                    1.0 - smoothstep01((off - MOUTH_STRAIGHT) as f32 / MOUTH_STRAIGHT as f32)
                };
                let on = pa + axis * (orig[k] - pa).dot(axis);
                line[k] = orig[k] + (on - orig[k]) * w;
            }
        }
        // Points on the straight moved along it: space them evenly again.
        let (line, ds) = resample(&line, p.step_m);
        Self::shape(p, site, &line, ds)
    }

    /// Heights and tunnels for the points of `line`, `ds` m apart along it.
    fn shape(p: &RoadParams, site: &RoadSite, line: &[Vec2], ds: f32) -> Option<Vec<RoadPoint>> {
        let raw: Vec<f32> = line.iter().map(|q| (site.ground)(q.x, q.y)).collect();
        let chord: Vec<f32> = line.windows(2).map(|w| (w[1] - w[0]).length()).collect();
        let h = profile(&raw, &chord, p)?;
        let mut points: Vec<RoadPoint> = line
            .iter()
            .zip(raw.iter().zip(&h))
            .map(|(&pos, (&ground, &h))| RoadPoint {
                pos,
                h,
                ground,
                tunnel: ground - h > p.tunnel_depth_m,
            })
            .collect();
        // Open gaps shorter than `tunnel_min_m` between two tunnels join
        // them: no short open cut between two portals.
        let min_pts = (p.tunnel_min_m / p.step_m).ceil() as usize;
        let mut last_tunnel: Option<usize> = None;
        for i in 0..points.len() {
            if points[i].tunnel {
                if let Some(l) = last_tunnel
                    && i - l > 1
                    && i - l <= min_pts
                {
                    for q in &mut points[l + 1..i] {
                        q.tunnel = true;
                    }
                }
                last_tunnel = Some(i);
            }
        }
        // Deep cuts shorter than `tunnel_min_m` stay open; a link that would
        // need a tunnel longer than `tunnel_max_m` is not built.
        for (a, b) in tunnels_of(&points) {
            if b + 1 - a < min_pts {
                for q in &mut points[a..=b] {
                    q.tunnel = false;
                }
            } else if (b - a) as f32 * ds > p.tunnel_max_m {
                return None;
            }
        }
        Some(points)
    }

    /// A* over the grid between `a` and `b`: the cell centres of the path.
    fn astar(p: &RoadParams, site: &RoadSite, a: Vec2, b: Vec2) -> Option<Vec<Vec2>> {
        let g = p.grid_m;
        let lo = a.min(b) - Vec2::splat(p.search_margin_m);
        let hi = a.max(b) + Vec2::splat(p.search_margin_m);
        let nx = ((hi.x - lo.x) / g).ceil() as i32 + 1;
        let nz = ((hi.y - lo.y) / g).ceil() as i32 + 1;
        let at = |i: i32, k: i32| lo + Vec2::new(i as f32, k as f32) * g;
        let cell = |v: Vec2| {
            (
                (((v.x - lo.x) / g).round() as i32).clamp(0, nx - 1),
                (((v.y - lo.y) / g).round() as i32).clamp(0, nz - 1),
            )
        };
        let idx = |i: i32, k: i32| (k * nx + i) as usize;
        let n = (nx * nz) as usize;
        let mut height = vec![f32::NAN; n];
        let mut wet = vec![0u8; n];
        let mut h_at = |i: i32, k: i32| {
            let j = idx(i, k);
            if height[j].is_nan() {
                let v = at(i, k);
                height[j] = (site.ground)(v.x, v.y);
                wet[j] = 1 + u8::from((site.wet)(v.x, v.y));
            }
            (height[j], wet[j] == 2)
        };
        let (si, sk) = cell(a);
        let (ti, tk) = cell(b);
        let target = at(ti, tk);
        let mut best = vec![u64::MAX; n];
        let mut from = vec![u32::MAX; n];
        let mut open = BinaryHeap::new();
        let key = |c: f32| (c * 100.0) as u64;
        best[idx(si, sk)] = 0;
        open.push(Reverse((
            key((at(si, sk) - target).length()),
            idx(si, sk) as u32,
        )));
        const STEPS: [(i32, i32); 8] = [
            (1, 0),
            (-1, 0),
            (0, 1),
            (0, -1),
            (1, 1),
            (1, -1),
            (-1, 1),
            (-1, -1),
        ];
        while let Some(Reverse((_, j))) = open.pop() {
            let j = j as usize;
            let (i, k) = ((j as i32) % nx, (j as i32) / nx);
            if (i, k) == (ti, tk) {
                let mut path = vec![at(i, k)];
                let mut c = j;
                while from[c] != u32::MAX {
                    c = from[c] as usize;
                    path.push(at(c as i32 % nx, c as i32 / nx));
                }
                path.reverse();
                return Some(path);
            }
            let (h0, _) = h_at(i, k);
            for (di, dk) in STEPS {
                let (i2, k2) = (i + di, k + dk);
                if i2 < 0 || k2 < 0 || i2 >= nx || k2 >= nz {
                    continue;
                }
                let (h1, w) = h_at(i2, k2);
                let len = g * if di != 0 && dk != 0 {
                    core::f32::consts::SQRT_2
                } else {
                    1.0
                };
                let grade = (h1 - h0) / len;
                let mut c = len * (1.0 + p.slope_cost * grade * grade);
                if grade.abs() > p.steep_grade {
                    c *= p.steep_cost;
                }
                if w {
                    c *= 1.0 + p.water_cost;
                }
                let j2 = idx(i2, k2);
                let cost = best[j].saturating_add(key(c));
                if cost < best[j2] {
                    best[j2] = cost;
                    from[j2] = j as u32;
                    let h = key((at(i2, k2) - target).length());
                    open.push(Reverse((cost.saturating_add(h), j2 as u32)));
                }
            }
        }
        None
    }

    /// Fills the segment lookup.
    fn index(&mut self) {
        let reach = self.params.width_m * 0.5 + self.params.shoulder_m + self.params.blend_m;
        let reach = reach
            .max(self.params.tunnel_width_m * 0.5 + 4.0)
            .max(self.params.cave_clear_m + CAVE_FADE_M);
        for (ri, road) in self.roads.iter().enumerate() {
            for (si, w) in road.points.windows(2).enumerate() {
                let lo = w[0].pos.min(w[1].pos) - Vec2::splat(reach);
                let hi = w[0].pos.max(w[1].pos) + Vec2::splat(reach);
                for k in (lo.y / LOOKUP_M).floor() as i32..=(hi.y / LOOKUP_M).floor() as i32 {
                    for i in (lo.x / LOOKUP_M).floor() as i32..=(hi.x / LOOKUP_M).floor() as i32 {
                        self.lookup
                            .entry((i, k))
                            .or_default()
                            .push((ri as u32, si as u32));
                    }
                }
            }
        }
    }

    /// The nearest road to `pos` within its blend reach, if any.
    pub fn nearest(&self, pos: Vec2) -> Option<RoadHit> {
        let c = (
            (pos.x / LOOKUP_M).floor() as i32,
            (pos.y / LOOKUP_M).floor() as i32,
        );
        let segs = self.lookup.get(&c)?;
        let mut best: Option<RoadHit> = None;
        for &(ri, si) in segs {
            let pts = &self.roads[ri as usize].points;
            let (a, b) = (pts[si as usize], pts[si as usize + 1]);
            let (d, t) = to_segment(pos, a.pos, b.pos);
            if best.is_none_or(|h| d < h.dist) {
                best = Some(RoadHit {
                    dist: d,
                    height: a.h + (b.h - a.h) * t,
                    tunnel: a.tunnel || b.tunnel,
                });
            }
        }
        best
    }

    /// The lowest tunnel floor within `reach` m of the square `lo`..`hi`,
    /// if any tunnel passes there, m.
    pub fn tunnel_floor_in(&self, lo: Vec2, hi: Vec2) -> Option<f32> {
        let mut floor: Option<f32> = None;
        let k0 = (lo.y / LOOKUP_M).floor() as i32;
        let k1 = (hi.y / LOOKUP_M).floor() as i32;
        let i0 = (lo.x / LOOKUP_M).floor() as i32;
        let i1 = (hi.x / LOOKUP_M).floor() as i32;
        let reach = self.params.tunnel_width_m * 0.5 + 4.0;
        for k in k0..=k1 {
            for i in i0..=i1 {
                for &(ri, si) in self.lookup.get(&(i, k)).into_iter().flatten() {
                    let pts = &self.roads[ri as usize].points;
                    for q in [pts[si as usize], pts[si as usize + 1]] {
                        let inside = q.pos.x >= lo.x - reach
                            && q.pos.x <= hi.x + reach
                            && q.pos.y >= lo.y - reach
                            && q.pos.y <= hi.y + reach;
                        if q.tunnel && inside {
                            floor = Some(floor.map_or(q.h, |f: f32| f.min(q.h)));
                        }
                    }
                }
            }
        }
        floor
    }

    /// Signed distance (m) from `(lateral, up)` in a tunnel's cross-section
    /// to its inside: negative inside. `lateral` is from the centre line,
    /// `up` above the road surface. A box `tunnel_width_m` wide up to
    /// `tunnel_wall_m`, then an elliptic arch to `tunnel_height_m`.
    pub fn tunnel_section(&self, lateral: f32, up: f32) -> f32 {
        let p = &self.params;
        let hw = p.tunnel_width_m * 0.5;
        let body = (lateral.abs() - hw).max(-up).max(up - p.tunnel_height_m);
        if up <= p.tunnel_wall_m {
            return body;
        }
        let rise = (p.tunnel_height_m - p.tunnel_wall_m).max(0.1);
        let ey = (up - p.tunnel_wall_m) * hw / rise;
        body.max((lateral * lateral + ey * ey).sqrt() - hw)
    }
}

/// Hermite smoothstep of `t` in 0..1.
fn smoothstep01(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// One pass of Chaikin's corner cutting, keeping both ends.
fn chaikin(line: &[Vec2]) -> Vec<Vec2> {
    if line.len() < 3 {
        return line.to_vec();
    }
    let mut out = Vec::with_capacity(line.len() * 2);
    out.push(line[0]);
    for w in line.windows(2) {
        out.push(w[0] * 0.75 + w[1] * 0.25);
        out.push(w[0] * 0.25 + w[1] * 0.75);
    }
    out.push(line[line.len() - 1]);
    out
}

/// Points at most `step` m apart along `line`, evenly spaced, ends
/// included, and their spacing along the line.
fn resample(line: &[Vec2], step: f32) -> (Vec<Vec2>, f32) {
    let total: f32 = line.windows(2).map(|w| (w[1] - w[0]).length()).sum();
    let n = ((total / step).ceil() as usize).max(1);
    let step = total / n as f32;
    let mut out = Vec::with_capacity(n + 1);
    out.push(line[0]);
    let (mut seg, mut into) = (0usize, 0.0f32);
    for k in 1..n {
        let mut want = step;
        loop {
            let len = (line[seg + 1] - line[seg]).length();
            if into + want <= len || seg + 2 >= line.len() {
                into += want;
                let t = if len > 0.0 {
                    (into / len).min(1.0)
                } else {
                    0.0
                };
                out.push(line[seg] + (line[seg + 1] - line[seg]) * t);
                break;
            }
            want -= len - into;
            into = 0.0;
            seg += 1;
        }
        let _ = k;
    }
    out.push(line[line.len() - 1]);
    (out, step)
}

/// The road's heights from the ground heights `raw` at points `chord[i]` m
/// apart (point `i` to `i + 1`, straight), both ends pinned: averaged over
/// the window, kept inside what the grade allows from both ends, then
/// clamped neighbour to neighbour, so every pair meets `max_grade` over its
/// own chord. `None` if the ends are too far apart in height for the grade.
fn profile(raw: &[f32], chord: &[f32], p: &RoadParams) -> Option<Vec<f32>> {
    let n = raw.len();
    let (h0, hn) = (raw[0], raw[n - 1]);
    // Rise allowed from the start to each point, and from each to the end.
    let mut from_start = vec![0.0f32; n];
    for i in 1..n {
        from_start[i] = from_start[i - 1] + p.max_grade * chord[i - 1];
    }
    let total = from_start[n - 1];
    if (hn - h0).abs() > total {
        return None;
    }
    let mean = chord.iter().sum::<f32>() / chord.len().max(1) as f32;
    let k = ((p.profile_window_m / mean.max(0.1)) * 0.5) as usize;
    let mut h: Vec<f32> = (0..n)
        .map(|i| {
            let (a, b) = (i.saturating_sub(k), (i + k).min(n - 1));
            raw[a..=b].iter().sum::<f32>() / (b - a + 1) as f32
        })
        .collect();
    for (i, v) in h.iter_mut().enumerate() {
        let (up, down) = (from_start[i], total - from_start[i]);
        let hi = (h0 + up).min(hn + down);
        let lo = (h0 - up).max(hn - down);
        *v = v.clamp(lo, hi);
    }
    h[0] = h0;
    h[n - 1] = hn;
    for i in 1..n {
        let g = p.max_grade * chord[i - 1];
        h[i] = h[i].clamp(h[i - 1] - g, h[i - 1] + g);
    }
    for i in (0..n - 1).rev() {
        let g = p.max_grade * chord[i];
        h[i] = h[i].clamp(h[i + 1] - g, h[i + 1] + g);
    }
    // The passes can move an end by a rounding error; it meets the town or
    // the pad exactly.
    h[0] = h0;
    h[n - 1] = hn;
    Some(h)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> RoadParams {
        crate::worldgen::WorldgenParams::builtin()
            .open_world
            .roads
            .clone()
    }

    #[test]
    fn profile_meets_the_grade_and_keeps_its_ends() {
        let p = params();
        let raw: Vec<f32> = (0..200)
            .map(|i| 20.0 + 30.0 * libm::sinf(i as f32 * 0.05))
            .collect();
        let chord = vec![p.step_m; raw.len() - 1];
        let h = profile(&raw, &chord, &p).expect("feasible");
        assert_eq!((h[0], h[199]), (raw[0], raw[199]));
        let g = p.max_grade * p.step_m + 1e-4;
        assert!(h.windows(2).all(|w| (w[1] - w[0]).abs() <= g));
    }

    #[test]
    fn profile_refuses_a_cliff() {
        let p = params();
        let mut raw = vec![0.0; 5];
        raw[4] = 100.0;
        assert!(profile(&raw, &[p.step_m; 4], &p).is_none());
    }

    #[test]
    fn tunnel_section_is_inside_only_in_the_arch() {
        let net = RoadNetwork {
            pois: vec![],
            roads: vec![],
            params: params(),
            lookup: BTreeMap::new(),
        };
        let p = params();
        assert!(net.tunnel_section(0.0, 1.0) < 0.0);
        assert!(net.tunnel_section(0.0, p.tunnel_height_m - 0.2) < 0.0);
        assert!(net.tunnel_section(0.0, p.tunnel_height_m + 0.5) > 0.0);
        assert!(net.tunnel_section(p.tunnel_width_m, 1.0) > 0.0);
        assert!(net.tunnel_section(0.0, -0.5) > 0.0);
        // The upper corners are rounded off.
        assert!(net.tunnel_section(p.tunnel_width_m * 0.49, p.tunnel_height_m - 0.3) > 0.0);
    }

    #[test]
    fn resample_keeps_ends_and_spacing() {
        let line = [Vec2::ZERO, Vec2::new(100.0, 0.0), Vec2::new(100.0, 50.0)];
        let (r, _) = resample(&line, 8.0);
        assert_eq!(r[0], line[0]);
        assert_eq!(*r.last().unwrap(), line[2]);
        for w in r.windows(2) {
            let d = (w[1] - w[0]).length();
            assert!(d <= 8.0 + 1e-3, "{d}");
        }
    }
}
