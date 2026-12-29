//! The detail mesh: each polygon re-triangulated so that its surface stays
//! close to the ground. As in Recast's `rcBuildPolyMeshDetail`, edges are
//! split first (the same way from both sides), then the worst interior
//! sample is added until none is off by more than the allowed error.

use super::field::Field;
use super::{DetailRange, NavConfig, NavTile, Y_PER_M};
use crate::voxel::VOXEL;

/// Interior vertices a polygon can gain.
const MAX_ADDED: usize = 48;

/// x and z in cells, y in height steps.
type V = [f32; 3];

fn area2(a: &V, b: &V, c: &V) -> f32 {
    (b[0] - a[0]) * (c[2] - a[2]) - (c[0] - a[0]) * (b[2] - a[2])
}

/// `d` is inside the circle through `a b c` (our winding).
fn in_circle(a: &V, b: &V, c: &V, d: &V) -> bool {
    let r = |p: &V| {
        let (x, z) = (p[0] - d[0], p[2] - d[2]);
        (x, z, x * x + z * z)
    };
    let ((ax, az, a2), (bx, bz, b2), (cx, cz, c2)) = (r(a), r(b), r(c));
    let det = ax * (bz * c2 - cz * b2) - az * (bx * c2 - cx * b2) + a2 * (bx * cz - cx * bz);
    det < -1e-3
}

struct Mesh {
    v: Vec<V>,
    t: Vec<[u16; 3]>,
}

impl Mesh {
    /// The triangle with edge `a → b` and the corner across it.
    fn edge(&self, a: u16, b: u16) -> Option<(usize, u16)> {
        self.t.iter().enumerate().find_map(|(i, t)| {
            (0..3)
                .find(|&k| t[k] == a && t[(k + 1) % 3] == b)
                .map(|k| (i, t[(k + 2) % 3]))
        })
    }

    /// Flips edges, starting from `todo`, until they are Delaunay.
    fn settle(&mut self, mut todo: Vec<(u16, u16)>) {
        for _ in 0..256 {
            let Some((a, b)) = todo.pop() else { return };
            let (Some((i, c)), Some((j, d))) = (self.edge(a, b), self.edge(b, a)) else {
                continue;
            };
            let p = |k: u16| &self.v[k as usize];
            if in_circle(p(a), p(b), p(c), p(d))
                && area2(p(a), p(d), p(c)) < -1e-3
                && area2(p(d), p(b), p(c)) < -1e-3
            {
                self.t[i] = [a, d, c];
                self.t[j] = [d, b, c];
                todo.extend([(a, d), (d, b), (b, c), (c, a)]);
            }
        }
    }

    /// Splits hull edge `a → b` at a new vertex.
    fn split_edge(&mut self, a: u16, b: u16, at: V) -> Option<u16> {
        let (i, c) = self.edge(a, b)?;
        let n = self.v.len() as u16;
        self.v.push(at);
        self.t[i] = [a, n, c];
        self.t.push([n, b, c]);
        self.settle(vec![(n, c), (b, c), (c, a)]);
        Some(n)
    }

    /// The triangle under `(x, z)` and its height there.
    fn under(&self, x: f32, z: f32) -> Option<(usize, f32)> {
        let p = [x, 0.0, z];
        self.t.iter().enumerate().find_map(|(i, t)| {
            let [a, b, c] = t.map(|k| &self.v[k as usize]);
            let (u, v, w) = (area2(b, c, &p), area2(c, a, &p), area2(a, b, &p));
            let all = u + v + w;
            (u <= 1e-4 && v <= 1e-4 && w <= 1e-4 && all < -1e-3)
                .then(|| (i, (u * a[1] + v * b[1] + w * c[1]) / all))
        })
    }
}

