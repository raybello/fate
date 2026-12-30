//! LOD chains: one primitive's coarser index lists, for drawing it far
//! away (FATE-127 part 3).
//!
//! [`crate::simplify`] keeps every UV seam and reuses only the input
//! vertices, which is right for a mesh seen up close but stops early on
//! models cut into many UV charts: most of their vertices sit on seams. A
//! far mesh may give more, so this simplifier:
//!
//! - classes vertices by **position** only: a seam does not hold a vertex,
//!   an open border still does (it slides along the border);
//! - costs a collapse by geometry (the same area-weighted plane quadrics),
//!   not by how far the attributes change: the target vertex brings its own
//!   normal and UV, which are exact where it is;
//! - lets a chart that the target is not part of keep its own corner's
//!   attributes at the target's position. The texture slides by the
//!   distance moved, and that slide is costed;
//! - lets a corner keep its normal too when the target's points elsewhere,
//!   so a box's flat side stays flat when its bevel collapses.
//!
//! A corner that mixes input vertices is an **extra vertex**: three input
//! vertex numbers, for its position, UVs and normal.
//!
//! The quadrics order the collapses, but they are averages: they would let
//! a crane's cable collapse from end to end, as only its tiny end caps
//! object. So each position also keeps the original points merged into it,
//! and a collapse that would leave one of them farther than the level's
//! error from the triangles round the target is refused. So is one that
//! would show another part of the texture there, or light a triangle large
//! enough to see differently.
//!
//! One run makes the whole chain, coarser level after coarser level, so
//! the quadrics always measure against the full mesh, and every level
//! indexes the same vertices: the input's, then the extras. A LOD costs an
//! index list, not another vertex buffer.
//!
//! [`deviation`] measures what a level really gives up: the largest
//! distance from a vertex of the full mesh to the level's surface.

use std::collections::{BTreeMap, HashMap};

use glam::{DVec2, DVec3};

use crate::simplify::{BORDER_WEIGHT, Quadric};

/// Where one level stops: whichever comes first.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct LodTarget {
    /// At this many triangles or fewer.
    pub triangles: usize,
    /// Never with a vertex of the full mesh farther than this from the
    /// level's surface, in the units of the positions.
    pub error: f32,
}

/// One coarser level.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodLevel {
    /// Triangles over the input vertices followed by [`LodChain::extra`].
    pub indices: Vec<u32>,
}

/// A primitive's chain, finest level first (the input itself is not in it).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LodChain {
    /// Extra vertices, numbered on from the input's: `[p, t, n]` has input
    /// vertex `p`'s position, `t`'s UVs and `n`'s normal.
    pub extra: Vec<[u32; 3]>,
    /// The levels, one per target.
    pub levels: Vec<LodLevel>,
}

/// Weight of a texture slide against the same distance off the surface: a
/// texel in a slightly wrong place shows less than a moved silhouette.
const SLIDE_WEIGHT: f64 = 0.1;
/// How far the texture may slide at a vertex, against the level's error.
const SLIDE_LIMIT: f64 = 2.0;
/// Share of an edge's squared length added to its sort key, so flat areas
/// (every cost 0) collapse their short edges first and stay evenly meshed.
const LENGTH_TIE: f64 = 1e-4;

/// Least cosine between the normal shown and the one that was there, about
/// 18 degrees.
const SHADE_LIMIT: f64 = 0.95;

/// A triangle corner: the position it is at, then the input vertices whose
/// UV and whose normal it carries.
type Corner = (u32, u32, u32);
/// A collapse from the first vertex to the second, and what each corner turns into.
type Move = (u32, u32, Vec<(Carried, Carried)>);

/// What a corner carries: its UV's and its normal's input vertex.
type Carried = (u32, u32);

