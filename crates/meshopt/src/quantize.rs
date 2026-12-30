//! Compact attributes for glTF's `KHR_mesh_quantization`.
//!
//! Normals become normalised signed bytes (`BYTE`, normalised, padded to
//! four bytes per vertex as glTF's alignment rule needs), and texture
//! coordinates normalised unsigned shorts (`UNSIGNED_SHORT`, normalised),
//! which hold values in 0..1 only. Positions stay `f32` (decision on
//! FATE-127: quantising them would need a dequantisation transform in the
//! node tree that moving parts rely on).
//!
//! A normal decodes as `max(b / 127, -1)` and a UV as `s / 65535`, the
//! glTF rule for normalised integers. The round trip errors are at most
//! about 0.008 per normal component and 1 / 131070 per UV coordinate.

/// `v` in −1..1 as a normalised signed byte.
pub fn snorm8(v: f32) -> i8 {
    (v.clamp(-1.0, 1.0) * 127.0).round() as i8
}

/// A normalised signed byte back as a float, by the glTF rule.
pub fn snorm8_decode(b: i8) -> f32 {
    (b as f32 / 127.0).max(-1.0)
}

/// `v` in 0..1 as a normalised unsigned short.
pub fn unorm16(v: f32) -> u16 {
    (v.clamp(0.0, 1.0) * 65535.0).round() as u16
}

/// A normalised unsigned short back as a float.
pub fn unorm16_decode(s: u16) -> f32 {
    s as f32 / 65535.0
}

/// A unit normal as four bytes (the fourth is padding, 0).
pub fn normal_i8x4(n: [f32; 3]) -> [i8; 4] {
    let l = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
    let n = if l > 1e-12 {
        [n[0] / l, n[1] / l, n[2] / l]
    } else {
        [0.0, 0.0, 1.0]
    };
    [snorm8(n[0]), snorm8(n[1]), snorm8(n[2]), 0]
}

/// Whether every UV lies in 0..1, so it fits a normalised unsigned short
/// without a texture transform. A mesh that fails keeps `f32` UVs.
pub fn uvs_fit_unorm(uvs: &[[f32; 2]]) -> bool {
    uvs.iter()
        .flatten()
        .all(|c| c.is_finite() && (0.0..=1.0).contains(c))
}

/// UVs as normalised unsigned shorts.
pub fn uv_u16x2(uv: [f32; 2]) -> [u16; 2] {
    [unorm16(uv[0]), unorm16(uv[1])]
}

/// Indices as `u16` when every one fits (vertex count up to 65 536).
pub fn indices_u16(indices: &[u32]) -> Option<Vec<u16>> {
    indices.iter().map(|&i| u16::try_from(i).ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normals_round_trip_within_a_byte_step() {
        for k in 0..200 {
            let a = k as f32 * 0.37;
            let b = k as f32 * 0.11;
            let n = [a.cos() * b.sin(), b.cos(), a.sin() * b.sin()];
            let q = normal_i8x4(n);
            assert_eq!(q[3], 0);
            for c in 0..3 {
                assert!((snorm8_decode(q[c]) - n[c]).abs() <= 0.5 / 127.0 + 1e-6);
            }
        }
        assert_eq!(snorm8_decode(-128), -1.0);
        assert_eq!(normal_i8x4([0.0; 3]), [0, 0, 127, 0]);
    }

    #[test]
    fn uvs_round_trip_and_out_of_range_ones_are_refused() {
        for k in 0..=1000 {
            let v = k as f32 / 1000.0;
            assert!((unorm16_decode(unorm16(v)) - v).abs() <= 0.5 / 65535.0 + 1e-7);
        }
        assert!(uvs_fit_unorm(&[[0.0, 1.0], [0.5, 0.25]]));
        assert!(!uvs_fit_unorm(&[[0.0, 1.01]]));
        assert!(!uvs_fit_unorm(&[[f32::NAN, 0.0]]));
    }

    #[test]
    fn indices_shrink_only_when_they_fit() {
        assert_eq!(indices_u16(&[0, 65535]), Some(vec![0, 65535]));
        assert_eq!(indices_u16(&[0, 65536]), None);
    }
}
