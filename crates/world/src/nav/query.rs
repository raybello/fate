//! Path queries: Detour's `dtNavMeshQuery` over a [`NavMesh`].
//!
//! A path comes in two steps. [`NavQuery::find_path`] searches the polygons
//! and returns a *corridor*, the polygons to cross; [`straight_path`] pulls
//! a string through it and returns the corners to walk to.

use std::cmp::Reverse;
use std::collections::BinaryHeap;

use fate_core::Vec3;

use super::mesh::{NavMesh, PolyRef, Portal};

/// A point on the mesh.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct NavPoint {
    /// The polygon it is on.
    pub poly: PolyRef,
    /// Where, on the detail mesh.
    pub pos: Vec3,
}

/// A corridor from [`NavQuery::find_path`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Path {
    /// The polygons to cross, the start's first.
    pub polys: Vec<PolyRef>,
    /// False if the goal was out of reach (or past the node limit): the path
    /// then leads to the reached polygon nearest to it.
    pub complete: bool,
}

/// What [`raycast`] met.
#[derive(Clone, Debug, PartialEq)]
pub struct RayHit {
    /// How far along the segment the wall is, 0 to 1; 1 if it met none.
    pub t: f32,
    /// The wall's horizontal normal, towards the start; zero if none.
    pub normal: Vec3,
    /// The last polygon reached.
    pub last: PolyRef,
}

#[derive(Copy, Clone, Debug)]
struct Node {
    at: PolyRef,
    /// Where the path enters the polygon.
    pos: Vec3,
    cost: f32,
    parent: u32,
    /// Next node in the hash chain.
    chain: u32,
    closed: bool,
}

const NIL: u32 = u32::MAX;

/// The search's scratch memory, kept between queries.
#[derive(Clone, Debug, Default)]
pub struct NavQuery {
    nodes: Vec<Node>,
    head: Vec<u32>,
    /// (cost + estimate as ordered bits, node).
    open: BinaryHeap<Reverse<(u32, u32)>>,
}

/// Twice the signed area of `o a b` from above: negative when `b` is left
/// of `o → a`.
fn turn(o: Vec3, a: Vec3, b: Vec3) -> f32 {
    (a.x - o.x) * (b.z - o.z) - (a.z - o.z) * (b.x - o.x)
}

fn flat(v: Vec3) -> Vec3 {
    Vec3::new(v.x, 0.0, v.z)
}

/// The nearest point to `p` on segment `a b`, seen from above.
fn on_segment(p: Vec3, a: Vec3, b: Vec3) -> Vec3 {
    let d = flat(b - a);
    let len = d.length_squared();
    if len <= 0.0 {
        return a;
    }
    a + (b - a) * (flat(p - a).dot(d) / len).clamp(0.0, 1.0)
}

impl NavMesh {
    /// The ground height under `p` in polygon `r`, from the detail mesh.
    pub fn height(&self, r: PolyRef, p: Vec3) -> Option<f32> {
        let (t, _, o) = self.get(r)?;
        let d = t.detail[r.poly as usize];
        let q = p - o;
        let v = |i: u16| Vec3::from(t.detail_verts[d.vert as usize + i as usize]);
        let mut best = (f32::MAX, None);
        for tri in &t.detail_tris[d.tri as usize..(d.tri + d.tris) as usize] {
            let [a, b, c] = tri.map(v);
            let (u, w, x) = (turn(b, c, q), turn(c, a, q), turn(a, b, q));
            let all = u + w + x;
            if all >= 0.0 {
                continue;
            }
            // Outside by rounding: take the triangle it is least outside.
            let out = u.max(w).max(x);
            if out < best.0 {
                best = (out, Some((u * a.y + w * b.y + x * c.y) / all));
            }
            if out <= 0.0 {
                break;
            }
        }
        best.1.map(|y| y + o.y)
    }

    /// Is `p` over polygon `r`, seen from above?
    pub fn is_over(&self, r: PolyRef, p: Vec3) -> bool {
        let Some((t, q, o)) = self.get(r) else {
            return false;
        };
        let v = q.verts();
        let p = p - o;
        (0..v.len()).all(|k| turn(t.vert(v[k]), t.vert(v[(k + 1) % v.len()]), p) <= 0.0)
    }

