//! Textures (FATE-30): RGBA8 images, mip chains, and the procedural terrain
//! material layers.
//!
//! Terrain layers are generated at start-up from the debug colour in
//! `data/materials.ron`, one tileable layer per voxel material, so the
//! stylized flat-ish look needs no texture files: a low-frequency tone
//! variation, a mid-frequency grain and a per-material detail (pebbles,
//! grass streaks, asphalt speckle, rock strata, sand ripples).

use fate_world::{Material, MaterialTable};

/// An RGBA8 image.
#[derive(Clone, Debug, PartialEq)]
pub struct TextureData {
    /// Width in texels.
    pub width: u32,
    /// Height in texels.
    pub height: u32,
    /// Row-major RGBA, 4 bytes per texel.
    pub rgba: Vec<u8>,
    /// Colour data in sRGB (albedo) rather than linear data.
    pub srgb: bool,
}

/// Appends decoded PNG samples `from` to `rgba`.
fn png_rgba(color: png::ColorType, from: &[u8], rgba: &mut Vec<u8>) -> Result<(), String> {
    match color {
        png::ColorType::Rgba => rgba.extend_from_slice(from),
        png::ColorType::Rgb => {
            for c in from.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[c[0], c[1], c[2], 255]);
            }
        }
        png::ColorType::GrayscaleAlpha => {
            for c in from.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[c[0], c[0], c[0], c[1]]);
            }
        }
        png::ColorType::Grayscale => {
            for &g in from {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
        }
        png::ColorType::Indexed => return Err("indexed PNG was not expanded".into()),
    }
    Ok(())
}

/// A PNG being decoded a few rows at a time (FATE-65), to the same texture as
/// [`TextureData::from_png`].
pub struct PngRows {
    reader: png::Reader<std::io::Cursor<Vec<u8>>>,
    out: TextureData,
}

impl PngRows {
    /// Reads the header of `bytes`.
    pub fn new(bytes: Vec<u8>) -> Result<Self, String> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let reader = dec.read_info().map_err(|e| e.to_string())?;
        let info = reader.info();
        if info.interlaced {
            return Err("interlaced PNG".into());
        }
        let (width, height) = (info.width, info.height);
        Ok(Self {
            reader,
            out: TextureData {
                width,
                height,
                rgba: Vec::with_capacity((width * height * 4) as usize),
                srgb: true,
            },
        })
    }

    /// Decodes rows until `slice` is over; the texture once it has them all.
    pub fn step(&mut self, slice: &fate_core::Slice) -> Result<Option<TextureData>, String> {
        let (color, _) = self.reader.output_color_type();
        while let Some(row) = self.reader.next_row().map_err(|e| e.to_string())? {
            png_rgba(color, row.data(), &mut self.out.rgba)?;
            if slice.over() {
                return Ok(None);
            }
        }
        Ok(Some(std::mem::replace(
            &mut self.out,
            TextureData::solid([0; 4]),
        )))
    }
}

impl TextureData {
    /// A 1 × 1 texture of one colour.
    pub fn solid(rgba: [u8; 4]) -> Self {
        Self {
            width: 1,
            height: 1,
            rgba: rgba.to_vec(),
            srgb: true,
        }
    }

    /// Decodes a PNG (8-bit RGB, RGBA, grey or palette).
    pub fn from_png(bytes: &[u8]) -> Result<Self, String> {
        let mut dec = png::Decoder::new(std::io::Cursor::new(bytes));
        dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
        let mut reader = dec.read_info().map_err(|e| e.to_string())?;
        let mut buf = vec![
            0;
            reader
                .output_buffer_size()
                .ok_or("png output size overflows")?
        ];
        let info = reader.next_frame(&mut buf).map_err(|e| e.to_string())?;
        let mut rgba = Vec::with_capacity((info.width * info.height * 4) as usize);
        png_rgba(info.color_type, &buf[..info.buffer_size()], &mut rgba)?;
        Ok(Self {
            width: info.width,
            height: info.height,
            rgba,
            srgb: true,
        })
    }

