//! glTF vehicle and part models: node transforms, `COL_*` hull points and
//! `ANCHOR_*` frames, read with the `gltf` crate (FATE-22).

use std::collections::BTreeMap;

use glam::{Mat4, Vec3};

use super::{VehicleError, iso_mul};
use crate::Isometry;

/// One node, flattened to model space.
#[derive(Clone, Debug, PartialEq)]
pub struct ModelNode {
    /// Pose in model space (scale is dropped; exports are unscaled).
    pub world: Isometry,
    /// Parent node name.
    pub parent: Option<String>,
    /// Mesh vertex positions in node-local space, deduplicated on a 0.1 mm grid
    /// and sorted, so hulls do not depend on the exporter's vertex order.
    pub points: Vec<Vec3>,
    /// The mesh as exported, for drawing: node-local vertices and triangles.
    pub triangles: (Vec<Vec3>, Vec<[u32; 3]>),
}

impl ModelNode {
    /// Local-space bounds of the mesh, if it has one.
    pub fn bounds(&self) -> Option<(Vec3, Vec3)> {
        let first = *self.points.first()?;
        Some(
            self.points
                .iter()
                .fold((first, first), |(lo, hi), p| (lo.min(*p), hi.max(*p))),
        )
    }
}

/// A loaded glb: every named node.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Model {
    /// Nodes by name.
    pub nodes: BTreeMap<String, ModelNode>,
}

fn decompose(m: Mat4) -> Isometry {
    let (_scale, rot, pos) = m.to_scale_rotation_translation();
    Isometry {
        pos,
        rot: rot.normalize(),
    }
}

fn dedup(points: Vec<Vec3>) -> Vec<Vec3> {
    let q = |x: f32| (f64::from(x) * 10_000.0).round() as i64;
    let mut keyed: BTreeMap<(i64, i64, i64), Vec3> = BTreeMap::new();
    for p in points {
        keyed.entry((q(p.x), q(p.y), q(p.z))).or_insert(p);
    }
    keyed.into_values().collect()
}

impl Model {
    /// Parses a glb (or self-contained glTF JSON).
    pub fn from_glb(bytes: &[u8], path: &str) -> Result<Self, VehicleError> {
        let g = gltf::Gltf::from_slice(bytes).map_err(|e| VehicleError::Parse {
            path: path.into(),
            message: e.to_string(),
        })?;
        let blob = g.blob.as_deref().unwrap_or(&[]);
        let mut model = Model::default();
        let scene = g
            .document
            .default_scene()
            .or_else(|| g.document.scenes().next());
        let mut stack: Vec<(gltf::Node<'_>, Mat4, Option<String>)> = scene
            .map(|s| s.nodes().map(|n| (n, Mat4::IDENTITY, None)).collect())
            .unwrap_or_default();
        while let Some((node, parent_world, parent)) = stack.pop() {
            let world = parent_world * Mat4::from_cols_array_2d(&node.transform().matrix());
            let name = node
                .name()
                .map(str::to_owned)
                .unwrap_or_else(|| format!("#{}", node.index()));
            let mut points = Vec::new();
            let mut tris = Vec::new();
            if let Some(mesh) = node.mesh() {
                for prim in mesh.primitives() {
                    let reader = prim.reader(|_| Some(blob));
                    let base = points.len() as u32;
                    if let Some(p) = reader.read_positions() {
                        points.extend(p.map(Vec3::from));
                    }
                    let n = points.len() as u32 - base;
                    let idx: Vec<u32> = match reader.read_indices() {
                        Some(i) => i.into_u32().collect(),
                        None => (0..n).collect(),
                    };
                    tris.extend(
                        idx.as_chunks::<3>()
                            .0
                            .iter()
                            .map(|t| [base + t[0], base + t[1], base + t[2]]),
                    );
                }
            }
            for child in node.children() {
                stack.push((child, world, Some(name.clone())));
            }
            model.nodes.insert(
                name,
                ModelNode {
                    world: decompose(world),
                    parent,
                    points: dedup(points.clone()),
                    triangles: (points, tris),
                },
            );
        }
        Ok(model)
    }

    /// A node by name.
    pub fn node(&self, name: &str) -> Option<&ModelNode> {
        self.nodes.get(name)
    }

    /// Points of node `hull`, expressed in the frame `body` (model space).
    pub fn points_in(&self, hull: &str, body: &Isometry) -> Option<Vec<Vec3>> {
        let n = self.node(hull)?;
        let rel = iso_mul(&super::iso_inv(body), &n.world);
        Some(n.points.iter().map(|p| rel.pos + rel.rot * *p).collect())
    }
}
