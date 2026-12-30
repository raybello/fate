//! Polygons: triangulate each contour, merge the triangles into convex
//! polygons, and link the polygons that share an edge. Follows Recast's
//! `rcBuildPolyMesh`.

use super::contour::{Contour, Corner};
use super::{CELLS, MAX_VERTS, NO_LINK, NavPoly, NavTile, PORTAL};

type P2 = (i32, i32);

/// Twice the signed area of `a b c`; negative for our winding.
fn area2(a: P2, b: P2, c: P2) -> i32 {
    (b.0 - a.0) * (c.1 - a.1) - (c.0 - a.0) * (b.1 - a.1)
}

fn left(a: P2, b: P2, c: P2) -> bool {
    area2(a, b, c) < 0
}

fn left_on(a: P2, b: P2, c: P2) -> bool {
    area2(a, b, c) <= 0
}

/// `c` is on the closed segment `a b`.
fn between(a: P2, b: P2, c: P2) -> bool {
    if area2(a, b, c) != 0 {
        return false;
    }
    if a.0 != b.0 {
        (a.0 <= c.0 && c.0 <= b.0) || (a.0 >= c.0 && c.0 >= b.0)
    } else {
        (a.1 <= c.1 && c.1 <= b.1) || (a.1 >= c.1 && c.1 >= b.1)
    }
}

/// Segments `a b` and `c d` cross at a point inside both.
fn cross_inside(a: P2, b: P2, c: P2, d: P2) -> bool {
    let (p, q) = (area2(a, b, c), area2(a, b, d));
    let (r, s) = (area2(c, d, a), area2(c, d, b));
    p != 0 && q != 0 && r != 0 && s != 0 && (p < 0) != (q < 0) && (r < 0) != (s < 0)
}

fn meet(a: P2, b: P2, c: P2, d: P2) -> bool {
    cross_inside(a, b, c, d)
        || between(a, b, c)
        || between(a, b, d)
        || between(c, d, a)
        || between(c, d, b)
}

/// The outline still to cut, as indices into the contour.
struct Ring<'a> {
    c: &'a [Corner],
    ix: Vec<usize>,
}

impl Ring<'_> {
    fn p(&self, i: usize) -> P2 {
        let v = &self.c[self.ix[i % self.ix.len()]];
        (v.x, v.z)
    }

    /// Is `j` inside the corner at `i`? `loose` accepts touching.
    fn in_cone(&self, i: usize, j: usize, loose: bool) -> bool {
        let n = self.ix.len();
        let (pi, pj) = (self.p(i), self.p(j));
        let (next, prev) = (self.p(i + 1), self.p(i + n - 1));
        if left_on(prev, pi, next) {
            if loose {
                left_on(pi, pj, prev) && left_on(pj, pi, next)
            } else {
                left(pi, pj, prev) && left(pj, pi, next)
            }
        } else {
            !(left_on(pi, pj, next) && left_on(pj, pi, prev))
        }
    }

    /// Can the outline be cut from `i` to `j`?
    fn diagonal(&self, i: usize, j: usize, loose: bool) -> bool {
        if !self.in_cone(i, j, loose) {
            return false;
        }
        let n = self.ix.len();
        let (a, b) = (self.p(i), self.p(j));
        (0..n).all(|k| {
            let l = (k + 1) % n;
            if k == i || k == j || l == i || l == j {
                return true;
            }
            let (c, d) = (self.p(k), self.p(l));
            if a == c || b == c || a == d || b == d {
                return true;
            }
            if loose {
                !cross_inside(a, b, c, d)
            } else {
                !meet(a, b, c, d)
            }
        })
    }
}

