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
//! - `extras.fate_material` records the version and both means, so a second
//!   run changes nothing and `asset-check` can ask for a run.
//!
//! Textures, nodes (`COL_*`, `ANCHOR_*`), meshes and every other material
//! stay as they were. A material without the texture (the vehicle pack's,
//! which set their factors) is not touched.

use serde_json::{Value, json};

use crate::mesh_opt::{chunks, write_glb};

/// Bumped when the bake's output changes, so `asset-check` asks for a re-run.
pub const VERSION: u64 = 1;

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

/// The mean of each RGBA channel of image `i`, 0 to 1.
fn image_means(doc: &Value, bin: &[u8], i: usize) -> Result<[f64; 4], String> {
    let img = &doc["images"][i];
    let view =
        &doc["bufferViews"][img["bufferView"].as_u64().ok_or("image without a view")? as usize];
    let off = view["byteOffset"].as_u64().unwrap_or(0) as usize;
    let len = view["byteLength"].as_u64().ok_or("view without a length")? as usize;
    let data = bin
        .get(off..off + len)
        .ok_or("image view outside the binary chunk")?;
    let rgba = match img["mimeType"].as_str() {
        Some("image/jpeg") => {
            use zune_jpeg::zune_core::bytestream::ZCursor;
            use zune_jpeg::zune_core::colorspace::ColorSpace;
            use zune_jpeg::zune_core::options::DecoderOptions;
            let o = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGBA);
            zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(data), o)
                .decode()
                .map_err(|e| format!("image {i}: {e:?}"))?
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
            buf[..info.buffer_size()]
                .chunks(ch)
                .flat_map(|p| match ch {
                    1 => [p[0], p[0], p[0], 255],
                    2 => [p[0], p[0], p[0], p[1]],
                    3 => [p[0], p[1], p[2], 255],
                    _ => [p[0], p[1], p[2], p[3]],
                })
                .collect()
        }
        other => return Err(format!("image {i}: {other:?} is not supported")),
    };
    let n = (rgba.len() / 4).max(1) as f64;
    let mut sum = [0u64; 4];
    for px in rgba.as_chunks::<4>().0 {
        for c in 0..4 {
            sum[c] += u64::from(px[c]);
        }
    }
    Ok(sum.map(|s| s as f64 / n / 255.0))
}

/// Bakes every material of a glb that needs it ([`needs_bake`] and not
/// [`baked`]). Returns the glb unchanged when nothing needs it.
pub fn bake(bytes: &[u8], max_texture_metallic: f32) -> Result<Vec<u8>, String> {
    let (mut doc, bin) = chunks(bytes)?;
    let n = doc["materials"].as_array().map_or(0, Vec::len);
    let mut changed = false;
    for m in 0..n {
        if !needs_bake(&doc, m) || baked(&doc, m) {
            continue;
        }
        let pbr = &doc["materials"][m]["pbrMetallicRoughness"];
        let tex = pbr["metallicRoughnessTexture"]["index"]
            .as_u64()
            .ok_or("a metal-roughness texture without an index")? as usize;
        let src = doc["textures"][tex]["source"]
            .as_u64()
            .ok_or("a texture without a source")? as usize;
        let metal_f = pbr["metallicFactor"].as_f64().unwrap_or(1.0);
        let rough_f = pbr["roughnessFactor"].as_f64().unwrap_or(1.0);
        let means = image_means(&doc, &bin, src)?;
        let (rough, metal) = (means[1], means[2]);
        let metallic = (metal_f * metal).min(f64::from(max_texture_metallic));
        let roughness = (rough_f * rough).clamp(0.04, 1.0);
        let mat = &mut doc["materials"][m];
        mat["pbrMetallicRoughness"]["metallicFactor"] = json!(round3(metallic));
        mat["pbrMetallicRoughness"]["roughnessFactor"] = json!(round3(roughness));
        mat["extras"]["fate_material"] = json!({
            "version": VERSION,
            "metal_mean": round3(metal),
            "rough_mean": round3(rough),
        });
        changed = true;
    }
    Ok(if changed {
        write_glb(&doc, &bin)
    } else {
        bytes.to_vec()
    })
}

fn round3(v: f64) -> f64 {
    (v * 1000.0).round() / 1000.0
}

#[cfg(test)]
mod tests {
    use super::*;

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
        write_glb(&doc, &bin)
    }

    #[test]
    fn a_trellis_model_is_no_longer_all_metal() {
        let raw = as_trellis_wrote_it("assets/props/rock_boulder/rock_boulder.glb");
        let out = bake(&raw, 0.15).expect("baked");
        let (a, b) = (chunks(&raw).expect("in").0, chunks(&out).expect("out").0);
        // Only the materials change.
        for k in [
            "nodes",
            "meshes",
            "images",
            "textures",
            "accessors",
            "bufferViews",
        ] {
            assert_eq!(a[k], b[k], "{k}");
        }
        let pbr = &b["materials"][0]["pbrMetallicRoughness"];
        let metal = pbr["metallicFactor"].as_f64().expect("metal");
        let rough = pbr["roughnessFactor"].as_f64().expect("rough");
        assert!(metal <= 0.15, "metallic {metal}");
        assert!(rough > 0.5 && rough <= 1.0, "roughness {rough}");
        assert!(baked(&b, 0));
        // A second run changes nothing.
        assert_eq!(bake(&out, 0.15).expect("again"), out);
    }

    #[test]
    fn vehicle_pack_materials_are_left_alone() {
        let bytes =
            std::fs::read(root().join("assets/vehicles/pickup/pickup.glb")).expect("pickup");
        assert_eq!(bake(&bytes, 0.15).expect("baked"), bytes);
    }
}