    /// The point of polygon `r` nearest to `p`, seen from above, at the
    /// ground's height.
    pub fn closest(&self, r: PolyRef, p: Vec3) -> Option<Vec3> {
        let (t, q, o) = self.get(r)?;
        let mut at = p;
        if !self.is_over(r, p) {
            let v = q.verts();
            let mut best = f32::MAX;
            for k in 0..v.len() {
                let (a, b) = (o + t.vert(v[k]), o + t.vert(v[(k + 1) % v.len()]));
                let c = on_segment(p, a, b);
                let d = flat(c - p).length_squared();
                if d < best {
                    best = d;
                    at = c;
                }
            }
        }
        at.y = self.height(r, at).unwrap_or(at.y);
        Some(at)
    }

    /// The point of the mesh nearest to `p`, within `reach` of it on each
    /// axis. A floor right under or over `p` counts as nearer by a step's
    /// height, so standing on uneven ground picks the floor stood on.
    pub fn nearest(&self, p: Vec3, reach: Vec3) -> Option<NavPoint> {
        let climb = super::config().max_climb_m;
        let mut best = (f32::MAX, None);
        self.overlapping(p - reach, p + reach, |r| {
            let Some(c) = self.closest(r, p) else { return };
            let gap = (c - p).abs();
            if gap.x > reach.x || gap.y > reach.y || gap.z > reach.z {
                return;
            }
            let d = if gap.x + gap.z < 1e-4 {
                (gap.y - climb).max(0.0).powi(2)
            } else {
                gap.length_squared()
            };
            if d < best.0 {
                best = (d, Some(NavPoint { poly: r, pos: c }));
            }
        });
        best.1
    }
}

impl NavQuery {
    /// Empty scratch memory.
    pub fn new() -> Self {
        Self::default()
    }

    /// A* over the polygons from `start` to `goal`, looking at no more than
    /// `max_nodes`. `None` only if `start` is stale.
    pub fn find_path(
        &mut self,
        mesh: &NavMesh,
        start: NavPoint,
        goal: NavPoint,
        max_nodes: usize,
    ) -> Option<Path> {
        if !mesh.is_valid(start.poly) {
            return None;
        }
        let max_nodes = max_nodes.clamp(1, 1 << 16);
        self.nodes.clear();
        self.open.clear();
        self.head.clear();
        self.head.resize(max_nodes.next_power_of_two(), NIL);
        // Just under the true distance, so equal costs explore less.
        let guess = |p: Vec3| p.distance(goal.pos) * 0.999;
        let first = self.node(start.poly, start.pos);
        self.nodes[first as usize].cost = 0.0;
        self.open.push(Reverse((guess(start.pos).to_bits(), first)));
        let mut best = (guess(start.pos), first);
        while let Some(Reverse((_, i))) = self.open.pop() {
            let n = self.nodes[i as usize];
            if n.closed {
                continue;
            }
            self.nodes[i as usize].closed = true;
            if n.at == goal.poly {
                best = (0.0, i);
                break;
            }
            let from = (n.parent != NIL).then(|| self.nodes[n.parent as usize].at);
            mesh.neighbours(n.at, |p| {
                if Some(p.to) == from {
                    return;
                }
                let k = match self.find(p.to) {
                    NIL if self.nodes.len() >= max_nodes => return,
                    // A polygon is entered at its first portal's middle.
                    NIL => self.node(p.to, (p.left + p.right) * 0.5),
                    k => k,
                };
                let m = self.nodes[k as usize];
                let mut cost = n.cost + n.pos.distance(m.pos);
                let mut left = guess(m.pos);
                if p.to == goal.poly {
                    cost += m.pos.distance(goal.pos);
                    left = 0.0;
                }
                if cost >= m.cost || m.closed {
                    return;
                }
                let m = &mut self.nodes[k as usize];
                m.cost = cost;
                m.parent = i;
                if left < best.0 {
                    best = (left, k);
                }
                // Costs are never negative, so their bits sort as they do.
                self.open.push(Reverse(((cost + left).to_bits(), k)));
            });
        }
        let complete = self.nodes[best.1 as usize].at == goal.poly;
        let mut polys = Vec::new();
        let mut i = best.1;
        while i != NIL {
            polys.push(self.nodes[i as usize].at);
            i = self.nodes[i as usize].parent;
        }
        polys.reverse();
        Some(Path { polys, complete })
    }

    /// Nodes the last search looked at.
    pub fn visited(&self) -> usize {
        self.nodes.len()
    }