/// The chain of `indices` for `targets` (finest first).
///
/// `uvs` and `normals` have one entry per position, or none. UVs keep the
/// texture where it was: at every original vertex, and in the middle of every
/// triangle large enough to see, it may slide by at most [`SLIDE_LIMIT`]
/// times the level's error. Normals keep the shading in the middle of those
/// triangles within [`SHADE_LIMIT`].
pub fn simplify_chain(
    indices: &[u32],
    positions: &[[f32; 3]],
    uvs: &[[f32; 2]],
    normals: &[[f32; 3]],
    targets: &[LodTarget],
) -> LodChain {
    crate::triangles(indices);
    let n = positions.len();
    let pos: Vec<DVec3> = positions
        .iter()
        .map(|q| DVec3::new(f64::from(q[0]), f64::from(q[1]), f64::from(q[2])))
        .collect();
    // Input vertices at one position share its first vertex as their id.
    let mut first: BTreeMap<Vec<u32>, u32> = BTreeMap::new();
    let pid: Vec<u32> = (0..n)
        .map(|v| {
            *first
                .entry(crate::remap::float_key(&positions[v]))
                .or_insert(v as u32)
        })
        .collect();
    let mut tris: Vec<[Corner; 3]> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| t.map(|v| (pid[v as usize], v, v)))
        .filter(|t| t[0].0 != t[1].0 && t[1].0 != t[2].0 && t[0].0 != t[2].0)
        .collect();

    let look = Look::new(indices, &pos, uvs, normals, &pid);
    let mut quad = vec![Quadric::default(); n];
    let open = open_edges(&tris);
    for t in &tris {
        let [a, b, c] = t.map(|x| pos[x.0 as usize]);
        let x = (b - a).cross(c - a);
        let nrm = x.normalize_or_zero();
        let q = Quadric::plane(nrm, a, x.length() * 0.5);
        for v in t {
            quad[v.0 as usize].add(&q);
        }
        for k in 0..3 {
            let (u, v) = (t[k].0, t[(k + 1) % 3].0);
            if open.binary_search(&(u.min(v), u.max(v))).is_ok() {
                let e = pos[v as usize] - pos[u as usize];
                let side = e.cross(nrm).normalize_or_zero();
                let q = Quadric::plane(side, pos[u as usize], e.length_squared() * BORDER_WEIGHT);
                quad[u as usize].add(&q);
                quad[v as usize].add(&q);
            }
        }
    }

    let mut out = LodChain::default();
    let mut extra: BTreeMap<[u32; 3], u32> = BTreeMap::new();
    // The original points merged into each position: itself, and the middle
    // of each triangle it is the first corner of.
    let mut merged: Vec<Vec<u32>> = (0..n as u32).map(|v| vec![v]).collect();
    for (k, m) in look.middles.iter().enumerate() {
        merged[m.at as usize].push((n + k) as u32);
    }
    for t in targets {
        let error = f64::from(t.error);
        let mut refused = Refused::new(n);
        while tris.len() > t.triangles
            && pass(
                &mut tris,
                &pos,
                &look,
                &mut quad,
                &mut merged,
                &mut refused,
                t.triangles,
                error,
            )
        {}
        let mut indices = Vec::with_capacity(tris.len() * 3);
        for t in &tris {
            for &(p, uv, nrm) in t {
                indices.push(if pid[uv as usize] == p && uv == nrm {
                    uv
                } else {
                    *extra.entry([p, uv, nrm]).or_insert_with(|| {
                        out.extra.push([p, uv, nrm]);
                        (n + out.extra.len() - 1) as u32
                    })
                });
            }
        }
        out.levels.push(LodLevel { indices });
    }
    out
}

/// How the input looks: its texture mapping and shading.
struct Look {
    pos: Vec<DVec3>,
    /// Per input vertex; empty without UVs.
    uv: Vec<DVec2>,
    /// Per input vertex; empty without normals.
    normal: Vec<DVec3>,
    /// UV units per metre round each input vertex.
    density: Vec<f64>,
    /// The input vertices at each position.
    at: Vec<Vec<u32>>,
    /// The input's triangles.
    middles: Vec<Middle>,
}

/// The middle of an input triangle.
struct Middle {
    /// The position of its first corner.
    at: u32,
    pos: DVec3,
    uv: DVec2,
    normal: DVec3,
    /// UV units per metre.
    density: f64,
    /// The triangle's height over its longest edge: one thinner than twice
    /// the error does not show.
    height: f64,
}