/// Cuts a contour into triangles, shortest cut first. Returns how much of
/// the outline it could not cut (0 for a clean contour).
fn triangulate(c: &[Corner], out: &mut Vec<[usize; 3]>) -> usize {
    let mut r = Ring {
        c,
        ix: (0..c.len()).collect(),
    };
    while r.ix.len() > 3 {
        let n = r.ix.len();
        let best = |loose: bool| {
            (0..n)
                .filter(|&i| r.diagonal(i, (i + 2) % n, loose))
                .min_by_key(|&i| {
                    let (a, b) = (r.p(i), r.p(i + 2));
                    ((a.0 - b.0).pow(2) + (a.1 - b.1).pow(2), i)
                })
        };
        // Straightened walls can touch: then accept a touching cut.
        let Some(i) = best(false).or_else(|| best(true)) else {
            return n - 2;
        };
        let j = (i + 1) % n;
        out.push([r.ix[i], r.ix[j], r.ix[(i + 2) % n]]);
        r.ix.remove(j);
    }
    out.push([r.ix[0], r.ix[1], r.ix[2]]);
    0
}

/// If `a` and `b` share an edge and join into a convex polygon of at most
/// [`MAX_VERTS`]: the shared edge's squared length and its place in each.
fn merge_value(a: &[u16], b: &[u16], v: &[[u16; 3]]) -> Option<(i32, usize, usize)> {
    let (na, nb) = (a.len(), b.len());
    if na + nb - 2 > MAX_VERTS {
        return None;
    }
    let (ea, eb) = (0..na).find_map(|i| {
        let (p, q) = (a[i], a[(i + 1) % na]);
        (0..nb)
            .find(|&j| b[j] == q && b[(j + 1) % nb] == p)
            .map(|j| (i, j))
    })?;
    let at = |i: u16| (v[i as usize][0] as i32, v[i as usize][2] as i32);
    let convex = left(at(a[(ea + na - 1) % na]), at(a[ea]), at(b[(eb + 2) % nb]))
        && left(at(b[(eb + nb - 1) % nb]), at(b[eb]), at(a[(ea + 2) % na]));
    let (p, q) = (at(a[ea]), at(a[(ea + 1) % na]));
    convex.then_some(((p.0 - q.0).pow(2) + (p.1 - q.1).pow(2), ea, eb))
}

/// Fills `tile`'s vertices and polygons from the contours.
pub fn build(contours: &[Contour], climb: u16, tile: &mut NavTile) {
    // Vertices by corner: contours meeting at a corner share its vertex
    // when their heights are within a step.
    let side = CELLS + 1;
    let mut head = vec![NO_LINK; side * side];
    let mut chain: Vec<u16> = Vec::new();
    let mut tris = Vec::new();
    for Contour {
        area: door,
        corners: c,
    } in contours
    {
        tris.clear();
        triangulate(c, &mut tris);
        let ix: Vec<u16> = c
            .iter()
            .map(|p| {
                let h = p.x as usize + p.z as usize * side;
                let mut k = head[h];
                while k != NO_LINK {
                    if (tile.verts[k as usize][1] as i32).abs_diff(p.y) <= climb as u32 {
                        return k;
                    }
                    k = chain[k as usize];
                }
                let k = tile.verts.len() as u16;
                tile.verts.push([p.x as u16, p.y as u16, p.z as u16]);
                chain.push(head[h]);
                head[h] = k;
                k
            })
            .collect();
        let mut polys: Vec<Vec<u16>> = tris
            .iter()
            .map(|t| t.map(|i| ix[i]))
            .filter(|t| t[0] != t[1] && t[1] != t[2] && t[0] != t[2])
            .map(|t| t.to_vec())
            .collect();
        // Join across the longest shared edge until nothing joins.
        loop {
            let mut best: Option<(i32, usize, usize, usize, usize)> = None;
            for i in 0..polys.len() {
                for j in i + 1..polys.len() {
                    if let Some((len, ea, eb)) = merge_value(&polys[i], &polys[j], &tile.verts)
                        && best.is_none_or(|b| len > b.0)
                    {
                        best = Some((len, i, j, ea, eb));
                    }
                }
            }
            let Some((_, i, j, ea, eb)) = best else { break };
            let (na, nb) = (polys[i].len(), polys[j].len());
            let joined = (0..na - 1)
                .map(|k| polys[i][(ea + 1 + k) % na])
                .chain((0..nb - 1).map(|k| polys[j][(eb + 1 + k) % nb]))
                .collect();
            polys[i] = joined;
            polys.swap_remove(j);
        }
        for p in polys {
            // Slivers with no area help nobody.
            let at = |i: u16| {
                let v = tile.verts[i as usize];
                (v[0] as i32, v[2] as i32)
            };
            let area: i32 = (1..p.len() - 1)
                .map(|k| area2(at(p[0]), at(p[k]), at(p[k + 1])))
                .sum();
            if area >= 0 {
                continue;
            }
            let mut q = NavPoly {
                verts: [0; MAX_VERTS],
                links: [NO_LINK; MAX_VERTS],
                n: p.len() as u8,
                area: *door,
            };
            q.verts[..p.len()].copy_from_slice(&p);
            tile.polys.push(q);
        }
    }
    link(tile);
}