    fn bucket(&self, r: PolyRef) -> usize {
        let h = (r.poly as u32 | (r.slot as u32) << 16).wrapping_mul(0x9e37_79b1);
        (h >> 12) as usize & (self.head.len() - 1)
    }

    fn find(&self, r: PolyRef) -> u32 {
        let mut i = self.head[self.bucket(r)];
        while i != NIL && self.nodes[i as usize].at != r {
            i = self.nodes[i as usize].chain;
        }
        i
    }

    fn node(&mut self, at: PolyRef, pos: Vec3) -> u32 {
        let b = self.bucket(at);
        let i = self.nodes.len() as u32;
        self.nodes.push(Node {
            at,
            pos,
            cost: f32::MAX,
            parent: NIL,
            chain: self.head[b],
            closed: false,
        });
        self.head[b] = i;
        i
    }
}

/// Pulls a string through `corridor` from `from` to `to`: fills `out` with
/// the corners after `from`, at most `max`, the last being `to` if it got
/// there. A corner's polygon is the one it enters. Stops early at a stale
/// polygon.
pub fn straight_path(
    mesh: &NavMesh,
    from: Vec3,
    to: Vec3,
    corridor: &[PolyRef],
    max: usize,
    out: &mut Vec<NavPoint>,
) {
    out.clear();
    let (Some(&first), Some(&last)) = (corridor.first(), corridor.last()) else {
        return;
    };
    let (Some(from), Some(to)) = (mesh.closest(first, from), mesh.closest(last, to)) else {
        return;
    };
    let gates: Vec<Portal> = corridor
        .windows(2)
        .map_while(|w| mesh.portal(w[0], w[1]))
        .collect();
    let whole = gates.len() + 1 == corridor.len();
    let same = |a: Vec3, b: Vec3| flat(a - b).length_squared() < 1e-6;
    let mut apex = from;
    // The funnel's sides, and the gates they come from.
    let (mut l, mut r) = (from, from);
    let (mut li, mut ri) = (0, 0);
    let mut i = 0;
    // The apex only moves to a later gate or a gate's other end, so there are
    // at most two restarts per gate.
    for _ in 0..2 * (gates.len() + 2) * (gates.len() + 2) {
        if i > gates.len() || out.len() >= max {
            break;
        }
        let (gl, gr) = match gates.get(i) {
            Some(g) => (g.left, g.right),
            None if whole => (to, to),
            // The corridor broke: aim for the middle of the last good gate.
            None => break,
        };
        let mut corner = None;
        // Right side: `turn` is negative for points to the left.
        if turn(apex, r, gr) <= 0.0 {
            if same(apex, r) || turn(apex, l, gr) > 0.0 {
                (r, ri) = (gr, i);
            } else {
                corner = Some((l, li));
            }
        }
        if corner.is_none() && turn(apex, l, gl) >= 0.0 {
            if same(apex, l) || turn(apex, r, gl) < 0.0 {
                (l, li) = (gl, i);
            } else {
                corner = Some((r, ri));
            }
        }
        if let Some((p, at)) = corner {
            let poly = corridor[(at + 1).min(corridor.len() - 1)];
            if !same(p, apex) && out.last().is_none_or(|q| !same(q.pos, p)) {
                out.push(NavPoint { poly, pos: p });
            }
            (apex, l, r) = (p, p, p);
            (li, ri) = (at, at);
            i = at + 1;
            continue;
        }
        i += 1;
    }
    if out.len() < max && whole && out.last().is_none_or(|q| !same(q.pos, to)) {
        out.push(NavPoint {
            poly: last,
            pos: to,
        });
    } else if !whole
        && out.len() < max
        && let Some(g) = gates.last()
    {
        out.push(NavPoint {
            poly: g.to,
            pos: (g.left + g.right) * 0.5,
        });
    }
}

/// Walks straight from `from` towards `to` over the mesh until a wall: can
/// an agent go there directly? `None` if `from` is stale.
pub fn raycast(mesh: &NavMesh, from: NavPoint, to: Vec3) -> Option<RayHit> {
    raycast_path(mesh, from, to, &mut Vec::new())
}