    /// Decodes a baseline or progressive JPEG to sRGB RGBA (FATE-52: the
    /// GenCraft + TRELLIS.2 pipeline exports JPEG textures, a quarter the
    /// size of PNG at the same resolution). Grey and CMYK images come out
    /// as RGBA too.
    pub fn from_jpeg(bytes: &[u8]) -> Result<Self, String> {
        use zune_jpeg::zune_core::bytestream::ZCursor;
        use zune_jpeg::zune_core::colorspace::ColorSpace;
        use zune_jpeg::zune_core::options::DecoderOptions;
        let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
        let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
        let rgba = dec.decode().map_err(|e| format!("{e:?}"))?;
        let (w, h) = dec.dimensions().ok_or("jpeg has no dimensions")?;
        if rgba.len() != w * h * 4 {
            return Err(format!(
                "jpeg decoded to {} bytes for {w} × {h}",
                rgba.len()
            ));
        }
        Ok(Self {
            width: w as u32,
            height: h as u32,
            rgba,
            srgb: true,
        })
    }

    /// Average colour, as linear RGB (for merged LOD meshes).
    pub fn average_linear(&self) -> [f32; 3] {
        let mut sum = [0f64; 3];
        let n = (self.rgba.len() / 4).max(1) as f64;
        for px in self.rgba.as_chunks::<4>().0 {
            for c in 0..3 {
                sum[c] += f64::from(srgb_to_linear(px[c]));
            }
        }
        sum.map(|s| (s / n) as f32)
    }
}

/// sRGB byte to linear.
pub fn srgb_to_linear(c: u8) -> f32 {
    let c = f32::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// Linear to sRGB byte.
pub fn linear_to_srgb(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0 + 0.5) as u8
}

/// [`srgb_to_linear`] for every byte (FATE-131: the mip builder's `powf`
/// per channel per texel cost about 45 ms a megatexel natively).
fn srgb_decode_table() -> &'static [f32; 256] {
    static T: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    T.get_or_init(|| std::array::from_fn(|i| srgb_to_linear(i as u8)))
}

/// For each output byte `o` in 1..=255, the smallest linear value that
/// [`linear_to_srgb`] maps to `o` or above: the function is non-decreasing,
/// so each threshold is found by bisecting over the bit patterns of the
/// floats in 0..=1, and a lookup then reproduces it exactly.
fn srgb_encode_thresholds() -> &'static [f32; 255] {
    static T: std::sync::OnceLock<[f32; 255]> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        std::array::from_fn(|i| {
            let o = (i + 1) as u8;
            let (mut lo, mut hi) = (0u32, 1.0f32.to_bits());
            while lo < hi {
                let mid = lo + (hi - lo) / 2;
                if linear_to_srgb(f32::from_bits(mid)) >= o {
                    hi = mid;
                } else {
                    lo = mid + 1;
                }
            }
            f32::from_bits(lo)
        })
    })
}

/// [`linear_to_srgb`] by lookup: the same byte for every input.
#[inline]
fn linear_to_srgb_fast(c: f32) -> u8 {
    let c = c.clamp(0.0, 1.0);
    srgb_encode_thresholds().partition_point(|t| *t <= c) as u8
}

/// The mip chain of a square power-of-two image, level 0 first, each level a
/// 2 × 2 box filter of the one above (in linear space for sRGB data).
pub fn mip_chain(t: &TextureData) -> Vec<Vec<u8>> {
    let mut levels = vec![t.rgba.clone()];
    let (mut w, mut h) = (t.width, t.height);
    while w > 1 || h > 1 {
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let src = levels.last().expect("level 0 exists");
        let mut dst = Vec::with_capacity((nw * nh * 4) as usize);
        mip_rows(src, w, h, t.srgb, 0..nh, &mut dst);
        levels.push(dst);
        (w, h) = (nw, nh);
    }
    levels
}

/// Appends rows `rows` of the mip level below `src` (`w` × `h`) to `dst`: the
/// 2 × 2 box filter [`mip_chain`] uses, so a level can be built a band at a
/// time with the same pixels (FATE-124).
pub fn mip_rows(
    src: &[u8],
    w: u32,
    h: u32,
    srgb: bool,
    rows: std::ops::Range<u32>,
    dst: &mut Vec<u8>,
) {
    let nw = (w / 2).max(1);
    let decode = srgb_decode_table();
    for y in rows {
        for x in 0..nw {
            for c in 0..4 {
                let mut acc = 0.0f32;
                for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                    let sx = (x * 2 + dx).min(w - 1);
                    let sy = (y * 2 + dy).min(h - 1);
                    let v = src[((sy * w + sx) * 4 + c) as usize];
                    acc += if srgb && c < 3 {
                        decode[v as usize]
                    } else {
                        f32::from(v) / 255.0
                    };
                }
                acc *= 0.25;
                dst.push(if srgb && c < 3 {
                    linear_to_srgb_fast(acc)
                } else {
                    (acc * 255.0 + 0.5) as u8
                });
            }
        }
    }
}