impl Look {
    fn new(
        indices: &[u32],
        pos: &[DVec3],
        uvs: &[[f32; 2]],
        normals: &[[f32; 3]],
        pid: &[u32],
    ) -> Self {
        let uv: Vec<DVec2> = uvs
            .iter()
            .map(|t| DVec2::new(f64::from(t[0]), f64::from(t[1])))
            .collect();
        let normal: Vec<DVec3> = normals
            .iter()
            .map(|q| DVec3::new(f64::from(q[0]), f64::from(q[1]), f64::from(q[2])))
            .collect();
        let ratio = |flat: f64, world: f64| {
            if world > 0.0 {
                (flat / world).sqrt()
            } else {
                0.0
            }
        };
        let mut area = vec![(0.0f64, 0.0f64); pos.len()];
        let mut middles = Vec::new();
        for t in indices.as_chunks::<3>().0 {
            let v = t.map(|v| v as usize);
            let [a, b, c] = v;
            let (ab, bc, ca) = (pos[b] - pos[a], pos[c] - pos[b], pos[a] - pos[c]);
            let world = ab.cross(ca).length();
            let mut m = Middle {
                at: pid[a],
                pos: (pos[a] + pos[b] + pos[c]) / 3.0,
                uv: DVec2::ZERO,
                normal: DVec3::ZERO,
                density: 0.0,
                height: world / ab.length().max(bc.length()).max(ca.length()).max(1e-12),
            };
            if !uv.is_empty() {
                let flat = (uv[b] - uv[a]).perp_dot(uv[c] - uv[a]).abs();
                for v in v {
                    area[v].0 += flat;
                    area[v].1 += world;
                }
                m.uv = (uv[a] + uv[b] + uv[c]) / 3.0;
                m.density = ratio(flat, world);
            }
            if !normal.is_empty() {
                m.normal = (normal[a] + normal[b] + normal[c]).normalize_or_zero();
            }
            middles.push(m);
        }
        let mut at = vec![Vec::new(); pos.len()];
        for (v, p) in pid.iter().enumerate() {
            at[*p as usize].push(v as u32);
        }
        Self {
            pos: pos.to_vec(),
            density: area.iter().map(|(f, w)| ratio(*f, *w)).collect(),
            uv,
            normal,
            at,
            middles,
        }
    }

    /// Whether some triangle of `near` still shows point `id` (an input
    /// position, or past them a triangle's middle) as it was, within
    /// `error`.
    fn holds<'a>(
        &self,
        id: u32,
        mut near: impl Iterator<Item = &'a [Corner; 3]>,
        error: f64,
    ) -> bool {
        let middle = (id as usize)
            .checked_sub(self.pos.len())
            .map(|k| &self.middles[k]);
        if middle.is_some_and(|m| m.height < 2.0 * error) {
            return true;
        }
        let x = middle.map_or_else(|| self.pos[id as usize], |m| m.pos);
        let slide = SLIDE_LIMIT * error;
        near.any(|t| {
            let q = t.map(|c| self.pos[c.0 as usize]);
            let w = closest(x, &q);
            let on = q[0] * w[0] + q[1] * w[1] + q[2] * w[2];
            if x.distance_squared(on) > error * error {
                return false;
            }
            let same_uv = self.uv.is_empty() || {
                let shown: DVec2 = (0..3).map(|k| self.uv[t[k].1 as usize] * w[k]).sum();
                let is = |uv: DVec2, density: f64| shown.distance(uv) <= slide * density + 1e-9;
                match middle {
                    Some(m) => is(m.uv, m.density),
                    // One chart is enough at a seam.
                    None => self.at[id as usize]
                        .iter()
                        .any(|&v| is(self.uv[v as usize], self.density[v as usize])),
                }
            };
            same_uv
                && middle.is_none_or(|m| {
                    m.normal == DVec3::ZERO || {
                        let n: DVec3 = (0..3).map(|k| self.normal[t[k].2 as usize] * w[k]).sum();
                        n.normalize_or_zero().dot(m.normal) >= SHADE_LIMIT
                    }
                })
        })
    }

    /// What a corner carrying `own` carries once moved to a corner carrying
    /// `to` in the same chart: that UV, and that normal unless it points
    /// elsewhere, as across a bevel.
    fn moved(&self, own: Carried, to: Carried) -> Carried {
        let n = |v: u32| self.normal.get(v as usize).copied();
        match (n(own.1), n(to.1)) {
            (Some(a), Some(b)) if a.dot(b) < SHADE_LIMIT => (to.0, own.1),
            _ => to,
        }
    }
}

