//! The CI visual check (FATE-37 follow-up): `fate-tools visual-check`
//! compares the frames `fate-client-native --visual-smoke` renders with the
//! references in `tests/visual/`.
//!
//! The comparison is perceptual, not exact, so a driver update or a small
//! shading change passes while a wrong picture fails. Both frames are cut
//! into cells of [`CELL`] × [`CELL`] pixels, and each cell's mean colour is
//! compared:
//!
//! $$ d = \frac{\lVert \bar c_{\text{frame}} - \bar c_{\text{ref}} \rVert_2}{\sqrt 3} $$
//!
//! with colours in 0..1. A cell with $d$ above [`CELL_TOLERANCE`] counts as
//! changed, and a frame fails when more than [`MAX_CHANGED`] of its cells
//! changed. The diff image paints the changed cells red over a dimmed copy
//! of the frame.

use std::path::Path;

use crate::icons::{Image, decode_png, encode_png};

/// Cell size, pixels.
pub const CELL: u32 = 4;
/// A cell whose mean colour moved more than this (0..1) has changed.
pub const CELL_TOLERANCE: f32 = 0.12;
/// A frame fails when more than this fraction of its cells changed.
pub const MAX_CHANGED: f32 = 0.004;

/// One frame's comparison.
#[derive(Clone, Debug, PartialEq)]
pub struct Comparison {
    /// Cells compared.
    pub cells: usize,
    /// Cells whose colour moved past [`CELL_TOLERANCE`].
    pub changed: usize,
    /// The largest cell difference, 0..1.
    pub worst: f32,
    /// The frame with the changed cells marked.
    pub diff: Image,
}

impl Comparison {
    /// The fraction of cells that changed.
    pub fn changed_fraction(&self) -> f32 {
        self.changed as f32 / self.cells.max(1) as f32
    }

    /// Whether the frame passes.
    pub fn passes(&self) -> bool {
        self.changed_fraction() <= MAX_CHANGED
    }
}

/// The mean colour (0..1) of the cell at `(cx, cy)`.
fn cell_mean(img: &Image, cx: u32, cy: u32) -> [f32; 3] {
    let mut sum = [0f32; 3];
    let mut n = 0f32;
    for y in cy * CELL..((cy + 1) * CELL).min(img.height) {
        for x in cx * CELL..((cx + 1) * CELL).min(img.width) {
            let i = ((y * img.width + x) * 4) as usize;
            for (s, c) in sum.iter_mut().zip(&img.rgba[i..i + 3]) {
                *s += f32::from(*c) / 255.0;
            }
            n += 1.0;
        }
    }
    sum.map(|s| s / n.max(1.0))
}

/// Compares `frame` with `reference`, which must be the same size.
pub fn compare(frame: &Image, reference: &Image) -> Result<Comparison, String> {
    if (frame.width, frame.height) != (reference.width, reference.height) {
        return Err(format!(
            "size {}x{} against the reference's {}x{}",
            frame.width, frame.height, reference.width, reference.height
        ));
    }
    let (cw, ch) = (frame.width.div_ceil(CELL), frame.height.div_ceil(CELL));
    let mut diff = frame.clone();
    for p in diff.rgba.as_chunks_mut::<4>().0 {
        for c in &mut p[..3] {
            *c /= 3;
        }
        p[3] = 255;
    }
    let (mut changed, mut worst) = (0usize, 0f32);
    for cy in 0..ch {
        for cx in 0..cw {
            let (a, b) = (cell_mean(frame, cx, cy), cell_mean(reference, cx, cy));
            let d = (a
                .iter()
                .zip(&b)
                .map(|(x, y)| (x - y) * (x - y))
                .sum::<f32>())
            .sqrt()
                / 3f32.sqrt();
            worst = worst.max(d);
            if d > CELL_TOLERANCE {
                changed += 1;
                for y in cy * CELL..((cy + 1) * CELL).min(frame.height) {
                    for x in cx * CELL..((cx + 1) * CELL).min(frame.width) {
                        let i = ((y * frame.width + x) * 4) as usize;
                        diff.rgba[i..i + 4].copy_from_slice(&[255, 40, 40, 255]);
                    }
                }
            }
        }
    }
    Ok(Comparison {
        cells: (cw * ch) as usize,
        changed,
        worst,
        diff,
    })
}

