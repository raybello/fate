//! Drawable glTF models (FATE-30): every mesh node of a glb with its normals,
//! UVs and material, and the PNG base-colour textures, for the part meshes
//! of FATE-95.
//!
//! Collision hulls (`COL_*`) and anchors (`ANCHOR_*`) are skipped; the sim
//! reads those itself (`fate_sim::vehicle::Model`).

use std::collections::BTreeMap;

use fate_core::Mat4;

use crate::{MaterialDesc, MeshData, TextureData};

/// One drawable node.
#[derive(Clone, Debug, PartialEq)]
pub struct GlbNode {
    /// Pose in model space.
    pub world: Mat4,
    /// One mesh per primitive, in node-local space, with its material index.
    pub primitives: Vec<(MeshData, Option<usize>)>,
}

/// One glTF material.
#[derive(Clone, Debug, PartialEq)]
pub struct GlbMaterial {
    /// Name, if any.
    pub name: String,
    /// Factors (the texture, if any, multiplies the base colour).
    pub desc: MaterialDesc,
    /// Base-colour texture index into [`GlbModel::textures`].
    pub texture: Option<usize>,
}

/// A loaded glb.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlbModel {
    /// Drawable nodes by name.
    pub nodes: BTreeMap<String, GlbNode>,
    /// Materials, by glTF index.
    pub materials: Vec<GlbMaterial>,
    /// Decoded textures, by glTF image index.
    pub textures: Vec<TextureData>,
}

impl GlbModel {
    /// Parses a self-contained glb. Nodes named `COL_*` or `ANCHOR_*` are
    /// left out.
    pub fn parse(bytes: &[u8]) -> Result<Self, String> {
        let (mut out, images) = Self::parse_parts(bytes)?;
        for (i, image) in images.iter().enumerate() {
            out.textures
                .push(image.decode().map_err(|e| format!("image {i}: {e}"))?);
        }
        Ok(out)
    }