/// Collapses a pass refused, so the next does not test them again: each
/// stands until the triangles round one of its two ends change.
struct Refused {
    /// How often the triangles round each position changed.
    changes: Vec<u32>,
    /// The two ends' counts when it was refused.
    seen: HashMap<(u32, u32), (u32, u32)>,
}

impl Refused {
    fn new(n: usize) -> Self {
        Self {
            changes: vec![0; n],
            seen: HashMap::new(),
        }
    }

    fn now(&self, u: u32, v: u32) -> (u32, u32) {
        (self.changes[u as usize], self.changes[v as usize])
    }

    fn holds(&self, u: u32, v: u32) -> bool {
        self.seen.get(&(u, v)) == Some(&self.now(u, v))
    }

    fn add(&mut self, u: u32, v: u32) {
        self.seen.insert((u, v), self.now(u, v));
    }
}

/// Position edges with one triangle, sorted.
fn open_edges(tris: &[[Corner; 3]]) -> Vec<(u32, u32)> {
    let mut all = edges(tris);
    all.sort_unstable();
    let mut open = Vec::new();
    for run in all.chunk_by(|a, b| a == b) {
        if run.len() == 1 {
            open.push(run[0]);
        }
    }
    open
}

/// Every triangle's position edges, smaller id first.
fn edges(tris: &[[Corner; 3]]) -> Vec<(u32, u32)> {
    tris.iter()
        .flat_map(|t| (0..3).map(move |k| (t[k].0, t[(k + 1) % 3].0)))
        .map(|(a, b)| (a.min(b), a.max(b)))
        .collect()
}

