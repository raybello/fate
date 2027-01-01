//! The material step of the asset import flow (FATE-128, run by `fate-tools
//! mesh-opt`): every material with a metal-roughness texture gets that
//! texture folded into its scalar factors.
//!
//! The engine's lit shader reads a material's base colour texture and its
//! scalar `metallicFactor` and `roughnessFactor`; it never samples the
//! metal-roughness texture. The Codex + TRELLIS.2 models leave both factors
//! at glTF's default of 1 and put the real values in that texture (blue:
//! metal, green: roughness). Read as they were, every such model was fully
//! metallic in the game: no diffuse light at all, so near black where the
//! Blender preview (which samples the texture) looked right.
//!
//! So per material with a metal-roughness texture:
//!
//! - `roughnessFactor` becomes factor × the texture's mean green;
//! - `metallicFactor` becomes factor × the texture's mean blue, at most
//!   `max_texture_metallic` (`data/asset_budgets.ron`): TRELLIS.2 paints
//!   metal onto rust, stone and wood that is not metal;
//! - its base colour image, when its mean luminance (linear light) is under
//!   `min_base_albedo`, is scaled in linear light up to it, by at most
//!   `max_albedo_lift`, and re-encoded (JPEG quality 85, as the pipeline writes them; PNG stays PNG): the
//!   TRELLIS.2 albedos are about half as bright as the stone and rust they
//!   show;
//! - `extras.fate_material` records the version, both means and the lift,
//!   so a second run changes nothing and `asset-check` can ask for a run.
//!
//! The image encoder (the `image` crate) is fate-tools only; the game never
//! links it.
//!
//! Textures, nodes (`COL_*`, `ANCHOR_*`), meshes and every other material
//! stay as they were. A material without the texture (the vehicle pack's,
//! which set their factors) is not touched.

use serde_json::{Value, json};

use crate::mesh_opt::{chunks, write_glb};

/// Bumped when the bake's output changes, so `asset-check` asks for a re-run.
pub const VERSION: u64 = 2;

/// Whether material `m` of `doc` has a metal-roughness texture to bake.
pub fn needs_bake(doc: &Value, m: usize) -> bool {
    doc["materials"][m]["pbrMetallicRoughness"]
        .get("metallicRoughnessTexture")
        .is_some()
}

/// Whether material `m` of `doc` has been baked by this version.
pub fn baked(doc: &Value, m: usize) -> bool {
    doc["materials"][m]["extras"]["fate_material"]["version"].as_u64() == Some(VERSION)
}

/// The bake's limits (`data/asset_budgets.ron`, `mesh_opt`).
#[derive(Clone, Copy, Debug)]
pub struct BakeRules {
    /// The most metal a metal-roughness texture bakes into its factor.
    pub max_texture_metallic: f32,
    /// Base colour images darker than this mean luminance (linear) are
    /// lifted to it.
    pub min_base_albedo: f32,
    /// The largest lift.
    pub max_albedo_lift: f32,
}

/// The bytes of buffer view `v`.
fn view_bytes<'a>(doc: &Value, bin: &'a [u8], v: usize) -> Result<&'a [u8], String> {
    let view = &doc["bufferViews"][v];
    let off = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    let len = view["byteLength"].as_u64().ok_or("view without a length")? as usize;
    bin.get(off..off + len)
        .ok_or_else(|| "a view outside the binary chunk".to_string())
}

/// The mean of each RGBA channel of image `i`, 0 to 1.
fn image_means(doc: &Value, bin: &[u8], i: usize) -> Result<[f64; 4], String> {
    let (_, _, rgba) = decode(doc, bin, i)?;
    let n = (rgba.len() / 4).max(1) as f64;
    let mut sum = [0u64; 4];
    for px in rgba.as_chunks::<4>().0 {
        for c in 0..4 {
            sum[c] += u64::from(px[c]);
        }
    }
    Ok(sum.map(|s| s as f64 / n / 255.0))
}