    /// The model without its textures, and its images still encoded (in
    /// glTF image order), for a caller that decodes them later or a few at a
    /// time ([`GlbPrep`]).
    fn parse_parts(bytes: &[u8]) -> Result<(Self, Vec<EncodedImage>), String> {
        let g = gltf::Gltf::from_slice(bytes).map_err(|e| e.to_string())?;
        let blob = g.blob.as_deref().unwrap_or(&[]);
        let mut out = GlbModel::default();
        let mut images = Vec::new();
        for img in g.document.images() {
            let (data, mime) = match img.source() {
                gltf::image::Source::View { view, mime_type } => {
                    let start = view.offset();
                    let data = blob
                        .get(start..start + view.length())
                        .ok_or("image view is outside the binary chunk")?;
                    (data, mime_type)
                }
                gltf::image::Source::Uri { .. } => {
                    return Err("external image URIs are not supported".into());
                }
            };
            // PNG (the vehicle pack) and JPEG (the GenCraft + TRELLIS.2
            // pipeline, FATE-52).
            let jpeg = match mime {
                "image/png" => false,
                "image/jpeg" => true,
                other => return Err(format!("image {}: {other} is not supported", img.index())),
            };
            images.push(EncodedImage {
                jpeg,
                data: data.to_vec(),
            });
        }
        for m in g.document.materials() {
            let pbr = m.pbr_metallic_roughness();
            let tex = pbr
                .base_color_texture()
                .map(|t| t.texture().source().index());
            out.materials.push(GlbMaterial {
                name: m.name().unwrap_or_default().to_string(),
                desc: MaterialDesc {
                    base_color: pbr.base_color_factor(),
                    roughness: pbr.roughness_factor(),
                    metallic: pbr.metallic_factor(),
                    emissive: m.emissive_factor(),
                    ..MaterialDesc::default()
                },
                texture: tex,
            });
        }
        let scene = g
            .document
            .default_scene()
            .or_else(|| g.document.scenes().next())
            .ok_or("no scene")?;
        let mut stack: Vec<(gltf::Node<'_>, Mat4)> =
            scene.nodes().map(|n| (n, Mat4::IDENTITY)).collect();
        while let Some((node, parent)) = stack.pop() {
            let world = parent * Mat4::from_cols_array_2d(&node.transform().matrix());
            for c in node.children() {
                stack.push((c, world));
            }
            let name = node.name().unwrap_or_default();
            if name.starts_with("COL_") || name.starts_with("ANCHOR_") {
                continue;
            }
            let Some(mesh) = node.mesh() else { continue };
            let mut prims = Vec::new();
            for p in mesh.primitives() {
                let r = p.reader(|_| Some(blob));
                let Some(pos) = r.read_positions() else {
                    continue;
                };
                let positions: Vec<[f32; 3]> = pos.collect();
                let n = positions.len();
                let normals: Vec<[f32; 3]> =
                    normals(&p, blob).unwrap_or_else(|| vec![[0.0, 1.0, 0.0]; n]);
                let uvs: Vec<[f32; 2]> = r
                    .read_tex_coords(0)
                    .map_or_else(|| vec![[0.0; 2]; n], |t| t.into_f32().collect());
                let indices: Vec<u32> = r
                    .read_indices()
                    .map_or_else(|| (0..n as u32).collect(), |i| i.into_u32().collect());
                prims.push((
                    MeshData {
                        positions,
                        normals,
                        uvs,
                        indices,
                        ..Default::default()
                    },
                    p.material().index(),
                ));
            }
            out.nodes.insert(
                name.to_string(),
                GlbNode {
                    world,
                    primitives: prims,
                },
            );
        }
        Ok((out, images))
    }
}

/// The normals of `p`: `f32`, or `KHR_mesh_quantization`'s normalised
/// signed bytes or shorts (the import flow writes bytes, FATE-127), decoded
/// by glTF's rule `max(c / 127, -1)` and renormalised. `None` without
/// normals or with a layout this does not read.
fn normals(p: &gltf::Primitive<'_>, blob: &[u8]) -> Option<Vec<[f32; 3]>> {
    use gltf::accessor::DataType;
    let a = p.get(&gltf::Semantic::Normals)?;
    let size = match a.data_type() {
        DataType::F32 => {
            return p
                .reader(|_| Some(blob))
                .read_normals()
                .map(Iterator::collect);
        }
        DataType::I8 => 1,
        DataType::I16 => 2,
        _ => return None,
    };
    if !a.normalized() || a.sparse().is_some() {
        return None;
    }
    let v = a.view()?;
    let stride = v.stride().unwrap_or(size * 3);
    let base = v.offset() + a.offset();
    let at = |o: usize| -> Option<f32> {
        Some(match size {
            1 => (*blob.get(o)? as i8 as f32 / 127.0).max(-1.0),
            _ => {
                (i16::from_le_bytes([*blob.get(o)?, *blob.get(o + 1)?]) as f32 / 32767.0).max(-1.0)
            }
        })
    };
    (0..a.count())
        .map(|i| {
            let o = base + i * stride;
            let n = fate_core::Vec3::new(at(o)?, at(o + size)?, at(o + 2 * size)?);
            Some(n.normalize_or(fate_core::Vec3::Y).to_array())
        })
        .collect()
}

/// An image as stored in the glb.
struct EncodedImage {
    jpeg: bool,
    data: Vec<u8>,
}

impl EncodedImage {
    fn decode(&self) -> Result<TextureData, String> {
        let t = if self.jpeg {
            TextureData::from_jpeg(&self.data)
        } else {
            TextureData::from_png(&self.data)
        };
        t.map_err(|e| e.to_string())
    }
}

/// A glb being prepared to upload a step at a time (FATE-131): parsed, its
/// images decoded one per step, and each texture's mip chain built a band of
/// rows at a time ([`crate::textures::mip_rows`]). The result equals
/// [`GlbModel::parse`] and [`crate::textures::mip_chain`] of each texture.
/// A job runs it to the end at once; the single-threaded web build steps it
/// within a per-frame budget, so a large model never costs a whole frame.
pub struct GlbPrep {
    model: GlbModel,
    images: Vec<EncodedImage>,
    /// Finished mip chains, one per texture done.
    mips: Vec<Vec<Vec<u8>>>,
    /// The texture whose chain is being built: its levels so far and the
    /// rows of the next level done.
    building: Option<(Vec<Vec<u8>>, Vec<u8>)>,
}

/// Rows of a mip level built per step.
const MIP_BAND_ROWS: u32 = 32;

impl GlbPrep {
    /// Parses `bytes` (the structure and meshes; no image is decoded yet).
    pub fn new(bytes: &[u8]) -> Result<Self, String> {
        let (model, images) = GlbModel::parse_parts(bytes)?;
        Ok(Self {
            model,
            images,
            mips: Vec::new(),
            building: None,
        })
    }

