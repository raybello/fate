//! Quadric error simplification with attribute, border and seam
//! preservation (Garland and Heckbert 1997; the vertex classes and
//! collapse rules of meshoptimizer's `simplify`).
//!
//! Each position collects the planes of its triangles (area weighted) in
//! a quadric, plus a stiff plane along each open (border) edge. An edge
//! collapse moves one position onto a neighbour's: its cost is the moving
//! position's quadric at the target (a squared distance), plus the
//! weighted squared change of each attribute (normals, UVs) the moving
//! vertices take on. Collapses go cheapest first, in passes, until the
//! index count reaches the target or the next collapse costs more than
//! the error limit. The result reuses the input vertices (no new ones),
//! so a vertex fetch remap afterwards drops the unused ones.
//!
//! Vertices are classed by their position's neighbourhood:
//!
//! | Class | Where | May move |
//! | --- | --- | --- |
//! | Manifold | inside a surface, one set of attributes | onto any neighbour |
//! | Border | on an open edge of the surface | only along the border |
//! | Seam | on an attribute seam (a UV split: two vertices share the position) | only along the seam, both sides together |
//! | Locked | corners, complex seams, or every border with `lock_border` | never |
//!
//! A collapse that would flip a triangle is skipped. Errors are relative
//! to the mesh extent (its bounding box's largest side), so 0.01 is 1 %.

use std::collections::{BTreeMap, BTreeSet};

use glam::DVec3;

/// Weight of the plane along a border edge, against the area-weighted
/// surface planes.
pub(crate) const BORDER_WEIGHT: f64 = 10.0;

/// What [`simplify`] aims for.
#[derive(Clone, Debug, PartialEq)]
pub struct SimplifyOptions {
    /// Stop at this many indices or fewer (a multiple of 3).
    pub target_index_count: usize,
    /// Never collapse past this error, relative to the mesh extent.
    pub target_error: f32,
    /// Keep every border vertex where it is (for meshes that meet others:
    /// panels, wheel faces).
    pub lock_border: bool,
    /// Weight of each attribute component, in the order of the attribute
    /// rows (`attr_stride` long). A UV change of 1 with weight 1 costs as
    /// much as moving the full mesh extent.
    pub attribute_weights: Vec<f32>,
}

/// The simplified index list and the error it reached.
#[derive(Clone, Debug, PartialEq)]
pub struct Simplified {
    /// Indices into the input vertices.
    pub indices: Vec<u32>,
    /// The largest collapse error taken, relative to the mesh extent.
    pub error: f32,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Kind {
    Manifold,
    Border,
    Seam,
    Locked,
}

/// A symmetric 4 × 4 plane quadric and its total weight.
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct Quadric {
    a2: f64,
    b2: f64,
    c2: f64,
    ab: f64,
    ac: f64,
    bc: f64,
    ad: f64,
    bd: f64,
    cd: f64,
    d2: f64,
    w: f64,
}

impl Quadric {
    pub(crate) fn plane(n: DVec3, p: DVec3, w: f64) -> Self {
        let d = -n.dot(p);
        Self {
            a2: n.x * n.x * w,
            b2: n.y * n.y * w,
            c2: n.z * n.z * w,
            ab: n.x * n.y * w,
            ac: n.x * n.z * w,
            bc: n.y * n.z * w,
            ad: n.x * d * w,
            bd: n.y * d * w,
            cd: n.z * d * w,
            d2: d * d * w,
            w,
        }
    }

    pub(crate) fn add(&mut self, o: &Self) {
        self.a2 += o.a2;
        self.b2 += o.b2;
        self.c2 += o.c2;
        self.ab += o.ab;
        self.ac += o.ac;
        self.bc += o.bc;
        self.ad += o.ad;
        self.bd += o.bd;
        self.cd += o.cd;
        self.d2 += o.d2;
        self.w += o.w;
    }