/// One pass of independent collapses, cheapest first. False when nothing
/// could collapse within `error`.
#[allow(clippy::too_many_arguments)]
fn pass(
    tris: &mut Vec<[Corner; 3]>,
    pos: &[DVec3],
    look: &Look,
    quad: &mut [Quadric],
    merged: &mut [Vec<u32>],
    refused: &mut Refused,
    target: usize,
    error: f64,
) -> bool {
    let n = pos.len();
    let limit = error * error;
    // Triangles round each position, as one flat list.
    let mut start = vec![0u32; n + 1];
    for c in tris.iter().flatten() {
        start[c.0 as usize + 1] += 1;
    }
    for i in 0..n {
        start[i + 1] += start[i];
    }
    let mut at = start.clone();
    let mut round = vec![0u32; tris.len() * 3];
    for (ti, t) in tris.iter().enumerate() {
        for c in t {
            round[at[c.0 as usize] as usize] = ti as u32;
            at[c.0 as usize] += 1;
        }
    }
    let of = |v: u32| &round[start[v as usize] as usize..start[v as usize + 1] as usize];
    let open = open_edges(tris);
    let mut border = vec![false; n];
    for &(a, b) in &open {
        border[a as usize] = true;
        border[b as usize] = true;
    }
    // What each of u's corners carries at v.
    let corners = |u: u32, v: u32| -> Vec<(Carried, Carried)> {
        let mut map: Vec<(Carried, Option<Carried>)> = Vec::new();
        for &ti in of(u) {
            let t = &tris[ti as usize];
            let own = t.iter().find(|c| c.0 == u).expect("round u");
            let own = (own.1, own.2);
            let i = map.iter().position(|m| m.0 == own).unwrap_or_else(|| {
                map.push((own, None));
                map.len() - 1
            });
            if let Some(b) = t.iter().find(|c| c.0 == v) {
                let to = look.moved(own, (b.1, b.2));
                // The smallest, so the triangle order does not matter.
                map[i].1 = Some(map[i].1.map_or(to, |x| x.min(to)));
            }
        }
        map.into_iter().map(|(a, b)| (a, b.unwrap_or(a))).collect()
    };
    let cost = |quad: &[Quadric], u: u32, v: u32| -> Option<f64> {
        if refused.holds(u, v) {
            return None;
        }
        if border[u as usize] && open.binary_search(&(u.min(v), u.max(v))).is_err() {
            return None;
        }
        let to = pos[v as usize];
        let slide = corners(u, v)
            .iter()
            .filter(|m| m.0.0 == m.1.0)
            .map(|m| pos[m.0.0 as usize].distance_squared(to))
            .fold(0.0, f64::max);
        Some(quad[u as usize].error(to) + SLIDE_WEIGHT * slide)
    };
    let mut all = edges(tris);
    all.sort_unstable();
    all.dedup();
    let mut cands: Vec<(f64, f64, u32, u32)> = Vec::new();
    for (a, b) in all {
        let (ab, ba) = (cost(quad, a, b), cost(quad, b, a));
        let (c, u, v) = match (ab, ba) {
            (Some(x), Some(y)) if y < x => (y, b, a),
            (Some(x), _) => (x, a, b),
            (None, Some(y)) => (y, b, a),
            (None, None) => continue,
        };
        // The mean distance is over the limit only if some point's is.
        if c <= limit {
            let l = pos[a as usize].distance_squared(pos[b as usize]);
            cands.push((c + LENGTH_TIE * l, c, u, v));
        }
    }
    cands.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.2, x.3).cmp(&(y.2, y.3))));

    // The cheap third only: a dear collapse waits for a later pass, when the
    // cheap ones this pass locks out have had their turn.
    let goal = ((tris.len() - target) / 2).min(cands.len() / 3);
    let mut dear = cands.get(goal).map_or(0.0, |c| c.0 * 1.5);

    let mut locked = vec![false; n];
    let mut moves: Vec<Move> = Vec::new();
    let mut removed = 0usize;
    for (key, _, u, v) in cands {
        if tris.len() - removed <= target || (key > dear && !moves.is_empty()) {
            break;
        }
        if locked[u as usize] || locked[v as usize] {
            continue;
        }
        let mut gone = 0;
        let flips = of(u).iter().any(|&ti| {
            let t = &tris[ti as usize];
            if t.iter().any(|x| x.0 == v) {
                gone += 1;
                return false;
            }
            let p = t.map(|x| pos[x.0 as usize]);
            let q = t.map(|x| pos[if x.0 == u { v } else { x.0 } as usize]);
            let was = (p[1] - p[0]).cross(p[2] - p[0]);
            let now = (q[1] - q[0]).cross(q[2] - q[0]);
            // Within about 75 degrees of where it faced; a sliver with no
            // area faces nowhere.
            let sliver = (p[1] - p[0]).length_squared() * 1e-9;
            was.length() > sliver && was.dot(now) <= 0.25 * was.length() * now.length()
        });
        if flips {
            refused.add(u, v);
            continue;
        }
        // The triangles round w once u is at v.
        let map = corners(u, v);
        let after = |w: u32| {
            of(w).iter().filter_map(|&ti| {
                let q = tris[ti as usize].map(|x| {
                    if x.0 == u {
                        let to = map.iter().find(|m| m.0 == (x.1, x.2)).expect("mapped").1;
                        (v, to.0, to.1)
                    } else {
                        x
                    }
                });
                (q[0].0 != q[1].0 && q[1].0 != q[2].0 && q[0].0 != q[2].0).then_some(q)
            })
        };
        let fan: Vec<[Corner; 3]> = after(u).chain(after(v)).collect();
        // The points of u, of v and of every vertex next to u: the
        // triangles between them move or go.
        let mut round_u: Vec<u32> = of(u)
            .iter()
            .flat_map(|&ti| tris[ti as usize].map(|x| x.0))
            .collect();
        round_u.sort_unstable();
        round_u.dedup();
        // Another collapse this pass already changed one of them.
        if round_u.iter().any(|&w| locked[w as usize]) {
            continue;
        }
        let near = |w: u32| {
            let own: Vec<[Corner; 3]> = after(w).collect();
            merged[w as usize].iter().all(|&id| {
                if fan.is_empty() && own.is_empty() {
                    // A piece that vanishes may be as large as the error.
                    return match pos.get(id as usize) {
                        Some(x) => x.distance_squared(pos[v as usize]) <= limit,
                        None => true,
                    };
                }
                look.holds(id, own.iter().chain(&fan), error)
            })
        };
        if !round_u.iter().all(|&w| near(w)) {
            refused.add(u, v);
            continue;
        }
        if moves.is_empty() {
            // Everything cheaper was refused, and will be again.
            dear = dear.max(key * 1.5);
        }
        moves.push((u, v, map.clone()));
        // u's points move to v, and those of a vertex left with no triangle.
        let left: Vec<u32> = round_u
            .into_iter()
            .filter(|&w| w == u || (w != v && after(w).next().is_none()))
            .collect();
        for w in left {
            let from = std::mem::take(&mut merged[w as usize]);
            merged[v as usize].extend(from);
        }
        removed += gone;
        let q = quad[u as usize];
        quad[v as usize].add(&q);
        for &ti in of(u).iter().chain(of(v)) {
            for x in &tris[ti as usize] {
                locked[x.0 as usize] = true;
                refused.changes[x.0 as usize] += 1;
            }
        }
    }
    if moves.is_empty() {
        return false;
    }
    let mut to: Vec<Option<usize>> = vec![None; n];
    for (i, m) in moves.iter().enumerate() {
        to[m.0 as usize] = Some(i);
    }
    for t in tris.iter_mut() {
        for c in t.iter_mut() {
            if let Some(i) = to[c.0 as usize] {
                let (_, v, map) = &moves[i];
                let to = map.iter().find(|m| m.0 == (c.1, c.2)).expect("mapped").1;
                *c = (*v, to.0, to.1);
            }
        }
    }
    tris.retain(|t| t[0].0 != t[1].0 && t[1].0 != t[2].0 && t[0].0 != t[2].0);
    true
}