/// Image `i` decoded: width, height and RGBA bytes.
fn decode(doc: &Value, bin: &[u8], i: usize) -> Result<(u32, u32, Vec<u8>), String> {
    let img = &doc["images"][i];
    let view =
        &doc["bufferViews"][img["bufferView"].as_u64().ok_or("image without a view")? as usize];
    let off = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    let len = view["byteLength"].as_u64().ok_or("view without a length")? as usize;
    let data = bin
        .get(off..off + len)
        .ok_or("image view outside the binary chunk")?;
    match img["mimeType"].as_str() {
        Some("image/jpeg") => {
            use zune_jpeg::zune_core::bytestream::ZCursor;
            use zune_jpeg::zune_core::colorspace::ColorSpace;
            use zune_jpeg::zune_core::options::DecoderOptions;
            let o = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
            let mut dec = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), o);
            let px = dec.decode().map_err(|e| format!("image {i}: {e:?}"))?;
            let (w, h) = dec.dimensions().ok_or("jpeg without dimensions")?;
            Ok((w as u32, h as u32, px))
        }
        Some("image/png") => {
            let mut dec = png::Decoder::new(std::io::Cursor::new(data));
            dec.set_transformations(png::Transformations::EXPAND | png::Transformations::STRIP_16);
            let mut r = dec.read_info().map_err(|e| format!("image {i}: {e}"))?;
            let mut buf = vec![0; r.output_buffer_size().ok_or("png too large")?];
            let info = r
                .next_frame(&mut buf)
                .map_err(|e| format!("image {i}: {e}"))?;
            let ch = info.color_type.samples();
            let (w, h) = (info.width, info.height);
            let px = buf[..info.buffer_size()]
                .chunks(ch)
                .flat_map(|p| match ch {
                    1 => [p[0], p[0], p[0], 255],
                    2 => [p[0], p[0], p[0], p[1]],
                    3 => [p[0], p[1], p[2], 255],
                    _ => [p[0], p[1], p[2], p[3]],
                })
                .collect();
            Ok((w, h, px))
        }
        other => Err(format!("image {i}: {other:?} is not supported")),
    }
}