    /// The weighted mean squared distance of `p` from the planes.
    pub(crate) fn error(&self, p: DVec3) -> f64 {
        let (x, y, z) = (p.x, p.y, p.z);
        let e = self.a2 * x * x
            + self.b2 * y * y
            + self.c2 * z * z
            + 2.0 * (self.ab * x * y + self.ac * x * z + self.bc * y * z)
            + 2.0 * (self.ad * x + self.bd * y + self.cd * z)
            + self.d2;
        (e / self.w.max(1e-30)).max(0.0)
    }
}

/// `indices` simplified; `attributes` is `attr_stride` floats per vertex
/// (may be empty with a stride of 0).
pub fn simplify(
    indices: &[u32],
    positions: &[[f32; 3]],
    attributes: &[f32],
    attr_stride: usize,
    opts: &SimplifyOptions,
) -> Simplified {
    crate::triangles(indices);
    let n = positions.len();
    assert_eq!(attributes.len(), n * attr_stride, "attribute rows");
    assert_eq!(
        opts.attribute_weights.len(),
        attr_stride,
        "attribute weights"
    );
    let p = |v: usize| {
        DVec3::new(
            positions[v][0] as f64,
            positions[v][1] as f64,
            positions[v][2] as f64,
        )
    };
    // Positions shared by several vertices (attribute splits).
    let mut by_pos: BTreeMap<Vec<u32>, u32> = BTreeMap::new();
    let pid: Vec<u32> = (0..n)
        .map(|v| {
            *by_pos
                .entry(crate::remap::float_key(&positions[v]))
                .or_insert(v as u32)
        })
        .collect();
    let mut wedges: BTreeMap<u32, Vec<u32>> = BTreeMap::new();
    for &i in indices {
        let w = wedges.entry(pid[i as usize]).or_default();
        if !w.contains(&i) {
            w.push(i);
        }
    }
    for w in wedges.values_mut() {
        w.sort_unstable();
    }
    let (lo, hi) = positions.iter().fold(
        (DVec3::splat(f64::MAX), DVec3::splat(f64::MIN)),
        |(lo, hi), q| {
            let q = DVec3::new(q[0] as f64, q[1] as f64, q[2] as f64);
            (lo.min(q), hi.max(q))
        },
    );
    let extent = (hi - lo).max_element().max(1e-12);
    // Drop triangles that are degenerate in position.
    let mut tris: Vec<[u32; 3]> = indices
        .as_chunks::<3>()
        .0
        .iter()
        .map(|t| [t[0], t[1], t[2]])
        .filter(|t| {
            let (a, b, c) = (pid[t[0] as usize], pid[t[1] as usize], pid[t[2] as usize]);
            a != b && b != c && a != c
        })
        .collect();

    // Classes, from the open edges in position and in vertex space.
    let pos_edges: BTreeSet<(u32, u32)> = tris
        .iter()
        .flat_map(|t| (0..3).map(move |k| (t[k], t[(k + 1) % 3])))
        .map(|(a, b)| (pid[a as usize], pid[b as usize]))
        .collect();
    let vert_edges: BTreeSet<(u32, u32)> = tris
        .iter()
        .flat_map(|t| (0..3).map(move |k| (t[k], t[(k + 1) % 3])))
        .collect();
    let mut open_out: BTreeMap<u32, u32> = BTreeMap::new();
    let mut open_in: BTreeMap<u32, u32> = BTreeMap::new();
    for &(a, b) in &pos_edges {
        if !pos_edges.contains(&(b, a)) {
            *open_out.entry(a).or_default() += 1;
            *open_in.entry(b).or_default() += 1;
        }
    }
    let mut vopen: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    for &(a, b) in &vert_edges {
        if !vert_edges.contains(&(b, a)) {
            vopen.entry(a).or_default().0 += 1;
            vopen.entry(b).or_default().1 += 1;
        }
    }
    let kind: BTreeMap<u32, Kind> = wedges
        .iter()
        .map(|(&q, w)| {
            let (o, i) = (
                open_out.get(&q).copied().unwrap_or(0),
                open_in.get(&q).copied().unwrap_or(0),
            );
            let k = if o == 0 && i == 0 {
                if w.len() == 1 {
                    Kind::Manifold
                } else if w.len() == 2 && w.iter().all(|v| vopen.get(v).copied() == Some((1, 1))) {
                    Kind::Seam
                } else {
                    Kind::Locked
                }
            } else if opts.lock_border {
                Kind::Locked
            } else if o == 1 && i == 1 && w.len() == 1 {
                Kind::Border
            } else {
                Kind::Locked
            };
            (q, k)
        })
        .collect();

    // Quadrics.
    let mut quad: BTreeMap<u32, Quadric> = BTreeMap::new();
    for t in &tris {
        let (a, b, c) = (p(t[0] as usize), p(t[1] as usize), p(t[2] as usize));
        let x = (b - a).cross(c - a);
        let area = x.length() * 0.5;
        let nrm = x.normalize_or_zero();
        let q = Quadric::plane(nrm, a, area);
        for &v in t {
            quad.entry(pid[v as usize]).or_default().add(&q);
        }
        for k in 0..3 {
            let (u, v) = (pid[t[k] as usize], pid[t[(k + 1) % 3] as usize]);
            if !pos_edges.contains(&(v, u)) {
                let (pu, pv) = (p(t[k] as usize), p(t[(k + 1) % 3] as usize));
                let e = pv - pu;
                let side = e.cross(nrm).normalize_or_zero();
                let bq = Quadric::plane(side, pu, e.length_squared() * BORDER_WEIGHT);
                quad.entry(u).or_default().add(&bq);
                quad.entry(v).or_default().add(&bq);
            }
        }
    }

    let limit = (opts.target_error as f64 / 1.0).powi(2);
    let target = opts.target_index_count / 3;
    let mut result_error = 0.0f64;
    let attr = |v: u32| &attributes[v as usize * attr_stride..(v as usize + 1) * attr_stride];
    let attr_cost = |a: u32, b: u32| -> f64 {
        attr(a)
            .iter()
            .zip(attr(b))
            .zip(&opts.attribute_weights)
            .map(|((x, y), w)| *w as f64 * ((x - y) as f64).powi(2))
            .sum()
    };

    while tris.len() > target {
        // Current adjacency: triangles by position, vertex edges.
        let mut tri_of: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
        let mut vedge: BTreeSet<(u32, u32)> = BTreeSet::new();
        let mut vdir: BTreeSet<(u32, u32)> = BTreeSet::new();
        let mut pdir: BTreeSet<(u32, u32)> = BTreeSet::new();
        let mut pedges: BTreeSet<(u32, u32)> = BTreeSet::new();
        for (ti, t) in tris.iter().enumerate() {
            for k in 0..3 {
                tri_of.entry(pid[t[k] as usize]).or_default().push(ti);
                let (a, b) = (t[k], t[(k + 1) % 3]);
                vedge.insert((a, b));
                vedge.insert((b, a));
                vdir.insert((a, b));
                let (pa, pb) = (pid[a as usize], pid[b as usize]);
                pdir.insert((pa, pb));
                pedges.insert((pa.min(pb), pa.max(pb)));
            }
        }
        let live_wedges = |q: u32| -> Vec<u32> {
            let mut w: Vec<u32> = tri_of
                .get(&q)
                .into_iter()
                .flatten()
                .flat_map(|&ti| tris[ti])
                .filter(|v| pid[*v as usize] == q)
                .collect();
            w.sort_unstable();
            w.dedup();
            w
        };
        // Whether the edge u-v is open in position space (a border edge).
        let border_edge = |u: u32, v: u32| pdir.contains(&(u, v)) != pdir.contains(&(v, u));
        // Whether the edge u-v is a seam: open in vertex space.
        let seam_edge = |wu: &[u32], wv: &[u32]| {
            wu.iter().any(|&a| {
                wv.iter()
                    .any(|&b| vdir.contains(&(a, b)) != vdir.contains(&(b, a)))
            })
        };
        // Moving u onto v: allowed? and its wedge map and cost.
        let plan =
            |quad: &BTreeMap<u32, Quadric>, u: u32, v: u32| -> Option<(Vec<(u32, u32)>, f64)> {
                let (ku, kv) = (kind[&u], kind[&v]);
                match ku {
                    Kind::Locked => return None,
                    Kind::Manifold => {}
                    Kind::Border => {
                        if !matches!(kv, Kind::Border | Kind::Locked) || !border_edge(u, v) {
                            return None;
                        }
                    }
                    Kind::Seam => {
                        if !matches!(kv, Kind::Seam | Kind::Locked) {
                            return None;
                        }
                    }
                }
                let (wu, wv) = (live_wedges(u), live_wedges(v));
                if ku == Kind::Seam && !seam_edge(&wu, &wv) {
                    return None;
                }
                let mut map = Vec::with_capacity(wu.len());
                let mut cost = quad[&u].error(p(v as usize)) / (extent * extent);
                for &a in &wu {
                    let b = wv.iter().copied().find(|&b| vedge.contains(&(a, b)))?;
                    cost += attr_cost(a, b);
                    map.push((a, b));
                }
                // Every target wedge is used once (a seam keeps its two sides).
                let mut targets: Vec<u32> = map.iter().map(|m| m.1).collect();
                targets.sort_unstable();
                targets.dedup();
                if targets.len() != map.len() {
                    return None;
                }
                Some((map, cost))
            };
        let mut cands: Vec<(f64, u32, u32)> = Vec::new();
        for &(a, b) in &pedges {
            let ab = plan(&quad, a, b).map(|x| x.1);
            let ba = plan(&quad, b, a).map(|x| x.1);
            match (ab, ba) {
                (Some(x), Some(y)) if y < x => cands.push((y, b, a)),
                (Some(x), _) => cands.push((x, a, b)),
                (None, Some(y)) => cands.push((y, b, a)),
                (None, None) => {}
            }
        }
        cands.sort_by(|x, y| x.0.total_cmp(&y.0).then((x.1, x.2).cmp(&(y.1, y.2))));
        let mut locked: BTreeSet<u32> = BTreeSet::new();
        let mut collapse: BTreeMap<u32, u32> = BTreeMap::new();
        let mut removed = 0usize;
        for (cost, u, v) in cands {
            if cost > limit || tris.len() - removed <= target {
                break;
            }
            if locked.contains(&u) || locked.contains(&v) {
                continue;
            }
            // No triangle round u may flip when u moves to v.
            let pv = p(v as usize);
            let mut gone = 0usize;
            let mut flips = false;
            for &ti in &tri_of[&u] {
                let t = tris[ti];
                let has_v = t.iter().any(|x| pid[*x as usize] == v);
                if has_v {
                    gone += 1;
                    continue;
                }
                let q: Vec<DVec3> = t
                    .iter()
                    .map(|x| {
                        if pid[*x as usize] == u {
                            pv
                        } else {
                            p(*x as usize)
                        }
                    })
                    .collect();
                let before = (p(t[1] as usize) - p(t[0] as usize))
                    .cross(p(t[2] as usize) - p(t[0] as usize));
                let after = (q[1] - q[0]).cross(q[2] - q[0]);
                if before.dot(after) <= 0.0 {
                    flips = true;
                    break;
                }
            }
            if flips {
                continue;
            }
            let (map, _) = plan(&quad, u, v).expect("planned above");
            for (a, b) in map {
                collapse.insert(a, b);
            }
            let qu = quad[&u];
            quad.get_mut(&v).expect("a quadric").add(&qu);
            result_error = result_error.max(cost);
            removed += gone;
            // Lock the collapse and every position round u for this pass.
            locked.insert(u);
            locked.insert(v);
            for &ti in &tri_of[&u] {
                for x in tris[ti] {
                    locked.insert(pid[x as usize]);
                }
            }
        }
        if collapse.is_empty() {
            break;
        }
        tris = tris
            .iter()
            .map(|t| t.map(|x| collapse.get(&x).copied().unwrap_or(x)))
            .filter(|t| {
                let (a, b, c) = (pid[t[0] as usize], pid[t[1] as usize], pid[t[2] as usize]);
                a != b && b != c && a != c
            })
            .collect();
    }
    Simplified {
        indices: tris.into_iter().flatten().collect(),
        error: result_error.sqrt() as f32,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testmesh::{grid, sphere};

    fn area(idx: &[u32], p: &[[f32; 3]]) -> f64 {
        idx.as_chunks::<3>()
            .0
            .iter()
            .map(|t| {
                let v = |i: u32| {
                    DVec3::new(
                        p[i as usize][0] as f64,
                        p[i as usize][1] as f64,
                        p[i as usize][2] as f64,
                    )
                };
                (v(t[1]) - v(t[0])).cross(v(t[2]) - v(t[0])).length() * 0.5
            })
            .sum()
    }

    fn opts(target: usize, err: f32) -> SimplifyOptions {
        SimplifyOptions {
            target_index_count: target,
            target_error: err,
            lock_border: false,
            attribute_weights: Vec::new(),
        }
    }

    #[test]
    fn a_flat_grid_collapses_without_error_and_keeps_its_outline() {
        let (p, i) = grid(16);
        let s = simplify(&i, &p, &[], 0, &opts(0, 1e-3));
        assert!(
            s.indices.len() * 10 < i.len(),
            "{} of {}",
            s.indices.len(),
            i.len()
        );
        assert!(s.error < 1e-4, "{}", s.error);
        assert!(
            (area(&s.indices, &p) - 256.0).abs() < 1e-6,
            "the square is still covered"
        );
        for c in [0u32, 16, 16 * 17, 16 * 17 + 16] {
            assert!(s.indices.contains(&c), "corner {c} kept");
        }
    }

    #[test]
    fn locked_borders_stay() {
        let (p, i) = grid(10);
        let mut o = opts(0, 1e-3);
        o.lock_border = true;
        let s = simplify(&i, &p, &[], 0, &o);
        assert!(s.indices.len() < i.len());
        for (v, q) in p.iter().enumerate() {
            let edge = q[0] == 0.0 || q[0] == 10.0 || q[2] == 0.0 || q[2] == 10.0;
            if edge {
                assert!(s.indices.contains(&(v as u32)), "border vertex {v} kept");
            }
        }
    }

    #[test]
    fn a_sphere_reaches_its_target_with_a_small_error() {
        let (p, i) = sphere(24, 32);
        let target = i.len() / 4 / 3 * 3;
        let s = simplify(&i, &p, &[], 0, &opts(target, 0.2));
        assert!(s.indices.len() <= target, "{} > {target}", s.indices.len());
        assert!(
            s.indices.len() > target / 2,
            "no wild overshoot: {}",
            s.indices.len()
        );
        assert!(s.error < 0.05, "{}", s.error);
        // Every remaining vertex is still on the sphere.
        for &v in &s.indices {
            let q = p[v as usize];
            let r = (q[0] * q[0] + q[1] * q[1] + q[2] * q[2]).sqrt();
            assert!((r - 1.0).abs() < 1e-5);
        }
        assert_eq!(
            s,
            simplify(&i, &p, &[], 0, &opts(target, 0.2)),
            "deterministic"
        );
    }

    #[test]
    fn a_zero_error_limit_leaves_a_curved_surface_alone() {
        let (p, i) = sphere(8, 12);
        let s = simplify(&i, &p, &[], 0, &opts(0, 0.0));
        assert_eq!(s.indices.len(), i.len());
    }

    /// A grid whose middle column is a UV seam: the left half's vertices
    /// carry u in 0..0.4 and the right half's u in 0.6..1, with the middle
    /// column split into a vertex for each side.
    fn seamed(n: u32) -> (Vec<[f32; 3]>, Vec<f32>, Vec<u32>, Vec<bool>) {
        let (gp, gi) = grid(n);
        let w = n + 1;
        let mid = n / 2;
        let mut pos = gp.clone();
        let mut uv: Vec<f32> = gp
            .iter()
            .map(|q| {
                let x = q[0] / n as f32;
                if q[0] as u32 <= mid {
                    x * 0.8
                } else {
                    0.2 + x * 0.8
                }
            })
            .collect();
        let mut left = vec![true; gp.len()];
        for (v, q) in gp.iter().enumerate() {
            left[v] = (q[0] as u32) <= mid;
        }
        // Right-side copies of the middle column.
        let mut copy = BTreeMap::new();
        for z in 0..=n {
            let v = (z * w + mid) as usize;
            copy.insert(v as u32, pos.len() as u32);
            pos.push(gp[v]);
            uv.push(0.6);
            left.push(false);
        }
        // Triangles right of the seam use the copies.
        let idx: Vec<u32> = gi
            .as_chunks::<3>()
            .0
            .iter()
            .flat_map(|t| {
                let right = t.iter().any(|&v| gp[v as usize][0] as u32 > mid);
                t.iter()
                    .map(|&v| {
                        if right {
                            copy.get(&v).copied().unwrap_or(v)
                        } else {
                            v
                        }
                    })
                    .collect::<Vec<_>>()
            })
            .collect();
        (pos, uv, idx, left)
    }

    #[test]
    fn a_uv_seam_survives_with_each_side_intact() {
        let (p, uv, i, left) = seamed(12);
        let mut o = opts(0, 1e-3);
        o.attribute_weights = vec![1.0];
        let s = simplify(&i, &p, &uv, 1, &o);
        assert!(
            s.indices.len() * 3 < i.len(),
            "{} of {}",
            s.indices.len(),
            i.len()
        );
        for t in s.indices.as_chunks::<3>().0.iter() {
            let sides: BTreeSet<bool> = t.iter().map(|&v| left[v as usize]).collect();
            assert_eq!(sides.len(), 1, "a triangle mixes the seam's sides: {t:?}");
        }
        assert!((area(&s.indices, &p) - 144.0).abs() < 1e-6);
    }

    #[test]
    fn a_heavy_attribute_keeps_its_peak() {
        let (p, i) = grid(10);
        // One vertex in the middle carries a different attribute.
        let peak = 5 * 11 + 5;
        let a: Vec<f32> = (0..p.len())
            .map(|v| if v == peak { 1.0 } else { 0.0 })
            .collect();
        let mut o = opts(0, 1e-2);
        o.attribute_weights = vec![1.0];
        let s = simplify(&i, &p, &a, 1, &o);
        assert!(s.indices.len() < i.len());
        assert!(s.indices.contains(&(peak as u32)), "the peak vertex stays");
        // Without the weight it may go.
        let s0 = simplify(&i, &p, &[], 0, &opts(0, 1e-2));
        assert!(s0.indices.len() <= s.indices.len());
    }
}
