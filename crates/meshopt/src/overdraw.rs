//! Cluster order that cuts overdraw, within a vertex cache budget.
//!
//! After [`crate::vcache::optimize_vertex_cache`] the triangle order is
//! good for the cache but blind to depth. This splits that order into
//! clusters (where the cache order restarts anyway, and again wherever a
//! cluster has paid back its cold start within `threshold` of the
//! cluster's own miss ratio), then draws first the clusters that face out
//! from the mesh's centre, as Sander, Nehab and Barczak's "Fast triangle
//! reordering for vertex locality and reduced overdraw" (2007) and
//! meshoptimizer's `optimizeOverdraw` do: outer surfaces fill the depth
//! buffer early and hide what is behind them. A threshold of 1.05 lets the
//! cache miss ratio grow by at most about 5 %.
//!
//! [`analyze_overdraw`] rasterises the mesh from the six axis directions
//! with back faces culled and reports fragments shaded per pixel covered.

use glam::Vec3;

use crate::vcache::ANALYZE_CACHE_SIZE;

/// Least triangles in a soft-split cluster.
const MIN_CLUSTER: usize = 32;

fn pos(p: &[[f32; 3]], i: u32) -> Vec3 {
    Vec3::from(p[i as usize])
}

/// Cluster starts (triangle indices) of a cache-ordered triangle list.
fn clusters(indices: &[u32], vertex_count: usize, threshold: f32) -> Vec<usize> {
    let tris = indices.len() / 3;
    // Hard boundaries: a triangle whose three corners all miss the cache.
    let mut hard = vec![0usize];
    let mut stamp = vec![0u64; vertex_count];
    let mut clock = 0u64;
    let mut miss = |v: u32, stamp: &mut Vec<u64>| {
        let v = v as usize;
        if stamp[v] == 0 || clock - stamp[v] >= ANALYZE_CACHE_SIZE as u64 {
            clock += 1;
            stamp[v] = clock;
            true
        } else {
            false
        }
    };
    for t in 0..tris {
        let m = (0..3)
            .filter(|&k| miss(indices[3 * t + k], &mut stamp))
            .count();
        if m == 3 && t > 0 {
            hard.push(t);
        }
    }
    hard.push(tris);
    // Soft boundaries inside each: once a fresh-cache run from the
    // cluster's start has a miss ratio within `threshold` of the whole
    // cluster's, a new cluster costs little.
    let mut out = Vec::new();
    for w in hard.windows(2) {
        let (a, b) = (w[0], w[1]);
        let span = &indices[3 * a..3 * b];
        let whole =
            crate::vcache::analyze_vertex_cache(span, vertex_count, ANALYZE_CACHE_SIZE).acmr;
        out.push(a);
        let mut stamp = vec![0u64; vertex_count];
        let mut clock = 0u64;
        let (mut misses, mut start) = (0usize, a);
        for t in a..b {
            for k in 0..3 {
                let v = indices[3 * t + k] as usize;
                if stamp[v] == 0 || clock - stamp[v] >= ANALYZE_CACHE_SIZE as u64 {
                    clock += 1;
                    stamp[v] = clock;
                    misses += 1;
                }
            }
            let n = t + 1 - start;
            if n >= MIN_CLUSTER && t + 1 < b && (misses as f32 / n as f32) <= whole * threshold {
                out.push(t + 1);
                start = t + 1;
                misses = 0;
                stamp.iter_mut().for_each(|s| *s = 0);
                clock = 0;
            }
        }
    }
    out.push(tris);
    out.dedup();
    out
}

/// `indices` (already in vertex cache order) with its clusters reordered
/// front-facing-outward first. The same triangles and windings.
pub fn optimize_overdraw(indices: &[u32], positions: &[[f32; 3]], threshold: f32) -> Vec<u32> {
    let tris = crate::triangles(indices);
    if tris == 0 {
        return Vec::new();
    }
    let bounds = clusters(indices, positions.len(), threshold);
    // The mesh centroid, area weighted.
    let (mut c_sum, mut a_sum) = (Vec3::ZERO, 0.0f32);
    for t in indices.as_chunks::<3>().0.iter() {
        let (a, b, c) = (
            pos(positions, t[0]),
            pos(positions, t[1]),
            pos(positions, t[2]),
        );
        let area = (b - a).cross(c - a).length();
        c_sum += (a + b + c) / 3.0 * area;
        a_sum += area;
    }
    let centre = if a_sum > 0.0 {
        c_sum / a_sum
    } else {
        Vec3::ZERO
    };
    let mut keyed: Vec<(f32, usize, usize)> = bounds
        .windows(2)
        .map(|w| {
            let (mut c, mut n, mut area) = (Vec3::ZERO, Vec3::ZERO, 0.0f32);
            for t in indices[3 * w[0]..3 * w[1]].as_chunks::<3>().0.iter() {
                let (a, b, cc) = (
                    pos(positions, t[0]),
                    pos(positions, t[1]),
                    pos(positions, t[2]),
                );
                let x = (b - a).cross(cc - a);
                let ar = x.length();
                c += (a + b + cc) / 3.0 * ar;
                n += x;
                area += ar;
            }
            let c = if area > 0.0 { c / area } else { c };
            let key = (c - centre).dot(n.normalize_or_zero());
            (key, w[0], w[1])
        })
        .collect();
    // Most outward first; ties keep the cache order.
    keyed.sort_by(|x, y| y.0.total_cmp(&x.0).then(x.1.cmp(&y.1)));
    keyed
        .iter()
        .flat_map(|&(_, a, b)| indices[3 * a..3 * b].iter().copied())
        .collect()
}