fn hash2(x: i32, y: i32, seed: u32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343)
        ^ (y as u32).wrapping_mul(0xd816_3841)
        ^ seed.wrapping_mul(0xcb1a_b31f);
    h = (h ^ (h >> 13)).wrapping_mul(0x5bd1_e995);
    h ^= h >> 15;
    (h & 0x00ff_ffff) as f32 / 16_777_215.0
}

/// Tileable value noise with `period` cells across the texture, 0..1.
fn value_noise(u: f32, v: f32, period: i32, seed: u32) -> f32 {
    let (x, y) = (u * period as f32, v * period as f32);
    let (x0, y0) = (x.floor() as i32, y.floor() as i32);
    let (fx, fy) = (x - x0 as f32, y - y0 as f32);
    let s = |t: f32| t * t * (3.0 - 2.0 * t);
    let at = |i: i32, j: i32| hash2(i.rem_euclid(period), j.rem_euclid(period), seed);
    let a = at(x0, y0) + (at(x0 + 1, y0) - at(x0, y0)) * s(fx);
    let b = at(x0, y0 + 1) + (at(x0 + 1, y0 + 1) - at(x0, y0 + 1)) * s(fx);
    a + (b - a) * s(fy)
}

fn fbm(u: f32, v: f32, period: i32, octaves: u32, seed: u32) -> f32 {
    let (mut sum, mut amp, mut norm, mut p) = (0.0, 0.5, 0.0, period);
    for o in 0..octaves {
        sum += value_noise(u, v, p, seed.wrapping_add(o * 101)) * amp;
        norm += amp;
        amp *= 0.5;
        p *= 2;
    }
    sum / norm
}

/// Per-material look: (tone variation, grain, detail kind).
fn style(m: Material) -> (f32, f32, u8) {
    match m {
        Material::Grass => (0.30, 0.18, 1),
        Material::Asphalt => (0.18, 0.30, 2),
        Material::Rock | Material::OreIron | Material::OreCopper | Material::RareEarth => {
            (0.25, 0.20, 3)
        }
        Material::OreBauxite => (0.25, 0.20, 3),
        Material::Sand | Material::SilicaSand => (0.12, 0.10, 4),
        Material::Concrete => (0.10, 0.14, 2),
        Material::Mud | Material::LithiumBrine => (0.20, 0.08, 0),
        _ => (0.22, 0.16, 0),
    }
}

fn base_colour(m: Material) -> (f32, f32, f32) {
    MaterialTable::builtin()
        .get(m)
        .or_else(|| MaterialTable::builtin().get(Material::Dirt))
        .map_or((0.5, 0.5, 0.5), |p| p.colour)
}

/// One terrain layer for `m`, `size` × `size`, tileable, sRGB.
pub fn terrain_layer(m: Material, size: u32) -> TextureData {
    let mut rgba = Vec::with_capacity((size * size * 4) as usize);
    terrain_layer_rows(m, size, 0..size, &mut rgba);
    TextureData {
        width: size,
        height: size,
        rgba,
        srgb: true,
    }
}

/// `m`'s flat base colour as a `size` × `size` layer: a stand-in while the
/// detailed layer is built a band at a time (FATE-124, web).
pub fn terrain_layer_flat(m: Material, size: u32) -> TextureData {
    let b = base_colour(m);
    let px = [
        linear_to_srgb(b.0),
        linear_to_srgb(b.1),
        linear_to_srgb(b.2),
        255,
    ];
    TextureData {
        width: size,
        height: size,
        rgba: px.repeat((size * size) as usize),
        srgb: true,
    }
}

/// Appends rows `rows` of [`terrain_layer`]`(m, size)` to `out`, so a layer
/// can be built a band at a time with the same pixels (FATE-124).
pub fn terrain_layer_rows(m: Material, size: u32, rows: std::ops::Range<u32>, rgba: &mut Vec<u8>) {
    layer_rows(m, size, rows, rgba, linear_to_srgb_fast);
}