/// Links polygons across shared edges and marks the edges on tile sides.
fn link(tile: &mut NavTile) {
    // (from, to, polygon, edge), found again from the other side reversed.
    let mut edges: Vec<(u16, u16, u16, u8)> = Vec::new();
    for (i, p) in tile.polys.iter().enumerate() {
        let v = p.verts();
        for k in 0..v.len() {
            edges.push((v[k], v[(k + 1) % v.len()], i as u16, k as u8));
        }
    }
    edges.sort_unstable();
    let last = CELLS as u16;
    for &(a, b, i, k) in &edges {
        let at = edges.partition_point(|e| (e.0, e.1) < (b, a));
        let link = match edges.get(at) {
            Some(e) if (e.0, e.1) == (b, a) => e.2,
            _ => {
                let (p, q) = (tile.verts[a as usize], tile.verts[b as usize]);
                if p[0] == 0 && q[0] == 0 {
                    PORTAL
                } else if p[2] == last && q[2] == last {
                    PORTAL | 1
                } else if p[0] == last && q[0] == last {
                    PORTAL | 2
                } else if p[2] == 0 && q[2] == 0 {
                    PORTAL | 3
                } else {
                    NO_LINK
                }
            }
        };
        tile.polys[i as usize].links[k as usize] = link;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ring(p: &[P2]) -> Vec<Corner> {
        p.iter()
            .map(|&(x, z)| Corner {
                x,
                y: 0,
                z,
                across: 0,
            })
            .collect()
    }

    fn built(p: &[P2]) -> NavTile {
        let mut t = NavTile::default();
        let c = Contour {
            area: 0,
            corners: ring(p),
        };
        build(&[c], 8, &mut t);
        t
    }

    #[test]
    fn a_square_is_one_polygon_with_portals_on_the_sides() {
        let t = built(&[(0, 32), (32, 32), (32, 0), (0, 0)]);
        assert_eq!(t.polys.len(), 1);
        assert_eq!(t.polys[0].n, 4);
        let mut l = t.polys[0].links().to_vec();
        l.sort();
        assert_eq!(l, [PORTAL, PORTAL | 1, PORTAL | 2, PORTAL | 3]);
        assert_eq!(t.area_m2(), 256.0);
    }

    #[test]
    fn an_l_shape_is_two_linked_convex_polygons() {
        let t = built(&[(2, 20), (10, 20), (10, 10), (20, 10), (20, 2), (2, 2)]);
        assert_eq!(t.polys.len(), 2, "{:?}", t.polys);
        assert!(t.polys[0].links().contains(&1));
        assert!(t.polys[1].links().contains(&0));
        assert_eq!(t.area_m2(), (18.0 * 18.0 - 100.0) * 0.25);
    }
}
