//! Hand-rolled noise for world generation (FATE-28): 2D gradient (Perlin)
//! noise, fBm and ridged fBm, and 3D value noise for ore veins.
//!
//! Everything uses `+ − × ÷` and `floor` on `f32` with integer hashing, so
//! results are bit-identical on every platform, wasm included. No `noise`
//! crate: its gradient tables and `f64` paths are not guaranteed identical
//! across targets.

use fate_core::Vec3;

/// A 32-bit integer hash of a lattice point and a seed.
#[inline]
fn hash2(x: i32, z: i32, seed: u32) -> u32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (z as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0x9e37_79b9);
    h ^= h >> 15;
    h = h.wrapping_mul(0x2c1b_3c6d);
    h ^= h >> 12;
    h = h.wrapping_mul(0x297a_2d39);
    h ^= h >> 15;
    h
}

/// Eight unit gradient directions.
const GRADS: [(f32, f32); 8] = [
    (1.0, 0.0),
    (-1.0, 0.0),
    (0.0, 1.0),
    (0.0, -1.0),
    (
        core::f32::consts::FRAC_1_SQRT_2,
        core::f32::consts::FRAC_1_SQRT_2,
    ),
    (
        -core::f32::consts::FRAC_1_SQRT_2,
        core::f32::consts::FRAC_1_SQRT_2,
    ),
    (
        core::f32::consts::FRAC_1_SQRT_2,
        -core::f32::consts::FRAC_1_SQRT_2,
    ),
    (
        -core::f32::consts::FRAC_1_SQRT_2,
        -core::f32::consts::FRAC_1_SQRT_2,
    ),
];

#[inline]
fn fade(t: f32) -> f32 {
    t * t * t * (t * (t * 6.0 - 15.0) + 10.0)
}

/// 2D gradient noise in roughly [−1, 1] (scaled so typical peaks reach ±1).
pub fn perlin2(x: f32, z: f32, seed: u32) -> f32 {
    let (fx, fz) = (x.floor(), z.floor());
    let (ix, iz) = (fx as i32, fz as i32);
    let (dx, dz) = (x - fx, z - fz);
    let g = |i: i32, k: i32, ox: f32, oz: f32| {
        let (gx, gz) = GRADS[(hash2(ix + i, iz + k, seed) & 7) as usize];
        gx * ox + gz * oz
    };
    let n00 = g(0, 0, dx, dz);
    let n10 = g(1, 0, dx - 1.0, dz);
    let n01 = g(0, 1, dx, dz - 1.0);
    let n11 = g(1, 1, dx - 1.0, dz - 1.0);
    let (u, v) = (fade(dx), fade(dz));
    let a = n00 + (n10 - n00) * u;
    let b = n01 + (n11 - n01) * u;
    (a + (b - a) * v) * 1.414
}

/// [`perlin2`] and its gradient `(d/dx, d/dz)`, in noise units per unit of
/// `x` and `z` (FATE-128: the erosion-like fBm needs the slope).
pub fn perlin2_d(x: f32, z: f32, seed: u32) -> (f32, f32, f32) {
    let (fx, fz) = (x.floor(), z.floor());
    let (ix, iz) = (fx as i32, fz as i32);
    let (dx, dz) = (x - fx, z - fz);
    let gr = |i: i32, k: i32| GRADS[(hash2(ix + i, iz + k, seed) & 7) as usize];
    let (g00, g10, g01, g11) = (gr(0, 0), gr(1, 0), gr(0, 1), gr(1, 1));
    let n00 = g00.0 * dx + g00.1 * dz;
    let n10 = g10.0 * (dx - 1.0) + g10.1 * dz;
    let n01 = g01.0 * dx + g01.1 * (dz - 1.0);
    let n11 = g11.0 * (dx - 1.0) + g11.1 * (dz - 1.0);
    let (u, v) = (fade(dx), fade(dz));
    let du = 30.0 * dx * dx * (dx - 1.0) * (dx - 1.0);
    let dv = 30.0 * dz * dz * (dz - 1.0) * (dz - 1.0);
    let a = n00 + (n10 - n00) * u;
    let b = n01 + (n11 - n01) * u;
    let da_x = g00.0 + (g10.0 - g00.0) * u + (n10 - n00) * du;
    let db_x = g01.0 + (g11.0 - g01.0) * u + (n11 - n01) * du;
    let da_z = g00.1 + (g10.1 - g00.1) * u;
    let db_z = g01.1 + (g11.1 - g01.1) * u;
    let k = 1.414;
    (
        (a + (b - a) * v) * k,
        (da_x + (db_x - da_x) * v) * k,
        (da_z + (db_z - da_z) * v + (b - a) * dv) * k,
    )
}