    /// Whether everything is ready.
    pub fn done(&self) -> bool {
        self.mips.len() == self.images.len() && self.building.is_none()
    }

    /// Works until done or until `clock()` (ms) has passed `budget_ms` since
    /// the call began; one step always runs. Returns whether it is done.
    pub fn step(&mut self, clock: &dyn Fn() -> f64, budget_ms: f64) -> Result<bool, String> {
        let t0 = clock();
        loop {
            if self.done() {
                return Ok(true);
            }
            self.one_step()?;
            if clock() - t0 >= budget_ms {
                return Ok(self.done());
            }
        }
    }

    fn one_step(&mut self) -> Result<(), String> {
        let i = self.mips.len();
        let Some((levels, next)) = self.building.as_mut() else {
            // Decode the next image and start its chain.
            let tex = self.images[i]
                .decode()
                .map_err(|e| format!("image {i}: {e}"))?;
            self.building = Some((vec![tex.rgba.clone()], Vec::new()));
            self.model.textures.push(tex);
            return Ok(());
        };
        let tex = &self.model.textures[i];
        let level = levels.len() - 1;
        let (w, h) = ((tex.width >> level).max(1), (tex.height >> level).max(1));
        if w == 1 && h == 1 {
            let (levels, _) = self.building.take().expect("building");
            self.mips.push(levels);
            return Ok(());
        }
        let (nw, nh) = ((w / 2).max(1), (h / 2).max(1));
        let done_rows = (next.len() / (nw as usize * 4)) as u32;
        let rows = done_rows..(done_rows + MIP_BAND_ROWS).min(nh);
        crate::textures::mip_rows(levels.last().expect("level 0"), w, h, tex.srgb, rows, next);
        if next.len() == (nw * nh * 4) as usize {
            levels.push(std::mem::take(next));
        }
        Ok(())
    }