/// [`raycast`], adding the polygons it crosses to `crossed`, the start's
/// first.
pub fn raycast_path(
    mesh: &NavMesh,
    from: NavPoint,
    to: Vec3,
    crossed: &mut Vec<PolyRef>,
) -> Option<RayHit> {
    let mut at = from.poly;
    let dir = flat(to - from.pos);
    let mut hit = RayHit {
        t: 1.0,
        normal: Vec3::ZERO,
        last: at,
    };
    // Each step crosses into another polygon; a straight line enters a
    // convex polygon once.
    let mut before = None;
    for _ in 0..1024 {
        // The edge the segment leaves by.
        let (mut t_out, mut edge) = (f32::MAX, None);
        let c: smallvec::SmallVec<[Vec3; super::MAX_VERTS]> = mesh.corners(at).collect();
        if c.is_empty() {
            return None;
        }
        for k in 0..c.len() {
            let (a, b) = (c[k], c[(k + 1) % c.len()]);
            let side = flat(b - a);
            // Positive when the ray heads out over this edge.
            let out = side.x * dir.z - side.z * dir.x;
            if out > 1e-9 {
                let t = -turn(a, b, from.pos) / out;
                if t < t_out {
                    (t_out, edge) = (t, Some((a, b)));
                }
            }
        }
        hit.last = at;
        crossed.push(at);
        let Some((a, b)) = edge else { return Some(hit) };
        if t_out >= 1.0 {
            return Some(hit);
        }
        let p = from.pos + dir * t_out;
        let along = flat(b - a);
        let s = |q: Vec3| flat(q - a).dot(along);
        let mut next = None;
        mesh.neighbours(at, |g| {
            // The gate on this edge that the ray passes through.
            let on = |q: Vec3| turn(a, b, q).abs() <= 1e-3 * along.length().max(1.0);
            let (x, y) = (s(g.right), s(g.left));
            let slack = 1e-3 * along.length_squared().max(1.0);
            if next.is_none()
                && Some(g.to) != before
                && on(g.left)
                && on(g.right)
                && s(p) >= x.min(y) - slack
                && s(p) <= x.max(y) + slack
            {
                next = Some(g.to);
            }
        });
        let Some(n) = next else {
            hit.t = t_out.max(0.0);
            // Inwards from the edge.
            hit.normal = Vec3::new(along.z, 0.0, -along.x).normalize_or_zero();
            return Some(hit);
        };
        before = Some(at);
        at = n;
    }
    hit.last = at;
    Some(hit)
}

/// Polygons [`move_along`] looks at.
const MOVE_POLYS: usize = 48;

/// Moves from `from` towards `to` along the mesh, sliding along walls: the
/// reachable point nearest to `to`. Adds the polygons crossed to `visited`,
/// the start's first. For short steps, not journeys. `None` if `from` is
/// stale.
pub fn move_along(
    mesh: &NavMesh,
    from: NavPoint,
    to: Vec3,
    visited: &mut Vec<PolyRef>,
) -> Option<NavPoint> {
    if !mesh.is_valid(from.poly) {
        return None;
    }
    // The common case: still on the same polygon.
    if mesh.is_over(from.poly, to) {
        visited.push(from.poly);
        let y = mesh.height(from.poly, to)?;
        return Some(NavPoint {
            poly: from.poly,
            pos: Vec3::new(to.x, y, to.z),
        });
    }
    // Spread out from the start over the polygons near the step.
    let mid = (from.pos + to) * 0.5;
    let reach = flat(to - from.pos).length() * 0.5 + 1e-3;
    let mut open: smallvec::SmallVec<[(PolyRef, usize); 16]> = smallvec::smallvec![(from.poly, 0)];
    let mut best = (f32::MAX, from.pos, 0);
    let mut i = 0;
    while i < open.len() {
        let r = open[i].0;
        if mesh.is_over(r, to) {
            best = (0.0, to, i);
            break;
        }
        mesh.walls(r, |a, b| {
            let c = on_segment(to, a, b);
            let d = flat(c - to).length_squared();
            if d < best.0 {
                best = (d, c, i);
            }
        });
        mesh.neighbours(r, |g| {
            let near = flat(on_segment(mid, g.left, g.right) - mid).length_squared();
            if near <= reach * reach && open.len() < MOVE_POLYS && !open.iter().any(|o| o.0 == g.to)
            {
                open.push((g.to, i));
            }
        });
        i += 1;
    }
    let (_, pos, mut k) = best;
    let poly = open[k].0;
    let first = visited.len();
    while k != 0 {
        visited.push(open[k].0);
        k = open[k].1;
    }
    visited.push(from.poly);
    visited[first..].reverse();
    let y = mesh.height(poly, pos)?;
    Some(NavPoint {
        poly,
        pos: Vec3::new(pos.x, y, pos.z),
    })
}