/// The largest distance from a vertex `from` uses to the surface of `to`,
/// testing at most `samples` vertices, evenly picked. Both index `positions`.
/// Infinite when `to` is empty.
pub fn deviation(from: &[u32], to: &[u32], positions: &[[f32; 3]], samples: usize) -> f32 {
    let p = |v: u32| {
        let q = positions[v as usize];
        DVec3::new(f64::from(q[0]), f64::from(q[1]), f64::from(q[2]))
    };
    let mut used: Vec<u32> = from.to_vec();
    used.sort_unstable();
    used.dedup();
    // Each triangle with its bounding sphere, to skip most of them.
    let tris: Vec<([DVec3; 3], DVec3, f64)> = to
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| {
            let q = t.map(p);
            let c = (q[0] + q[1] + q[2]) / 3.0;
            let r = q.iter().map(|x| x.distance(c)).fold(0.0, f64::max);
            (q, c, r)
        })
        .collect();
    let step = used.len().div_ceil(samples.max(1)).max(1);
    let mut worst = 0.0f64;
    for v in used.iter().step_by(step) {
        let x = p(*v);
        let mut best = f64::INFINITY;
        for (t, c, r) in &tris {
            if x.distance(*c) - r < best {
                let w = closest(x, t);
                best = best.min(x.distance(t[0] * w[0] + t[1] * w[1] + t[2] * w[2]));
            }
            // Already nearer than the worst: this vertex cannot raise it.
            if best <= worst {
                break;
            }
        }
        worst = worst.max(best);
    }
    worst as f32
}