/// Overdraw of a triangle order.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct OverdrawStats {
    /// Pixels covered, summed over the six views.
    pub pixels_covered: u64,
    /// Fragments that passed the depth test, summed over the six views.
    pub pixels_shaded: u64,
    /// Shaded over covered (1.0 is the best: each pixel shaded once).
    pub overdraw: f32,
}

/// Rasterises `indices` from ±X, ±Y and ±Z onto a `res` × `res` grid per
/// view, back faces culled (counter-clockwise is front, as in glTF), and
/// counts fragments that pass a less-than depth test.
pub fn analyze_overdraw(indices: &[u32], positions: &[[f32; 3]], res: usize) -> OverdrawStats {
    let (mut covered, mut shaded) = (0u64, 0u64);
    let dirs = [
        Vec3::X,
        Vec3::NEG_X,
        Vec3::Y,
        Vec3::NEG_Y,
        Vec3::Z,
        Vec3::NEG_Z,
    ];
    for d in dirs {
        let up = if d.y.abs() > 0.5 { Vec3::Z } else { Vec3::Y };
        let right = up.cross(d);
        let proj = |p: Vec3| (p.dot(right), p.dot(up), -p.dot(d));
        let (mut lo, mut hi) = ((f32::MAX, f32::MAX), (f32::MIN, f32::MIN));
        for &i in indices {
            let (u, v, _) = proj(pos(positions, i));
            lo = (lo.0.min(u), lo.1.min(v));
            hi = (hi.0.max(u), hi.1.max(v));
        }
        let scale = (res as f32 - 1.0) / (hi.0 - lo.0).max(hi.1 - lo.1).max(1e-9);
        let mut depth = vec![f32::INFINITY; res * res];
        for t in indices.as_chunks::<3>().0.iter() {
            let q: Vec<(f32, f32, f32)> = t
                .iter()
                .map(|&i| {
                    let (u, v, z) = proj(pos(positions, i));
                    ((u - lo.0) * scale, (v - lo.1) * scale, z)
                })
                .collect();
            let (a, b, c) = (q[0], q[1], q[2]);
            let area = (b.0 - a.0) * (c.1 - a.1) - (b.1 - a.1) * (c.0 - a.0);
            if area <= 0.0 {
                continue;
            }
            let x0 = a.0.min(b.0).min(c.0).floor().max(0.0) as usize;
            let x1 = (a.0.max(b.0).max(c.0).ceil() as usize).min(res - 1);
            let y0 = a.1.min(b.1).min(c.1).floor().max(0.0) as usize;
            let y1 = (a.1.max(b.1).max(c.1).ceil() as usize).min(res - 1);
            for y in y0..=y1 {
                for x in x0..=x1 {
                    let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                    let w0 = (b.0 - px) * (c.1 - py) - (b.1 - py) * (c.0 - px);
                    let w1 = (c.0 - px) * (a.1 - py) - (c.1 - py) * (a.0 - px);
                    let w2 = (a.0 - px) * (b.1 - py) - (a.1 - py) * (b.0 - px);
                    if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                        continue;
                    }
                    let z = (w0 * a.2 + w1 * b.2 + w2 * c.2) / area;
                    let cell = &mut depth[y * res + x];
                    if z < *cell {
                        *cell = z;
                        shaded += 1;
                    }
                }
            }
        }
        covered += depth.iter().filter(|z| z.is_finite()).count() as u64;
    }
    OverdrawStats {
        pixels_covered: covered,
        pixels_shaded: shaded,
        overdraw: if covered == 0 {
            0.0
        } else {
            shaded as f32 / covered as f32
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testmesh::{sphere, tri_set};
    use crate::vcache::{analyze_vertex_cache, optimize_vertex_cache};

    /// A small sphere inside a big one, the inner one first.
    fn nested() -> (Vec<[f32; 3]>, Vec<u32>) {
        let (p, i) = sphere(24, 32);
        let mut pos: Vec<[f32; 3]> = p
            .iter()
            .map(|v| [v[0] * 0.5, v[1] * 0.5, v[2] * 0.5])
            .collect();
        let n = pos.len() as u32;
        pos.extend(p.iter().copied());
        let mut idx = i.clone();
        idx.extend(i.iter().map(|x| x + n));
        (pos, idx)
    }

    #[test]
    fn outer_surfaces_draw_first_and_the_cache_barely_suffers() {
        let (p, i) = nested();
        let cached = optimize_vertex_cache(&i, p.len());
        let before = analyze_overdraw(&cached, &p, 128);
        let o = optimize_overdraw(&cached, &p, 1.05);
        assert_eq!(tri_set(&o), tri_set(&i));
        let after = analyze_overdraw(&o, &p, 128);
        assert_eq!(after.pixels_covered, before.pixels_covered);
        assert!(after.overdraw < before.overdraw, "{after:?} vs {before:?}");
        let (c0, c1) = (
            analyze_vertex_cache(&cached, p.len(), ANALYZE_CACHE_SIZE).acmr,
            analyze_vertex_cache(&o, p.len(), ANALYZE_CACHE_SIZE).acmr,
        );
        assert!(c1 <= c0 * 1.15, "cache {c0} -> {c1}");
    }

    #[test]
    fn a_convex_mesh_has_no_overdraw() {
        let (p, i) = sphere(16, 24);
        let s = analyze_overdraw(&i, &p, 64);
        assert!(s.overdraw < 1.02, "{s:?}");
    }
}