/// Erosion-like fBm (FATE-128): each octave is damped by the slope the
/// coarser octaves have built up so far, `1 / (1 + erosion · |∇|²)`, so
/// detail gathers on crests and gentle ground while steep flanks stay
/// smooth, like ground worn by water. A fixed number of octaves, plain
/// arithmetic: the same bits on every platform. Roughly [−1, 1].
pub fn eroded2(x: f32, z: f32, scale: f32, octaves: u32, erosion: f32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0, 1.0, 0.0, 1.0 / scale);
    let (mut gx, mut gz) = (0.0f32, 0.0f32);
    for o in 0..octaves {
        let (n, nx, nz) = perlin2_d(x * f, z * f, seed.wrapping_add(o.wrapping_mul(151)));
        gx += amp * nx;
        gz += amp * nz;
        sum += amp * n / (1.0 + erosion * (gx * gx + gz * gz));
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

/// Fractal sum of `octaves` of [`perlin2`] at `1 / scale`, lacunarity 2,
/// gain 0.5, normalised to roughly [−1, 1].
pub fn fbm2(x: f32, z: f32, scale: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f) = (0.0, 1.0, 0.0, 1.0 / scale);
    for o in 0..octaves {
        sum += amp * perlin2(x * f, z * f, seed.wrapping_add(o.wrapping_mul(101)));
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

/// Ridged fractal noise in [0, 1]: sharp crests where the noise crosses zero.
pub fn ridged2(x: f32, z: f32, scale: f32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut f, mut weight) = (0.0, 1.0, 0.0, 1.0 / scale, 1.0f32);
    for o in 0..octaves {
        let n = 1.0 - perlin2(x * f, z * f, seed.wrapping_add(o.wrapping_mul(131))).abs();
        let n = (n * n * weight).clamp(0.0, 1.0);
        weight = (n * 2.0).clamp(0.0, 1.0);
        sum += amp * n;
        norm += amp;
        amp *= 0.5;
        f *= 2.0;
    }
    sum / norm
}

/// Smooth 3D value noise in [−1, 1].
pub fn value3(p: Vec3, seed: u32) -> f32 {
    crate::sdf::value_noise(p, seed)
}

/// Hermite smoothstep of `x` between `a` and `b`.
#[inline]
pub fn smoothstep(a: f32, b: f32, x: f32) -> f32 {
    let t = ((x - a) / (b - a)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_bounded_continuous_and_deterministic() {
        let mut prev = perlin2(0.0, 0.0, 7);
        for i in 1..2000 {
            let x = i as f32 * 0.013;
            let n = perlin2(x, x * 0.7, 7);
            assert!((-1.5..=1.5).contains(&n), "{n}");
            assert!((n - prev).abs() < 0.1, "jump at {x}");
            prev = n;
            assert_eq!(n, perlin2(x, x * 0.7, 7));
            let r = ridged2(x * 100.0, 3.0, 500.0, 4, 1);
            assert!((0.0..=1.0).contains(&r));
        }
        assert_eq!(perlin2(3.0, 5.0, 1), 0.0, "zero on lattice points");
    }

    #[test]
    fn fbm_spans_its_range() {
        let (mut lo, mut hi) = (f32::MAX, f32::MIN);
        for i in 0..4000 {
            let v = fbm2(i as f32 * 37.0, i as f32 * 11.0, 1000.0, 4, 3);
            lo = lo.min(v);
            hi = hi.max(v);
        }
        assert!(lo < -0.4 && hi > 0.4, "{lo}..{hi}");
    }

    #[test]
    fn perlin_gradient_matches_finite_differences() {
        for i in 0..500 {
            let (x, z) = (i as f32 * 0.137 + 0.01, i as f32 * 0.071 - 3.3);
            let (n, nx, nz) = perlin2_d(x, z, 9);
            assert_eq!(n, perlin2(x, z, 9));
            let e = 1e-3;
            let fx = (perlin2(x + e, z, 9) - perlin2(x - e, z, 9)) / (2.0 * e);
            let fz = (perlin2(x, z + e, 9) - perlin2(x, z - e, 9)) / (2.0 * e);
            assert!(
                (nx - fx).abs() < 0.02 && (nz - fz).abs() < 0.02,
                "{nx} {fx} {nz} {fz}"
            );
        }
    }

    #[test]
    fn eroded_is_bounded_and_deterministic() {
        for i in 0..2000 {
            let (x, z) = (i as f32 * 41.0, i as f32 * -17.0);
            let v = eroded2(x, z, 1400.0, 6, 1.0, 5);
            assert!((-1.2..=1.2).contains(&v), "{v}");
            assert_eq!(v, eroded2(x, z, 1400.0, 6, 1.0, 5));
        }
    }
}
