//! Regions: Recast's monotone partition. Each region is one unbroken run of
//! cells per row, so it has no holes and never overlaps itself, which the
//! contour and triangulation steps rely on. A door's floors get regions of
//! their own, so that polygons are wholly in a door or out of it.

use super::field::Field;

/// Set on the border's regions, one per side.
pub const BORDER: u16 = 0x8000;

/// A run of cells in the row being swept.
struct Run {
    /// Cells touching the row before.
    touch: u32,
    /// The one region they touch, 0 for none yet, [`BORDER`] for several.
    above: u16,
    id: u16,
}

/// Numbers the walkable spans' regions from 1, then drops closed patches
/// under `min_cells`.
pub fn build(f: &mut Field, min_cells: u32) {
    let (w, b) = (f.w, f.border);
    // The border keeps its own regions, so contours stop at the tile's side.
    for z in 0..w {
        for x in 0..w {
            let side = if x < b {
                0
            } else if x >= w - b {
                2
            } else if z >= w - b {
                1
            } else if z < b {
                3
            } else {
                continue;
            };
            for i in f.cell(x, z) {
                if f.spans[i].walk {
                    f.spans[i].reg = BORDER | (side + 1);
                }
            }
        }
    }
    let mut next = 1u16;
    let mut runs: Vec<Run> = Vec::new();
    let mut touched: Vec<u32> = Vec::new();
    for z in b..w - b {
        runs.clear();
        touched.clear();
        touched.resize(next as usize, 0);
        for x in b..w - b {
            for i in f.cell(x, z) {
                if !f.spans[i].walk {
                    continue;
                }
                let inside = |n: usize| {
                    let r = f.spans[n].reg;
                    let same = f.spans[n].area == f.spans[i].area;
                    (same && r != 0 && r & BORDER == 0).then_some(r)
                };
                let run = f.next(x, z, i, 0).and_then(inside).unwrap_or_else(|| {
                    runs.push(Run {
                        touch: 0,
                        above: 0,
                        id: 0,
                    });
                    runs.len() as u16
                });
                if let Some(r) = f.next(x, z, i, 3).and_then(inside) {
                    let s = &mut runs[run as usize - 1];
                    if s.above == 0 || s.above == r {
                        s.above = r;
                        s.touch += 1;
                        touched[r as usize] += 1;
                    } else {
                        s.above = BORDER;
                    }
                }
                f.spans[i].reg = run;
            }
        }
        for r in &mut runs {
            // Extend the region above only when this run is all it touches.
            if r.above != 0 && r.above != BORDER && touched[r.above as usize] == r.touch {
                r.id = r.above;
            } else {
                r.id = next;
                next += 1;
            }
        }
        for x in b..w - b {
            for i in f.cell(x, z) {
                if f.spans[i].reg != 0 {
                    f.spans[i].reg = runs[f.spans[i].reg as usize - 1].id;
                }
            }
        }
    }
    drop_small(f, next as usize, min_cells);
}

/// Clears patches of joined regions with fewer than `min_cells` cells that
/// do not reach the border.
fn drop_small(f: &mut Field, count: usize, min_cells: u32) {
    let mut root: Vec<u16> = (0..count as u16).collect();
    fn find(root: &mut [u16], mut a: u16) -> u16 {
        while root[a as usize] != a {
            root[a as usize] = root[root[a as usize] as usize];
            a = root[a as usize];
        }
        a
    }
    let mut cells = vec![0u32; count];
    let mut edge = vec![false; count];
    let inner = f.border..f.w - f.border;
    for z in inner.clone() {
        for x in inner.clone() {
            for i in f.cell(x, z) {
                let r = f.spans[i].reg;
                if r == 0 {
                    continue;
                }
                cells[r as usize] += 1;
                for d in 0..4 {
                    let n = f.next(x, z, i, d).map_or(0, |n| f.spans[n].reg);
                    if n & BORDER != 0 {
                        edge[r as usize] = true;
                    } else if n != 0 && n != r {
                        let (a, b) = (find(&mut root, r), find(&mut root, n));
                        root[a.max(b) as usize] = a.min(b);
                    }
                }
            }
        }
    }
    for r in 1..count {
        let k = find(&mut root, r as u16) as usize;
        if k != r {
            cells[k] += cells[r];
            edge[k] |= edge[r];
        }
    }
    for s in &mut f.spans {
        if s.reg != 0 && s.reg & BORDER == 0 {
            let k = find(&mut root, s.reg) as usize;
            if cells[k] < min_cells && !edge[k] {
                s.reg = 0;
            }
        }
    }
}