/// One line of the report.
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    /// Frame file name.
    pub name: String,
    /// The comparison, or why there is none (a missing file, a size change).
    pub result: Result<Comparison, String>,
}

impl Outcome {
    /// Whether this frame passes.
    pub fn passes(&self) -> bool {
        self.result.as_ref().is_ok_and(Comparison::passes)
    }
}

/// Compares every reference PNG in `refs` with the frame of the same name in
/// `frames`, writing `<name>.diff.png` and a copy of each failing frame into
/// `diffs`.
pub fn check(frames: &Path, refs: &Path, diffs: &Path) -> Result<Vec<Outcome>, String> {
    let mut names: Vec<String> = std::fs::read_dir(refs)
        .map_err(|e| format!("{}: {e}", refs.display()))?
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".png"))
        .collect();
    names.sort();
    if names.is_empty() {
        return Err(format!("no reference frames in {}", refs.display()));
    }
    std::fs::create_dir_all(diffs).map_err(|e| format!("{}: {e}", diffs.display()))?;
    let load = |p: &Path| -> Result<Image, String> {
        decode_png(&std::fs::read(p).map_err(|e| format!("{}: {e}", p.display()))?)
    };
    let mut out = Vec::new();
    for name in names {
        let result = load(&frames.join(&name))
            .and_then(|f| Ok((f.clone(), load(&refs.join(&name))?)))
            .and_then(|(f, r)| compare(&f, &r));
        if let Ok(c) = &result {
            let stem = name.trim_end_matches(".png");
            let write = |file: String, img: &Image| {
                std::fs::write(diffs.join(file), encode_png(img)).map_err(|e| e.to_string())
            };
            write(format!("{stem}.diff.png"), &c.diff)?;
            if !c.passes() {
                std::fs::copy(frames.join(&name), diffs.join(&name)).map_err(|e| e.to_string())?;
            }
        }
        out.push(Outcome { name, result });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: u32, h: u32, rgb: [u8; 3]) -> Image {
        Image {
            width: w,
            height: h,
            rgba: (0..w * h)
                .flat_map(|_| [rgb[0], rgb[1], rgb[2], 255])
                .collect(),
        }
    }

    fn paint(img: &mut Image, x0: u32, y0: u32, w: u32, h: u32, rgb: [u8; 3]) {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                let i = ((y * img.width + x) * 4) as usize;
                img.rgba[i..i + 3].copy_from_slice(&rgb);
            }
        }
    }

    #[test]
    fn the_same_frame_passes_with_no_change() {
        let a = flat(480, 270, [120, 130, 140]);
        let c = compare(&a, &a).unwrap();
        assert_eq!((c.changed, c.worst), (0, 0.0));
        assert!(c.passes());
    }

    #[test]
    fn a_slight_shading_shift_passes() {
        let a = flat(480, 270, [120, 130, 140]);
        let b = flat(480, 270, [128, 136, 146]);
        assert!(compare(&a, &b).unwrap().passes());
    }

    #[test]
    fn a_second_vehicle_in_the_frame_fails() {
        // About the size of the extra pickups in the FATE-37 frames.
        let a = flat(480, 270, [150, 160, 170]);
        let mut b = a.clone();
        paint(&mut b, 200, 100, 48, 24, [230, 230, 230]);
        let c = compare(&b, &a).unwrap();
        assert!(!c.passes(), "{} of {} cells", c.changed, c.cells);
        assert!(c.diff.rgba.chunks(4).any(|p| p == [255, 40, 40, 255]));
    }

    #[test]
    fn a_size_change_is_an_error() {
        assert!(compare(&flat(4, 4, [0; 3]), &flat(8, 4, [0; 3])).is_err());
    }
}
