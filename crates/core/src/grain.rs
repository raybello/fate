//! The UI's panel grain (FATE-112): a tileable texture made from a hash.
//!
//! The clients make it at start-up. As a PNG it is noise that does not
//! compress, 87 KB of the web download (FATE-65). `fate-tools docs-gen`
//! writes the same pixels to `assets/ui/panel_grain.png`.

/// The texture's size in pixels (square; it tiles).
pub const SIZE: u32 = 256;

/// A 32-bit integer hash (lowbias32), the grain's only source of noise.
fn hash(mut x: u32) -> u32 {
    x ^= x >> 16;
    x = x.wrapping_mul(0x7feb_352d);
    x ^= x >> 15;
    x = x.wrapping_mul(0x846c_a68b);
    x ^ (x >> 16)
}

/// White plus alpha, RGBA8 in rows from the top. The UI lays it over every
/// panel at low opacity, so the translucent panels read as a material rather
/// than flat fill. Fine per-pixel grain, soft blotches from wrapped value
/// noise, and faint horizontal brushing.
pub fn rgba() -> Vec<u8> {
    let n = SIZE;
    let unit = |v: u32| (hash(v) & 0xffff) as f32 / 65535.0;
    // Value noise on a wrapped lattice of `cells`, smoothstep-interpolated.
    let value = |x: u32, y: u32, cells: u32, seed: u32| {
        let step = n / cells;
        let (cx, cy) = (x / step, y / step);
        let (fx, fy) = (
            (x % step) as f32 / step as f32,
            (y % step) as f32 / step as f32,
        );
        let at = |i: u32, j: u32| unit(seed ^ ((i % cells) * 7919 + (j % cells) * 104_729));
        let s = |t: f32| t * t * (3.0 - 2.0 * t);
        let (sx, sy) = (s(fx), s(fy));
        let top = at(cx, cy) + (at(cx + 1, cy) - at(cx, cy)) * sx;
        let bottom = at(cx, cy + 1) + (at(cx + 1, cy + 1) - at(cx, cy + 1)) * sx;
        top + (bottom - top) * sy
    };
    let mut rgba = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        // One brushing value per row, wrapped so the tile repeats.
        let brush = unit(0x5eed ^ y) * 0.5 + value(0, y, 64, 0xb10c) * 0.5;
        for x in 0..n {
            let fine = unit(x * 92_821 + y * 68_917 + 1);
            let blotch = value(x, y, 8, 0xa11c) * 0.6 + value(x, y, 32, 0xbee5) * 0.4;
            let v = 0.45 * fine + 0.35 * blotch + 0.20 * brush;
            let a = (v.clamp(0.0, 1.0) * 255.0).round() as u8;
            rgba.extend_from_slice(&[255, 255, 255, a]);
        }
    }
    rgba
}