    /// The model and each texture's mip chain (level 0 first). Call when
    /// [`Self::done`].
    pub fn finish(self) -> (GlbModel, Vec<Vec<Vec<u8>>>) {
        debug_assert!(self.done());
        (self.model, self.mips)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// FATE-52: JPEG textures decode (the GenCraft + TRELLIS.2 pipeline's
    /// format). The fixture's 64 × 64 texture is red on its left half and
    /// blue on its right.
    #[test]
    fn a_jpeg_texture_decodes() {
        let m = GlbModel::parse(include_bytes!("../tests/data/jpeg_plane.glb")).unwrap();
        assert_eq!(m.textures.len(), 1);
        let t = &m.textures[0];
        assert_eq!((t.width, t.height), (64, 64));
        let at = |x: u32, y: u32| {
            let i = ((y * t.width + x) * 4) as usize;
            [t.rgba[i], t.rgba[i + 1], t.rgba[i + 2], t.rgba[i + 3]]
        };
        let (red, blue) = (at(8, 32), at(56, 32));
        assert!(red[0] > 180 && red[2] < 90, "{red:?}");
        assert!(blue[2] > 180 && blue[0] < 90, "{blue:?}");
        assert_eq!(red[3], 255);
        let plane = m.nodes.values().next().unwrap();
        assert_eq!(m.materials[plane.primitives[0].1.unwrap()].texture, Some(0));
    }

    #[test]
    fn a_stepped_preparation_equals_the_parse_and_the_mip_chains() {
        let bytes = include_bytes!("../tests/data/jpeg_plane.glb");
        let whole = GlbModel::parse(bytes).unwrap();
        let mut prep = GlbPrep::new(bytes).unwrap();
        // Tiny budget: one step per call.
        let mut steps = 0;
        while !prep.step(&|| 0.0, 0.0).unwrap() {
            steps += 1;
        }
        assert!(steps > 2, "{steps}");
        let (model, mips) = prep.finish();
        assert_eq!(model.textures.len(), whole.textures.len());
        for (t, m) in whole.textures.iter().zip(&mips) {
            assert_eq!(*m, crate::textures::mip_chain(t));
        }
        assert_eq!(model.textures[0].rgba, whole.textures[0].rgba);
        assert_eq!(model.nodes.len(), whole.nodes.len());
    }

    #[test]
    fn optimised_models_decode_their_quantised_normals_and_uvs() {
        // Every committed model has been through the mesh flow (FATE-127):
        // byte normals and short UVs (KHR_mesh_quantization). The same code
        // runs in the web build.
        for rel in [
            "assets/vehicles/pickup/pickup.glb",
            "assets/props/pump_station/pump_station.glb",
            "assets/enemies/hollow_wasp/hollow_wasp.glb",
        ] {
            let bytes =
                std::fs::read(format!("{}/../../{rel}", env!("CARGO_MANIFEST_DIR"))).unwrap();
            let g = gltf::Gltf::from_slice(&bytes).unwrap();
            assert!(
                g.extensions_used().any(|e| e == "KHR_mesh_quantization"),
                "{rel} is quantised"
            );
            assert!(
                g.meshes()
                    .flat_map(|m| m.primitives())
                    .filter_map(|p| p.get(&gltf::Semantic::Normals))
                    .any(|a| a.data_type() == gltf::accessor::DataType::I8),
                "{rel} has byte normals"
            );
            let m = GlbModel::parse(&bytes).unwrap();
            let mut n = 0;
            for p in m.nodes.values().flat_map(|n| &n.primitives) {
                assert_eq!(p.0.normals.len(), p.0.positions.len(), "{rel}");
                for v in &p.0.normals {
                    let l = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
                    assert!((l - 1.0).abs() < 1e-4, "{rel}: normal {v:?}");
                }
                // UVs past 0..1 stay f32 (the pickup's); the rest decode
                // from shorts into 0..1.
                assert_eq!(p.0.uvs.len(), p.0.positions.len(), "{rel}");
                assert!(p.0.uvs.iter().flatten().all(|c| c.is_finite()), "{rel}");
                n += p.0.triangle_count();
            }
            assert!(n > 0, "{rel}");
        }
    }

    #[test]
    fn the_pickup_loads_with_textures_and_no_hulls() {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/vehicles/pickup/pickup.glb"
        ))
        .unwrap();
        let m = GlbModel::parse(&bytes).unwrap();
        assert!(m.nodes.contains_key("frame"));
        assert!(m.nodes.contains_key("wheel_fl"));
        assert!(m.nodes.keys().all(|k| !k.starts_with("COL_")));
        assert_eq!(m.textures.len(), 2);
        assert!(
            m.textures
                .iter()
                .all(|t| t.width > 0 && t.rgba.len() == (t.width * t.height * 4) as usize)
        );
        let frame = &m.nodes["frame"].primitives[0];
        assert_eq!(frame.0.uvs.len(), frame.0.positions.len());
        assert_eq!(m.materials[frame.1.unwrap()].texture, Some(0));
        let tris: usize = m
            .nodes
            .values()
            .flat_map(|n| &n.primitives)
            .map(|p| p.0.triangle_count())
            .sum();
        assert!(tris < 30_000, "{tris}");
    }
}
