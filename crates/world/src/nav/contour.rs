//! Contours: walk each region's outline, then simplify it. Follows Recast's
//! `rcBuildContours`.

use super::field::Field;

/// A contour vertex.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Corner {
    /// Cells from the tile's corner.
    pub x: i32,
    /// Height, 1/16 m.
    pub y: i32,
    /// Cells from the tile's corner.
    pub z: i32,
    /// The region across the edge that starts here, 0 for a wall.
    pub across: u16,
}

/// A region's outline.
#[derive(Clone, Debug)]
pub struct Contour {
    /// The region's area ([`super::NavPoly::area`]).
    pub area: u8,
    /// Its corners.
    pub corners: Vec<Corner>,
}

/// One simplified outline per region.
pub fn build(f: &Field, max_error: f32) -> Vec<Contour> {
    let (w, b) = (f.w, f.border);
    // Bit d: the edge in direction d is on the region's outline.
    let mut flags = vec![0u8; f.spans.len()];
    for z in b..w - b {
        for x in b..w - b {
            for i in f.cell(x, z) {
                let r = f.spans[i].reg;
                if r == 0 {
                    continue;
                }
                for d in 0..4 {
                    if f.next(x, z, i, d).map_or(0, |n| f.spans[n].reg) != r {
                        flags[i] |= 1 << d;
                    }
                }
            }
        }
    }
    let mut out = Vec::new();
    let mut raw = Vec::new();
    for z in b..w - b {
        for x in b..w - b {
            for i in f.cell(x, z) {
                if flags[i] == 0 {
                    continue;
                }
                walk(f, (x, z, i), &mut flags, &mut raw);
                let c = simplify(&raw, max_error);
                if c.len() >= 3 {
                    out.push(Contour {
                        area: f.spans[i].area,
                        corners: c,
                    });
                }
            }
        }
    }
    out
}

/// Follows the outline from span `at` until it closes, clearing its flags.
fn walk(f: &Field, at: (usize, usize, usize), flags: &mut [u8], raw: &mut Vec<Corner>) {
    raw.clear();
    let (mut x, mut z, mut i) = at;
    let mut d = flags[i].trailing_zeros() as usize;
    let first = (i, d);
    let b = f.border as i32;
    // Every step clears a flag or turns: 8 per span is more than enough.
    for _ in 0..8 * f.spans.len() {
        if flags[i] & (1 << d) != 0 {
            // The corner at the clockwise end of edge d.
            let (ox, oz) = [(0, 1), (1, 1), (1, 0), (0, 0)][d];
            raw.push(Corner {
                x: x as i32 + ox - b,
                y: corner_height(f, x, z, i, d),
                z: z as i32 + oz - b,
                across: f.next(x, z, i, d).map_or(0, |n| f.spans[n].reg),
            });
            flags[i] &= !(1 << d);
            d = (d + 1) & 3;
        } else {
            let Some(n) = f.next(x, z, i, d) else {
                return;
            };
            let (dx, dz) = super::field::DIRS[d];
            x = (x as i32 + dx) as usize;
            z = (z as i32 + dz) as usize;
            i = n;
            d = (d + 3) & 3;
        }
        if (i, d) == first {
            return;
        }
    }
}

/// The mean height of the connected floors that meet at a corner. (Recast
/// takes the highest, because its spans are rounded up; ours are exact.)
fn corner_height(f: &Field, x: usize, z: usize, i: usize, d: usize) -> i32 {
    let e = (d + 1) & 3;
    let step = |x: usize, z: usize, i: usize, d: usize| {
        f.next(x, z, i, d).map(|n| {
            let (dx, dz) = super::field::DIRS[d];
            ((x as i32 + dx) as usize, (z as i32 + dz) as usize, n)
        })
    };
    let (a, c) = (step(x, z, i, d), step(x, z, i, e));
    let diagonal = a
        .and_then(|(x, z, n)| step(x, z, n, e))
        .or_else(|| c.and_then(|(x, z, n)| step(x, z, n, d)));
    let (mut sum, mut n) = (f.spans[i].y as i32, 1);
    for (_, _, k) in [a, c, diagonal].into_iter().flatten() {
        sum += f.spans[k].y as i32;
        n += 1;
    }
    (sum + n / 2) / n
}

/// Keeps the corners where the region across changes, then adds the corners
/// of walls that stray more than `max_error` cells.
fn simplify(raw: &[Corner], max_error: f32) -> Vec<Corner> {
    let n = raw.len();
    if n < 3 {
        return Vec::new();
    }
    let mut keep: Vec<usize> = (0..n)
        .filter(|&i| raw[i].across != raw[(i + 1) % n].across)
        .collect();
    if keep.is_empty() {
        // An island in one region or a lone patch: start from two corners.
        let key = |i: &usize| (raw[*i].x, raw[*i].z);
        let lo = (0..n).min_by_key(key).unwrap_or(0);
        let hi = (0..n).max_by_key(key).unwrap_or(0);
        keep = vec![lo.min(hi), lo.max(hi)];
    }
    let limit = max_error * max_error;
    let mut k = 0;
    while k < keep.len() {
        let (a, c) = (keep[k], keep[(k + 1) % keep.len()]);
        // Only walls: an edge shared with a region is cut the same way on
        // both sides, so it stays straight.
        let mut worst = (limit, None);
        if raw[(a + 1) % n].across == 0 {
            // Always measured from the lower end, so ties break the same.
            let flip = (raw[c].x, raw[c].z) < (raw[a].x, raw[a].z);
            let (p, q) = if flip { (c, a) } else { (a, c) };
            let len = (c + n - a - 1) % n;
            for s in 0..len {
                let i = if flip {
                    (c + n - 1 - s) % n
                } else {
                    (a + 1 + s) % n
                };
                let d = distance2(&raw[i], &raw[p], &raw[q]);
                if d > worst.0 {
                    worst = (d, Some(i));
                }
            }
        }
        match worst.1 {
            Some(i) => keep.insert(k + 1, i),
            None => k += 1,
        }
    }
    let mut out: Vec<Corner> = Vec::with_capacity(keep.len());
    for i in keep {
        out.push(Corner {
            across: raw[(i + 1) % n].across,
            ..raw[i]
        });
    }
    // Straightening can fold two corners onto one point.
    let mut i = 0;
    while i < out.len() && out.len() > 2 {
        let j = (i + 1) % out.len();
        if (out[i].x, out[i].z) == (out[j].x, out[j].z) {
            out.remove(i);
        } else {
            i += 1;
        }
    }
    out
}

/// Squared distance from `p` to segment `a b`, in cells.
fn distance2(p: &Corner, a: &Corner, b: &Corner) -> f32 {
    let (dx, dz) = ((b.x - a.x) as f32, (b.z - a.z) as f32);
    let (px, pz) = ((p.x - a.x) as f32, (p.z - a.z) as f32);
    let len = dx * dx + dz * dz;
    let t = if len > 0.0 {
        ((px * dx + pz * dz) / len).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let (ex, ez) = (px - t * dx, pz - t * dz);
    ex * ex + ez * ez
}