/// [`terrain_layer_rows`] with `encode` turning linear values into sRGB
/// bytes.
fn layer_rows(
    m: Material,
    size: u32,
    rows: std::ops::Range<u32>,
    rgba: &mut Vec<u8>,
    encode: fn(f32) -> u8,
) {
    let base = base_colour(m);
    let (tone, grain, detail) = style(m);
    let seed = m as u32 * 7919 + 13;
    for y in rows {
        for x in 0..size {
            let (u, v) = (x as f32 / size as f32, y as f32 / size as f32);
            let lo = fbm(u, v, 4, 3, seed) - 0.5;
            let mid = fbm(u, v, 32, 2, seed ^ 0x55) - 0.5;
            let mut k = 1.0 + lo * tone * 2.0 + mid * grain * 2.0;
            let mut hue = [0.0f32; 3];
            match detail {
                // Pebbles: sparse bright and dark cells.
                0 => {
                    let p = value_noise(u, v, 96, seed ^ 0xa1);
                    if p > 0.8 {
                        k *= 1.18;
                    } else if p < 0.12 {
                        k *= 0.82;
                    }
                }
                // Grass: vertical streaks and a yellow-green hue shift.
                1 => {
                    let s = value_noise(u, v, 128, seed ^ 0xb2) - 0.5;
                    k *= 1.0 + s * 0.22;
                    let h = fbm(u, v, 8, 2, seed ^ 0x77) - 0.5;
                    hue = [h * 0.10, h * 0.04, -h * 0.05];
                }
                // Asphalt and concrete: fine speckle.
                2 => {
                    let p = hash2(x as i32, y as i32, seed);
                    k *= 0.9 + p * 0.2;
                }
                // Rock: strata bands.
                3 => {
                    let w = fbm(u, v, 8, 2, seed ^ 0x31);
                    let band = ((v * 12.0 + w * 3.0) * std::f32::consts::TAU).sin();
                    k *= 1.0 + band * 0.08;
                }
                // Sand: ripples.
                _ => {
                    let w = fbm(u, v, 4, 2, seed ^ 0x13);
                    let r = ((u * 24.0 + v * 6.0 + w * 2.0) * std::f32::consts::TAU).sin();
                    k *= 1.0 + r * 0.05;
                }
            }
            let c = [base.0, base.1, base.2];
            for (i, ch) in c.iter().enumerate() {
                // By lookup (FATE-131: `powf` per channel per texel was the
                // web dig scene's largest cost while the layers built): the
                // same byte as `linear_to_srgb`.
                rgba.push(encode((ch + hue[i]).max(0.0) * k));
            }
            rgba.push(255);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A PNG decoded in rows (FATE-65) is the PNG decoded whole.
    #[test]
    fn png_rows_match_the_whole() {
        let (w, h) = (7u32, 5u32);
        for (color, n) in [
            (png::ColorType::Rgba, 4),
            (png::ColorType::Rgb, 3),
            (png::ColorType::GrayscaleAlpha, 2),
            (png::ColorType::Grayscale, 1),
        ] {
            let px: Vec<u8> = (0..w * h * n).map(|i| (i * 37 % 251) as u8).collect();
            let mut file = Vec::new();
            let mut enc = png::Encoder::new(&mut file, w, h);
            enc.set_color(color);
            let mut wr = enc.write_header().expect("header");
            wr.write_image_data(&px).expect("data");
            wr.finish().expect("end");
            let whole = TextureData::from_png(&file).expect("decodes");
            let over = fate_core::Slice::until(|| 1.0, 0.0);
            let mut rows = PngRows::new(file).expect("header");
            let mut calls = 0;
            let got = loop {
                calls += 1;
                if let Some(t) = rows.step(&over).expect("decodes") {
                    break t;
                }
            };
            assert_eq!(calls, h + 1, "a row a call");
            assert_eq!((got.width, got.height), (w, h));
            assert!(
                got.rgba == whole.rgba && got.srgb == whole.srgb,
                "{color:?}"
            );
        }
    }

    #[test]
    fn layers_built_in_bands_match_the_whole() {
        for m in [
            Material::Grass,
            Material::Asphalt,
            Material::Rock,
            Material::Sand,
        ] {
            let whole = terrain_layer(m, 48);
            let mut bands = Vec::new();
            for y0 in (0..48).step_by(7) {
                terrain_layer_rows(m, 48, y0..(y0 + 7).min(48), &mut bands);
            }
            assert_eq!(bands, whole.rgba, "{m:?}");
        }
    }

    /// FATE-124: the web builds each mip level a band of rows at a time;
    /// the result is `mip_chain`'s, byte for byte.
    #[test]
    fn mip_levels_built_in_bands_match_the_chain() {
        let t = terrain_layer(Material::Grass, 64);
        let chain = mip_chain(&t);
        let mut levels = vec![t.rgba.clone()];
        let mut w = 64;
        while w > 1 {
            let nw = w / 2;
            let mut dst = Vec::new();
            for y0 in (0..nw).step_by(3) {
                mip_rows(
                    levels.last().unwrap(),
                    w,
                    w,
                    true,
                    y0..(y0 + 3).min(nw),
                    &mut dst,
                );
            }
            levels.push(dst);
            w = nw;
        }
        assert_eq!(levels, chain);
    }

    #[test]
    fn layers_tile_seamlessly() {
        let t = terrain_layer(Material::Rock, 64);
        let px = |x: u32, y: u32| {
            let i = ((y * 64 + x) * 4) as usize;
            [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2]]
        };
        // Opposite edges differ about as much as neighbours do.
        let diff = |a: [u8; 3], b: [u8; 3]| {
            a.iter()
                .zip(b)
                .map(|(x, y)| i32::from(*x).abs_diff(i32::from(y)))
                .max()
                .unwrap()
        };
        let mut worst = 0;
        for k in 0..64 {
            worst = worst.max(diff(px(0, k), px(63, k)));
            worst = worst.max(diff(px(k, 0), px(k, 63)));
        }
        assert!(worst < 40, "edge jump {worst}");
    }

    #[test]
    fn layers_average_close_to_the_material_colour() {
        for m in [
            Material::Grass,
            Material::Asphalt,
            Material::Sand,
            Material::Dirt,
        ] {
            let t = terrain_layer(m, 64);
            let avg = t.average_linear();
            let want = MaterialTable::builtin().get(m).unwrap().colour;
            for (a, w) in avg.iter().zip([want.0, want.1, want.2]) {
                assert!((a - w).abs() < 0.08, "{m:?}: {avg:?} vs {want:?}");
            }
        }
    }

    #[test]
    fn the_srgb_tables_match_the_functions_exactly() {
        for v in 0..=255u8 {
            assert_eq!(
                srgb_decode_table()[v as usize].to_bits(),
                srgb_to_linear(v).to_bits()
            );
        }
        // Every float the mip builder can produce (sums of four table
        // values, over four), and a dense sweep of the unit interval.
        let t = srgb_decode_table();
        for a in 0..256 {
            for b in (0..256).step_by(5) {
                let c = (t[a] + t[b] + t[(a + b) / 2] + t[255 - a]) * 0.25;
                assert_eq!(linear_to_srgb_fast(c), linear_to_srgb(c), "{c}");
            }
        }
        for k in 0..=1_000_000u32 {
            let c = k as f32 / 1_000_000.0;
            assert_eq!(linear_to_srgb_fast(c), linear_to_srgb(c), "{c}");
        }
        for c in [-1.0f32, 0.0, 0.003_130_8, 1.0, 2.0] {
            assert_eq!(linear_to_srgb_fast(c), linear_to_srgb(c), "{c}");
        }
    }

    #[test]
    fn mip_chains_end_at_one_texel() {
        let t = terrain_layer(Material::Dirt, 32);
        let mips = mip_chain(&t);
        assert_eq!(mips.len(), 6);
        assert_eq!(mips[5].len(), 4);
        // A solid texture stays the same colour down the chain.
        let s = TextureData {
            width: 4,
            height: 4,
            rgba: [90u8, 120, 200, 255].repeat(16),
            srgb: true,
        };
        for level in mip_chain(&s) {
            assert_eq!(&level[..4], &[90, 120, 200, 255]);
        }
    }

    #[test]
    fn terrain_layers_by_lookup_match_powf() {
        for m in [
            Material::Grass,
            Material::Dirt,
            Material::Rock,
            Material::Sand,
            Material::Asphalt,
            Material::Concrete,
            Material::Mud,
            Material::OreIron,
        ] {
            let (mut a, mut b) = (Vec::new(), Vec::new());
            layer_rows(m, 128, 0..128, &mut a, linear_to_srgb_fast);
            layer_rows(m, 128, 0..128, &mut b, linear_to_srgb);
            assert_eq!(a, b, "{m:?}");
        }
    }

    #[test]
    fn srgb_round_trips() {
        for v in [0u8, 1, 10, 64, 128, 200, 255] {
            assert_eq!(linear_to_srgb(srgb_to_linear(v)), v);
        }
    }
}
