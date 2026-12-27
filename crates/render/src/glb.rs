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
        let g = gltf::Gltf::from_slice(bytes).map_err(|e| e.to_string())?;
        let blob = g.blob.as_deref().unwrap_or(&[]);
        let mut out = GlbModel::default();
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
            let tex = match mime {
                "image/png" => TextureData::from_png(data),
                "image/jpeg" => TextureData::from_jpeg(data),
                other => return Err(format!("image {}: {other} is not supported", img.index())),
            };
            out.textures
                .push(tex.map_err(|e| format!("image {}: {e}", img.index()))?);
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
                let normals: Vec<[f32; 3]> = r
                    .read_normals()
                    .map_or_else(|| vec![[0.0, 1.0, 0.0]; n], Iterator::collect);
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
        Ok(out)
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