/// The weights of the point of triangle `t` closest to `p` (Ericson, Real-Time Collision
/// Detection, 5.1.5).
fn closest(p: DVec3, t: &[DVec3; 3]) -> [f64; 3] {
    let [a, b, c] = *t;
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return [1.0, 0.0, 0.0];
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return [0.0, 1.0, 0.0];
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        let s = d1 / (d1 - d3);
        return [1.0 - s, s, 0.0];
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return [0.0, 0.0, 1.0];
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        let s = d2 / (d2 - d6);
        return [1.0 - s, 0.0, s];
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && d4 - d3 >= 0.0 && d5 - d6 >= 0.0 {
        let s = (d4 - d3) / ((d4 - d3) + (d5 - d6));
        return [0.0, 1.0 - s, s];
    }
    let s = 1.0 / (va + vb + vc);
    [va * s, vb * s, vc * s]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testmesh::{grid, sphere};

    fn target(triangles: usize, error: f32) -> LodTarget {
        LodTarget { triangles, error }
    }

    #[test]
    fn a_chain_gets_coarser_and_says_how_far_it_strays() {
        let (p, i) = sphere(24, 32);
        let full = i.len() / 3;
        let c = simplify_chain(
            &i,
            &p,
            &[],
            &[],
            &[
                target(full / 2, 1.0),
                target(full / 4, 1.0),
                target(full / 10, 1.0),
            ],
        );
        assert!(c.extra.is_empty(), "no seams, no extra vertices");
        let mut last = 0.0;
        for (l, share) in c.levels.iter().zip([2, 4, 10]) {
            assert!(l.indices.len() / 3 <= full / share);
            assert!(l.indices.len() / 3 > full / share / 2, "no overshoot");
            let d = deviation(&i, &l.indices, &p, usize::MAX);
            assert!(d > last && d < 0.2, "{d} after {last}");
            last = d;
        }
        assert_eq!(
            c,
            simplify_chain(
                &i,
                &p,
                &[],
                &[],
                &[
                    target(full / 2, 1.0),
                    target(full / 4, 1.0),
                    target(full / 10, 1.0)
                ]
            ),
            "deterministic"
        );
    }

    #[test]
    fn the_error_limit_holds_and_a_flat_grid_keeps_its_outline() {
        let (p, i) = sphere(24, 32);
        let c = simplify_chain(&i, &p, &[], &[], &[target(0, 0.0)]);
        assert_eq!(
            c.levels[0].indices.len(),
            i.len(),
            "curved, no error allowed"
        );
        let (p, i) = grid(16);
        let c = simplify_chain(&i, &p, &[], &[], &[target(0, 0.01)]);
        let l = &c.levels[0].indices;
        assert!(l.len() < i.len() / 10, "{}", l.len() / 3);
        assert!(deviation(&i, l, &p, usize::MAX) < 1e-6, "the same square");
    }

    /// Each half of a grid is its own UV chart: the middle column's
    /// vertices are split.
    #[test]
    fn a_seam_does_not_stop_it_and_no_triangle_mixes_charts() {
        let n = 16u32;
        let (mut p, mut i) = grid(n);
        let base = p.len() as u32;
        let mut copy = BTreeMap::new();
        for v in 0..base {
            if p[v as usize][0] as u32 == n / 2 {
                copy.insert(v, p.len() as u32);
                p.push(p[v as usize]);
            }
        }
        let mut right = vec![false; p.len()];
        for t in i.as_chunks_mut::<3>().0 {
            let mean = t.iter().map(|v| p[*v as usize][0]).sum::<f32>() / 3.0;
            if mean > (n / 2) as f32 {
                for v in t.iter_mut() {
                    *v = copy.get(v).copied().unwrap_or(*v);
                    right[*v as usize] = true;
                }
            }
        }
        // Bend it, so vertices leave the seam only at a cost.
        for q in &mut p {
            q[1] = 0.02 * (q[0] - 8.0).powi(2);
        }
        let c = simplify_chain(&i, &p, &[], &[], &[target(i.len() / 3 / 8, 0.5)]);
        let l = &c.levels[0].indices;
        assert!(l.len() <= i.len() / 8, "{}", l.len() / 3);
        for t in l.as_chunks::<3>().0 {
            let side = t.map(|v| {
                let a = if (v as usize) < p.len() {
                    v
                } else {
                    c.extra[v as usize - p.len()][1]
                };
                right[a as usize]
            });
            assert!(side[0] == side[1] && side[1] == side[2], "{t:?}");
        }
    }

    /// A flat grid whose texture is stretched in the middle: with its UVs
    /// the vertices that hold the stretch stay.
    #[test]
    fn a_texture_that_does_not_run_straight_is_kept() {
        let (p, i) = grid(16);
        let warp = |x: f32| if x < 8.0 { x } else { 8.0 + (x - 8.0) * 3.0 };
        let straight: Vec<[f32; 2]> = p.iter().map(|q| [q[0], q[2]]).collect();
        let bent: Vec<[f32; 2]> = p.iter().map(|q| [warp(q[0]), q[2]]).collect();
        let count = |uv: &[[f32; 2]]| {
            simplify_chain(&i, &p, uv, &[], &[target(0, 0.05)]).levels[0]
                .indices
                .len()
                / 3
        };
        assert_eq!(count(&straight), count(&[]), "no slide, no cost");
        let kept = simplify_chain(&i, &p, &bent, &[], &[target(0, 0.05)]);
        let l = &kept.levels[0].indices;
        assert!(l.len() / 3 > count(&[]) && l.len() < i.len() / 2);
        // The fold's ends are still there.
        for z in [0.0, 16.0] {
            assert!(l.iter().any(|v| p[*v as usize] == [8.0, 0.0, z]), "{z}");
        }
    }

    /// A box with a narrow bevel: once the bevel is gone, each side is still
    /// lit as the flat side it was.
    #[test]
    fn a_flat_side_keeps_its_normal() {
        // A strip folded 90 degrees over a small bevel at x = 0.
        let col = [(-1.0, 0.0), (-0.01, 0.0), (0.0, -0.01), (0.0, -1.0)];
        let up = [0.0, 1.0, 0.0];
        let side = [1.0, 0.0, 0.0];
        let (mut p, mut nrm, mut i) = (Vec::new(), Vec::new(), Vec::new());
        for z in 0..5u32 {
            for (k, (x, y)) in col.iter().enumerate() {
                p.push([*x, *y, z as f32]);
                nrm.push(if k < 2 { up } else { side });
            }
        }
        for z in 0..4u32 {
            for k in 0..3u32 {
                let (a, b) = (z * 4 + k, z * 4 + k + 1);
                i.extend([a, a + 4, b, b, a + 4, b + 4]);
            }
        }
        let c = simplify_chain(&i, &p, &[], &nrm, &[target(0, 0.05)]);
        let l = &c.levels[0].indices;
        assert!(l.len() / 3 <= 6, "the bevel is gone: {}", l.len() / 3);
        for t in l.as_chunks::<3>().0 {
            let of = |v: u32| match (v as usize).checked_sub(p.len()) {
                Some(e) => (p[c.extra[e][0] as usize], nrm[c.extra[e][2] as usize]),
                None => (p[v as usize], nrm[v as usize]),
            };
            let q = t.map(of);
            let e = |k: usize| DVec3::from(q[k].0.map(f64::from));
            let face = (e(1) - e(0)).cross(e(2) - e(0)).normalize();
            for (_, n) in q {
                assert!(
                    face.dot(DVec3::from(n.map(f64::from))) > 0.99,
                    "{face} {n:?}"
                );
            }
        }
    }

    /// A long thin bar: its quadrics alone would let one end collapse onto
    /// the other.
    #[test]
    fn a_thin_part_keeps_its_length() {
        let (gp, i) = sphere(12, 16);
        let p: Vec<[f32; 3]> = gp
            .iter()
            .map(|q| [q[0] * 5.0, q[1] * 0.02, q[2] * 0.02])
            .collect();
        let c = simplify_chain(&i, &p, &[], &[], &[target(0, 0.05)]);
        let l = &c.levels[0].indices;
        assert!(!l.is_empty() && l.len() < i.len() / 4, "{}", l.len() / 3);
        let mut all = p.clone();
        all.extend(c.extra.iter().map(|e| p[e[0] as usize]));
        assert!(deviation(&i, l, &all, usize::MAX) <= 0.05);
        // A cube smaller than the error: next to nothing is left of it.
        let p: Vec<[f32; 3]> = (0..8u32)
            .map(|v| [v & 1, v >> 1 & 1, v >> 2].map(|b| b as f32 * 0.01))
            .collect();
        let i = [
            0, 2, 1, 1, 2, 3, 4, 5, 6, 5, 7, 6, 0, 1, 4, 1, 5, 4, 2, 6, 3, 3, 6, 7, 0, 4, 2, 2, 4,
            6, 1, 3, 5, 3, 7, 5,
        ];
        let c = simplify_chain(&i, &p, &[], &[], &[target(0, 0.05)]);
        assert!(c.levels[0].indices.len() / 3 <= 4, "{:?}", c.levels[0]);
    }

    #[test]
    fn deviation_is_the_distance_to_the_surface() {
        let p = [
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            [0.25, 0.5, 0.25],
            [2.0, 0.0, 0.0],
        ];
        assert!((deviation(&[3], &[0, 1, 2], &p, 10) - 0.5).abs() < 1e-6);
        assert!((deviation(&[4, 3], &[0, 1, 2], &p, 10) - 1.0).abs() < 1e-6);
        assert_eq!(deviation(&[3], &[], &p, 10), f32::INFINITY);
    }
}