/// Splits edge `a → b` where the ground is off the straight line.
fn split(m: &mut Mesh, f: &Field, step: f32, error: f32, a: u16, b: u16, depth: u32) {
    let (p, q) = (m.v[a as usize], m.v[b as usize]);
    // Both polygons on an edge measure it from the same end.
    let (p, q) = if (q[0], q[2]) < (p[0], p[2]) {
        (q, p)
    } else {
        (p, q)
    };
    let (dx, dz) = (q[0] - p[0], q[2] - p[2]);
    let n = ((dx * dx + dz * dz).sqrt() / step).ceil() as u32;
    let mut worst: (f32, Option<V>) = (error, None);
    for k in 1..n {
        let t = k as f32 / n as f32;
        let (x, z) = (p[0] + dx * t, p[2] + dz * t);
        let line = p[1] + (q[1] - p[1]) * t;
        let y = f.height(x, z, line);
        if (y - line).abs() > worst.0 {
            worst = ((y - line).abs(), Some([x, y, z]));
        }
    }
    if let Some(v) = worst.1
        && depth > 0
        && let Some(n) = m.split_edge(a, b, v)
    {
        split(m, f, step, error, a, n, depth - 1);
        split(m, f, step, error, n, b, depth - 1);
    }
}

/// Fills `tile`'s detail mesh.
pub fn build(f: &Field, cfg: &NavConfig, tile: &mut NavTile) {
    let step = (cfg.detail_step_m / VOXEL).max(1.0);
    let error = cfg.detail_error_m * Y_PER_M;
    let mut m = Mesh {
        v: Vec::new(),
        t: Vec::new(),
    };
    let mut samples: Vec<[f32; 2]> = Vec::new();
    for p in &tile.polys {
        let n = p.n as usize;
        m.v.clear();
        m.t.clear();
        m.v.extend(
            p.verts()
                .iter()
                .map(|&i| tile.verts[i as usize].map(f32::from)),
        );
        m.t.extend((1..n as u16 - 1).map(|k| [0, k, k + 1]));
        for k in 0..n as u16 {
            split(&mut m, f, step, error, k, (k + 1) % n as u16, 6);
        }
        // Samples on a grid shared by the whole tile, off the edges.
        samples.clear();
        let bound = |k: usize| {
            m.v[..n]
                .iter()
                .fold((f32::MAX, f32::MIN), |b, v| (b.0.min(v[k]), b.1.max(v[k])))
        };
        let ((x0, x1), (z0, z1)) = (bound(0), bound(2));
        let mut z = (z0 / step).ceil() * step;
        while z < z1 {
            let mut x = (x0 / step).ceil() * step;
            while x < x1 {
                let q = [x, 0.0, z];
                let inside = (0..n).all(|k| {
                    let (a, b) = (&m.v[k], &m.v[(k + 1) % n]);
                    let (dx, dz) = (b[0] - a[0], b[2] - a[2]);
                    // Half a cell in from the edge.
                    -area2(a, b, &q) > 0.5 * (dx * dx + dz * dz).sqrt()
                });
                if inside {
                    samples.push([x, z]);
                }
                x += step;
            }
            z += step;
        }
        for _ in 0..MAX_ADDED {
            let mut worst: (f32, Option<(usize, usize, f32)>) = (error, None);
            for (s, &[x, z]) in samples.iter().enumerate() {
                if let Some((t, flat)) = m.under(x, z) {
                    let y = f.height(x, z, flat);
                    if (y - flat).abs() > worst.0 {
                        worst = ((y - flat).abs(), Some((s, t, y)));
                    }
                }
            }
            let Some((s, t, y)) = worst.1 else { break };
            let [x, z] = samples.swap_remove(s);
            let [a, b, c] = m.t[t];
            let k = m.v.len() as u16;
            m.v.push([x, y, z]);
            m.t[t] = [a, b, k];
            m.t.push([b, c, k]);
            m.t.push([c, a, k]);
            m.settle(vec![(a, b), (b, c), (c, a)]);
        }
        tile.detail.push(DetailRange {
            vert: tile.detail_verts.len() as u32,
            tri: tile.detail_tris.len() as u32,
            tris: m.t.len() as u32,
        });
        tile.detail_verts.extend(
            m.v.iter()
                .map(|v| [v[0] * VOXEL, v[1] / Y_PER_M, v[2] * VOXEL]),
        );
        tile.detail_tris.extend_from_slice(&m.t);
    }
}