fn srgb_to_linear(c: u8) -> f64 {
    let c = f64::from(c) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb(c: f64) -> u8 {
    let c = c.clamp(0.0, 1.0);
    let s = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (s * 255.0).round() as u8
}

/// Lifts image `i` to `rules.min_base_albedo` mean luminance (linear) if it
/// is darker, by at most `rules.max_albedo_lift`: the new encoded bytes and
/// the lift, or `None` when it is bright enough.
fn lift(
    doc: &Value,
    bin: &[u8],
    i: usize,
    rules: &BakeRules,
) -> Result<Option<(Vec<u8>, f64)>, String> {
    let (w, h, rgba) = decode(doc, bin, i)?;
    let lut: Vec<f64> = (0..=255u8).map(srgb_to_linear).collect();
    let n = (rgba.len() / 4).max(1) as f64;
    let lum: f64 = rgba
        .as_chunks::<4>()
        .0
        .iter()
        .map(|p| {
            0.2126 * lut[p[0] as usize] + 0.7152 * lut[p[1] as usize] + 0.0722 * lut[p[2] as usize]
        })
        .sum::<f64>()
        / n;
    let k =
        (f64::from(rules.min_base_albedo) / lum.max(1e-4)).min(f64::from(rules.max_albedo_lift));
    if k <= 1.01 {
        return Ok(None);
    }
    Ok(Some((scaled(doc, w, h, rgba, i, k)?, k)))
}

/// Image `i`'s pixels `rgba` scaled by `k` in linear light and encoded as
/// the image was (JPEG quality 85 or PNG).
fn scaled(
    doc: &Value,
    w: u32,
    h: u32,
    mut rgba: Vec<u8>,
    i: usize,
    k: f64,
) -> Result<Vec<u8>, String> {
    let lut: Vec<f64> = (0..=255u8).map(srgb_to_linear).collect();
    for p in rgba.as_chunks_mut::<4>().0 {
        for c in &mut p[..3] {
            *c = linear_to_srgb(lut[*c as usize] * k);
        }
    }
    let mut out = Vec::new();
    match doc["images"][i]["mimeType"].as_str() {
        Some("image/jpeg") => {
            let rgb: Vec<u8> = rgba
                .as_chunks::<4>()
                .0
                .iter()
                .flat_map(|p| [p[0], p[1], p[2]])
                .collect();
            image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
                .encode(&rgb, w, h, image::ExtendedColorType::Rgb8)
                .map_err(|e| format!("image {i}: {e}"))?;
        }
        _ => {
            let mut enc = png::Encoder::new(&mut out, w, h);
            enc.set_color(png::ColorType::Rgba);
            enc.set_depth(png::BitDepth::Eight);
            let mut wr = enc.write_header().map_err(|e| format!("image {i}: {e}"))?;
            wr.write_image_data(&rgba)
                .map_err(|e| format!("image {i}: {e}"))?;
        }
    }
    Ok(out)
}

/// The binary chunk rebuilt with some buffer views' bytes replaced: every
/// view in order, each at a 4-byte boundary, offsets and the buffer length
/// updated.
fn repack(doc: &mut Value, bin: &[u8], replace: &[(usize, Vec<u8>)]) -> Result<Vec<u8>, String> {
    let n = doc["bufferViews"].as_array().map_or(0, Vec::len);
    let mut out = Vec::with_capacity(bin.len());
    for v in 0..n {
        let data = match replace.iter().find(|(r, _)| *r == v) {
            Some((_, d)) => d.clone(),
            None => view_bytes(doc, bin, v)?.to_vec(),
        };
        while !out.len().is_multiple_of(4) {
            out.push(0);
        }
        let view = &mut doc["bufferViews"][v];
        view["byteOffset"] = json!(out.len());
        view["byteLength"] = json!(data.len());
        out.extend_from_slice(&data);
    }
    doc["buffers"][0]["byteLength"] = json!(out.len());
    Ok(out)
}

/// Bakes every material of a glb that needs it ([`needs_bake`] and not
/// [`baked`]). Returns the glb unchanged when nothing needs it.
pub fn bake(bytes: &[u8], rules: &BakeRules) -> Result<Vec<u8>, String> {
    let (mut doc, bin) = chunks(bytes)?;
    let n = doc["materials"].as_array().map_or(0, Vec::len);
    let mut changed = false;
    let mut lifted: Vec<(usize, Vec<u8>, f64)> = Vec::new();
    for m in 0..n {
        if !needs_bake(&doc, m) || baked(&doc, m) {
            continue;
        }
        // Version 1 baked the factors already; only the lift is new.
        let had = doc["materials"][m]["extras"]["fate_material"].clone();
        let (metal, rough) = if had["version"].as_u64() == Some(1) {
            (
                had["metal_mean"].as_f64().unwrap_or(0.0),
                had["rough_mean"].as_f64().unwrap_or(1.0),
            )
        } else {
            let pbr = &doc["materials"][m]["pbrMetallicRoughness"];
            let tex = pbr["metallicRoughnessTexture"]["index"]
                .as_u64()
                .ok_or("a metal-roughness texture without an index")?
                as usize;
            let src = doc["textures"][tex]["source"]
                .as_u64()
                .ok_or("a texture without a source")? as usize;
            let metal_f = pbr["metallicFactor"].as_f64().unwrap_or(1.0);
            let rough_f = pbr["roughnessFactor"].as_f64().unwrap_or(1.0);
            let means = image_means(&doc, &bin, src)?;
            let (rough, metal) = (means[1], means[2]);
            let metallic = (metal_f * metal).min(f64::from(rules.max_texture_metallic));
            let roughness = (rough_f * rough).clamp(0.04, 1.0);
            let pbr = &mut doc["materials"][m]["pbrMetallicRoughness"];
            pbr["metallicFactor"] = json!(round3(metallic));
            pbr["roughnessFactor"] = json!(round3(roughness));
            (metal, rough)
        };
        // The base colour image, lifted once however many materials share it.
        let mut k = 1.0;
        if let Some(tex) =
            doc["materials"][m]["pbrMetallicRoughness"]["baseColorTexture"]["index"].as_u64()
        {
            let src = doc["textures"][tex as usize]["source"]
                .as_u64()
                .ok_or("a texture without a source")? as usize;
            if let Some(l) = lifted.iter().find(|l| l.0 == src) {
                k = l.2;
            } else if let Some((data, lk)) = lift(&doc, &bin, src, rules)? {
                k = lk;
                lifted.push((src, data, lk));
            } else {
                lifted.push((src, Vec::new(), 1.0));
            }
        }
        doc["materials"][m]["extras"]["fate_material"] = json!({
            "version": VERSION,
            "metal_mean": round3(metal),
            "rough_mean": round3(rough),
            "albedo_lift": round3(k),
        });
        changed = true;
    }
    if !changed {
        return Ok(bytes.to_vec());
    }
    let replace: Vec<(usize, Vec<u8>)> = lifted
        .into_iter()
        .filter(|l| !l.1.is_empty())
        .map(|(src, data, _)| {
            let v = doc["images"][src]["bufferView"].as_u64().unwrap_or(0) as usize;
            (v, data)
        })
        .collect();
    let bin = if replace.is_empty() {
        bin
    } else {
        repack(&mut doc, &bin, &replace)?
    };
    Ok(write_glb(&doc, &bin))
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

    const RULES: BakeRules = BakeRules {
        max_texture_metallic: 0.15,
        min_base_albedo: 0.18,
        max_albedo_lift: 2.5,
    };

    fn root() -> std::path::PathBuf {
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// A committed TRELLIS.2 model as TRELLIS.2 wrote its material: no
    /// factors (glTF's default 1, fully metal) and no stamp.
    fn as_trellis_wrote_it(rel: &str) -> Vec<u8> {
        let bytes = std::fs::read(root().join(rel)).expect("the model");
        let (mut doc, bin) = chunks(&bytes).expect("a glb");
        for m in doc["materials"].as_array_mut().expect("materials") {
            let pbr = m["pbrMetallicRoughness"].as_object_mut().expect("pbr");
            pbr.remove("metallicFactor");
            pbr.remove("roughnessFactor");
            if let Some(x) = m.get_mut("extras").and_then(Value::as_object_mut) {
                x.remove("fate_material");
            }
        }
        // The committed base colour is lifted already: darken it back to a
        // TRELLIS.2 albedo.
        let t = doc["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["index"]
            .as_u64()
            .expect("tex") as usize;
        let src = doc["textures"][t]["source"].as_u64().expect("src") as usize;
        let (w, h, px) = decode(&doc, &bin, src).expect("decoded");
        let dark = scaled(&doc, w, h, px, src, 0.4).expect("scaled");
        let v = doc["images"][src]["bufferView"].as_u64().expect("view") as usize;
        let bin = repack(&mut doc, &bin, &[(v, dark)]).expect("repacked");
        write_glb(&doc, &bin)
    }

    #[test]
    fn a_trellis_model_is_no_longer_all_metal() {
        let raw = as_trellis_wrote_it("assets/props/rock_boulder/rock_boulder.glb");
        let out = bake(&raw, &RULES).expect("baked");
        let (a, b) = (chunks(&raw).expect("in").0, chunks(&out).expect("out").0);
        // Only the materials and the lifted image change: every other view's
        // bytes (the geometry, the LODs, the other textures) are the same.
        for k in ["nodes", "meshes", "images", "textures", "accessors"] {
            assert_eq!(a[k], b[k], "{k}");
        }
        let (abin, bbin) = (chunks(&raw).expect("in").1, chunks(&out).expect("out").1);
        let src = |d: &Value| {
            let t = d["materials"][0]["pbrMetallicRoughness"]["baseColorTexture"]["index"]
                .as_u64()
                .expect("tex") as usize;
            d["textures"][t]["source"].as_u64().expect("src") as usize
        };
        let base = b["images"][src(&b)]["bufferView"].as_u64().expect("view") as usize;
        for v in 0..a["bufferViews"].as_array().expect("views").len() {
            if v != base {
                assert_eq!(
                    view_bytes(&a, &abin, v).expect("in"),
                    view_bytes(&b, &bbin, v).expect("out"),
                    "view {v}"
                );
            }
        }
        // The boulder's albedo was dark: lifted, and brighter after.
        let lift = b["materials"][0]["extras"]["fate_material"]["albedo_lift"]
            .as_f64()
            .expect("a lift");
        assert!(lift > 1.0 && lift <= 2.5, "lift {lift}");
        let (m0, m1) = (
            image_means(&a, &abin, src(&a)).expect("before"),
            image_means(&b, &bbin, src(&b)).expect("after"),
        );
        assert!(m1[1] > m0[1] * 1.15, "{m0:?} -> {m1:?}");
        let pbr = &b["materials"][0]["pbrMetallicRoughness"];
        let metal = pbr["metallicFactor"].as_f64().expect("metal");
        let rough = pbr["roughnessFactor"].as_f64().expect("rough");
        assert!(metal <= 0.15, "metallic {metal}");
        assert!(rough > 0.5 && rough <= 1.0, "roughness {rough}");
        assert!(baked(&b, 0));
        // A second run changes nothing.
        assert_eq!(bake(&out, &RULES).expect("again"), out);
    }

    #[test]
    fn vehicle_pack_materials_are_left_alone() {
        let bytes =
            std::fs::read(root().join("assets/vehicles/pickup/pickup.glb")).expect("pickup");
        assert_eq!(bake(&bytes, &RULES).expect("baked"), bytes);
    }
}
