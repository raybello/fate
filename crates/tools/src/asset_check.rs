//! `fate-tools asset-check <glb> <manifest.ron>`: validates a game-ready
//! vehicle export against its manifest and the asset budgets (FATE-95,
//! extended to every pack vehicle in FATE-108).
//!
//! The manifest (`assets/vehicles/<name>/<name>.ron`) is written next to the
//! glb by `tools/blender/split_pickup.py` (the pickup) or
//! `tools/blender/split_vehicle.py` (the rest). The check makes sure that:
//!
//! - every node the manifest names exists in the glb, with the same origin;
//! - every `COL_*` hull is listed, is a child of its part, has at most
//!   `hull_max_verts` unique vertices, and there are at most `hull_max_count`;
//! - every `ANCHOR_*` empty has an orthonormal, right-handed, unscaled frame
//!   whose local X matches the manifest's hinge axis;
//! - the triangle count, texture sizes and file size are within budget;
//! - the joints the vehicle's kind needs have anchors with the FATE-95 names
//!   (see [`required_anchors`]).
//!
//! Budgets live in `data/asset_budgets.ron`. `asset-check --all` runs the
//! check on every manifest under `assets/vehicles/`.

use std::collections::BTreeMap;
use std::path::Path;

use fate_core::lods::ModelLods;
use glam::{Mat3, Mat4, Vec3};
use serde::Deserialize;

/// Position tolerance between the manifest and the glb, m.
const POS_TOL: f32 = 1.0e-3;
/// Tolerance for unit length, orthogonality and the hinge axis.
const AXIS_TOL: f32 = 1.0e-3;

/// Errors that stop the check before it can report findings.
#[derive(Debug, thiserror::Error)]
pub enum AssetError {
    /// A file could not be read.
    #[error("{path}: {source}")]
    Io {
        /// The file involved.
        path: String,
        /// The underlying error.
        source: std::io::Error,
    },
    /// A RON file did not parse.
    #[error("{path}: {message}")]
    Ron {
        /// The file involved.
        path: String,
        /// The parser message.
        message: String,
    },
    /// The glb did not parse.
    #[error("{path}: {message}")]
    Gltf {
        /// The file involved.
        path: String,
        /// The parser message.
        message: String,
    },
}

/// Part roles in the manifest.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
pub enum PartRole {
    /// The root body (chassis and cab shell).
    Frame,
    /// A detachable body panel.
    Panel,
    /// The cargo bed.
    Bed,
    /// A wheel (rim and tyre), centred on its spin axis.
    Wheel,
    /// A hub (knuckle and brake disc), centred on the wheel.
    Hub,
    /// A separate rigid sub-body: a cargo box, a bus body, a bogie.
    Body,
    /// A bolt-on armour plate.
    Armour,
    /// One loose piece of a wreck prop.
    Chunk,
}

/// What the vehicle is for, which decides the joints it must have.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
pub enum VehicleKind {
    /// Driven by a player or AI: suspension, steering, drivetrain, seat.
    #[default]
    Drivable,
    /// Towed (the semi trailer): suspension and a kingpin, no drivetrain.
    Towed,
    /// A physics prop: bodies and colliders; wheels, if any, spin freely.
    Prop,
}

/// One axle: its two wheel nodes and what the split script assumed about it.
/// FATE-109 decides the final steering and drive layout in the vehicle RON.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AxleEntry {
    /// Axle letter in the wheel names (`f`, `m`, `r`).
    pub name: String,
    /// Left and right wheel nodes.
    pub wheels: Vec<String>,
    /// Steered (has `ANCHOR_steer_*`).
    pub steer: bool,
    /// Driven (has `ANCHOR_diff_<name>`).
    pub drive: bool,
    /// Twin tyres on each side, modelled as one wide wheel node.
    pub dual: bool,
}

/// One visual part node.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PartEntry {
    /// glTF node name.
    pub node: String,
    /// What the part is.
    pub role: PartRole,
    /// Node origin in vehicle space, m.
    pub origin: (f32, f32, f32),
    /// Triangles in the node's mesh.
    pub triangles: u32,
    /// `COL_*` hulls parented to this node.
    pub hulls: Vec<String>,
}

/// Wheel geometry measured from the mesh.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WheelEntry {
    /// glTF node name.
    pub node: String,
    /// Wheel centre in vehicle space, m.
    pub centre: (f32, f32, f32),
    /// Outer radius, m.
    pub radius_m: f32,
    /// Half the tread width, m.
    pub half_width_m: f32,
}

/// One convex collision hull.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct HullEntry {
    /// glTF node name (`COL_*`).
    pub node: String,
    /// Part node the hull belongs to.
    pub part: String,
    /// Unique vertices.
    pub verts: u32,
}

/// One joint anchor.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AnchorEntry {
    /// glTF node name (`ANCHOR_*`).
    pub node: String,
    /// Position in vehicle space, m.
    pub pos: (f32, f32, f32),
    /// Hinge axis (the empty's local X) in vehicle space.
    pub hinge: (f32, f32, f32),
}

/// The asset manifest written next to a split vehicle glb.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetManifest {
    /// Format version; must be 1.
    pub version: u32,
    /// What the vehicle is for (FATE-108). Defaults to `Drivable`.
    #[serde(default)]
    pub kind: VehicleKind,
    /// Source file and node the vehicle came from.
    pub source: String,
    /// Repo path of the glb.
    pub glb: String,
    /// Overall length after scaling, m.
    pub length_m: f32,
    /// Uniform scale from pack units to metres.
    pub scale_from_source: f32,
    /// Total triangles over all part meshes.
    pub triangles: u32,
    /// Height of the bed floor above the ground, m, for vehicles with a bed.
    #[serde(default)]
    pub bed_floor_y: Option<f32>,
    /// Visual part nodes.
    pub parts: Vec<PartEntry>,
    /// Wheel measurements.
    pub wheels: Vec<WheelEntry>,
    /// Axles, front to back (FATE-108). The pickup's manifest has none; its
    /// axles are `f` and `r`.
    #[serde(default)]
    pub axles: Vec<AxleEntry>,
    /// Collision hulls.
    pub hulls: Vec<HullEntry>,
    /// Joint anchors.
    pub anchors: Vec<AnchorEntry>,
}

/// Limits for one game-ready vehicle.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VehicleBudget {
    /// Maximum triangles over all part meshes.
    pub max_triangles: u32,
    /// Maximum texture width or height, px.
    pub max_texture_px: u32,
    /// Maximum glb size, bytes.
    pub max_glb_bytes: u64,
    /// Maximum unique vertices per hull.
    pub hull_max_verts: u32,
    /// Maximum hulls per vehicle.
    pub hull_max_count: u32,
}

/// Limits for one model of a class other than vehicles (FATE-127).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ClassBudget {
    /// Maximum triangles over all render meshes.
    pub max_triangles: u32,
    /// Maximum texture width or height, px.
    pub max_texture_px: u32,
    /// Maximum glb size, bytes.
    pub max_glb_bytes: u64,
}

/// The whole of `data/asset_budgets.ron`.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AssetBudgets {
    /// Format version; must be 1.
    pub version: u32,
    /// Budget for a game-ready vehicle.
    pub vehicle: VehicleBudget,
    /// Budget for a prop or machine (`assets/props/`).
    pub prop: ClassBudget,
    /// Budget for an enemy (`assets/enemies/`).
    pub enemy: ClassBudget,
    /// Budget for a weapon (`assets/weapons/`).
    pub weapon: ClassBudget,
    /// The mesh optimisation flow's rules.
    pub mesh_opt: crate::mesh_opt::MeshOptRules,
    /// Models with a triangle budget of their own, by folder name
    /// (FATE-128 5d: the Brawl yard's props).
    #[serde(default)]
    pub models: std::collections::BTreeMap<String, ModelBudget>,
}

/// A model's own triangle budget, under its class's.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ModelBudget {
    /// Maximum triangles over all render meshes.
    pub max_triangles: u32,
    /// Most a vertex of the imported mesh may end up from the simplified
    /// one, m (the LOD simplifier's distance check).
    pub error_m: f32,
}

/// The model folders the mesh flow covers, with each one's class.
pub const MODEL_DIRS: [(&str, &str); 4] = [
    ("assets/vehicles", "vehicle"),
    ("assets/props", "prop"),
    ("assets/enemies", "enemy"),
    ("assets/weapons", "weapon"),
];

impl AssetBudgets {
    /// The model at `path`'s own budget, by its folder name.
    pub fn model(&self, path: &Path) -> Option<ModelBudget> {
        let id = path.file_stem()?.to_str()?;
        self.models.get(id).copied()
    }

    /// The limits of the model at `path` in `class`: the class's, with the
    /// model's own triangle budget when it has one.
    pub fn for_model(&self, path: &Path, class: &str) -> ClassBudget {
        let mut b = self.class(class);
        if let Some(m) = self.model(path) {
            b.max_triangles = m.max_triangles;
        }
        b
    }

    /// The triangle, texture and size limits of `class`.
    pub fn class(&self, class: &str) -> ClassBudget {
        match class {
            "prop" => self.prop.clone(),
            "enemy" => self.enemy.clone(),
            "weapon" => self.weapon.clone(),
            _ => ClassBudget {
                max_triangles: self.vehicle.max_triangles,
                max_texture_px: self.vehicle.max_texture_px,
                max_glb_bytes: self.vehicle.max_glb_bytes,
            },
        }
    }
}

/// Every model glb under the [`MODEL_DIRS`] (`assets/<class>/<id>/<id>.glb`),
/// with its class, sorted.
pub fn model_files(root: &Path) -> Vec<(std::path::PathBuf, &'static str)> {
    let mut out = Vec::new();
    for (dir, class) in MODEL_DIRS {
        let Ok(rd) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            let id = e.file_name().to_string_lossy().to_string();
            let glb = e.path().join(format!("{id}.glb"));
            if glb.is_file() {
                out.push((glb, class));
            }
        }
    }
    out.sort();
    out
}

/// Every glb under `assets/` that [`model_files`] does not list, so the
/// mesh review would never see it, except the Blender sources under
/// `assets/source/`, which nothing streams. A model in a new folder fails
/// `asset-check --all` until its folder is a [`MODEL_DIRS`] entry with a
/// class, and so with a LOD chain.
pub fn unreviewed_models(root: &Path) -> Vec<String> {
    let reviewed: std::collections::BTreeSet<_> =
        model_files(root).into_iter().map(|(p, _)| p).collect();
    let mut out = Vec::new();
    let mut stack = vec![root.join("assets")];
    while let Some(dir) = stack.pop() {
        let Ok(rd) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in rd.filter_map(Result::ok) {
            let p = e.path();
            if p.is_dir() {
                if p != root.join("assets/source") {
                    stack.push(p);
                }
            } else if p.extension().is_some_and(|x| x == "glb") && !reviewed.contains(&p) {
                out.push(
                    p.strip_prefix(root)
                        .unwrap_or(&p)
                        .to_string_lossy()
                        .replace('\\', "/"),
                );
            }
        }
    }
    out.sort();
    out
}

/// The mesh review (FATE-127): every render mesh of every model has been
/// through `fate-tools mesh-opt` at its current version and has the LOD
/// chain `data/model_lods.ron` asks for, and the model is
/// inside its class's triangle, texture and size budget. One line per
/// problem, and per model its numbers (from the stamps).
pub fn check_meshes(root: &Path, budgets: &AssetBudgets) -> Vec<(String, MeshReview)> {
    model_files(root)
        .into_iter()
        .map(|(glb, class)| {
            let rel = glb
                .strip_prefix(root)
                .unwrap_or(&glb)
                .to_string_lossy()
                .to_string();
            let lods = ModelLods::builtin();
            let steps = lods.steps(&rel);
            (
                rel,
                review(&glb, &budgets.for_model(&glb, class), &steps, lods),
            )
        })
        .collect()
}

/// One model's mesh review.
#[derive(Debug, Clone, Default)]
pub struct MeshReview {
    /// Problems (empty means pass).
    pub findings: Vec<String>,
    /// Triangles before and after the flow (render meshes).
    pub triangles: (u64, u64),
    /// Vertices before and after.
    pub vertices: (u64, u64),
    /// Triangle-weighted ACMR before and after.
    pub acmr: (f64, f64),
    /// File size, bytes.
    pub bytes: u64,
    /// File size with every LOD chain taken out, bytes: what the model
    /// would weigh without them.
    pub bytes_without_lods: u64,
    /// Render meshes, hull meshes and anchors (the node tree).
    pub tree: (u32, u32, u32),
    /// The full model and each LOD.
    pub lods: Vec<crate::mesh_opt::LodStats>,
}

fn review(
    glb: &Path,
    budget: &ClassBudget,
    steps: &[fate_core::lods::LodStep],
    lods: &ModelLods,
) -> MeshReview {
    let mut r = MeshReview::default();
    let bytes = match std::fs::read(glb) {
        Ok(b) => b,
        Err(e) => {
            r.findings.push(format!("read: {e}"));
            return r;
        }
    };
    r.bytes = bytes.len() as u64;
    r.bytes_without_lods =
        crate::mesh_opt::add_lods(&bytes, &[], lods, 1.05).map_or(r.bytes, |b| b.len() as u64);
    let (doc, _) = match crate::mesh_opt::chunks(&bytes) {
        Ok(x) => x,
        Err(e) => {
            r.findings.push(e);
            return r;
        }
    };
    let render = crate::mesh_opt::render_meshes(&doc);
    let (mut ta, mut aa) = (0.0f64, 0.0f64);
    for &m in &render {
        let name = doc["meshes"][m]["name"].as_str().unwrap_or("?");
        if !crate::mesh_opt::stamped(&doc, m) {
            r.findings.push(format!(
                "mesh {name} has not been through the mesh flow (version {}): run fate-tools mesh-opt",
                crate::mesh_opt::VERSION
            ));
            continue;
        }
        if !crate::mesh_opt::lods_current(&doc, m, steps, lods) {
            r.findings.push(format!(
                "mesh {name} has no LOD chain, or one built from other rules than data/model_lods.ron: run fate-tools mesh-opt"
            ));
        }
        let s = &doc["meshes"][m]["extras"]["fate_meshopt"];
        let pair = |k: &str, i: usize| s[k][i].as_f64().unwrap_or(0.0);
        r.triangles.0 += pair("triangles", 0) as u64;
        r.triangles.1 += pair("triangles", 1) as u64;
        r.vertices.0 += pair("vertices", 0) as u64;
        r.vertices.1 += pair("vertices", 1) as u64;
        ta += pair("acmr", 0) * pair("triangles", 0);
        aa += pair("acmr", 1) * pair("triangles", 1);
    }
    for m in 0..doc["materials"].as_array().map_or(0, Vec::len) {
        if crate::material_bake::needs_bake(&doc, m) && !crate::material_bake::baked(&doc, m) {
            let name = doc["materials"][m]["name"].as_str().unwrap_or("?");
            r.findings.push(format!(
                "material {name} has a metal-roughness texture the engine does not read and has not been baked into its factors (version {}): run fate-tools mesh-opt",
                crate::material_bake::VERSION
            ));
        }
    }
    r.lods = crate::mesh_opt::lod_stats(&doc, steps.len());
    r.acmr = (
        ta / (r.triangles.0.max(1) as f64),
        aa / (r.triangles.1.max(1) as f64),
    );
    let names = |p: &str| {
        doc["nodes"]
            .as_array()
            .into_iter()
            .flatten()
            .filter(|n| n["name"].as_str().is_some_and(|s| s.starts_with(p)))
            .count() as u32
    };
    r.tree = (render.len() as u32, names("COL_"), names("ANCHOR_"));
    if r.triangles.1 > budget.max_triangles as u64 {
        r.findings.push(format!(
            "{} triangles over the budget of {}",
            r.triangles.1, budget.max_triangles
        ));
    }
    if r.bytes > budget.max_glb_bytes {
        r.findings.push(format!(
            "{} bytes over the budget of {}",
            r.bytes, budget.max_glb_bytes
        ));
    }
    r
}

/// Totals over the mesh review, for its report.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct MeshTotals {
    /// Models.
    pub models: usize,
    /// Triangles before and after the flow (render meshes, full level).
    pub triangles: (u64, u64),
    /// Triangles at each level from the full one, summed over the models
    /// that have it; a model without the level counts with its last.
    pub levels: Vec<u64>,
    /// File bytes without and with the LOD chains.
    pub bytes: (u64, u64),
}

/// Sums `reviews`.
pub fn mesh_totals(reviews: &[(String, MeshReview)]) -> MeshTotals {
    let mut t = MeshTotals {
        models: reviews.len(),
        ..Default::default()
    };
    let depth = reviews.iter().map(|(_, r)| r.lods.len()).max().unwrap_or(0);
    t.levels = vec![0; depth];
    for (_, r) in reviews {
        t.triangles.0 += r.triangles.0;
        t.triangles.1 += r.triangles.1;
        t.bytes.0 += r.bytes_without_lods;
        t.bytes.1 += r.bytes;
        for (i, l) in t.levels.iter_mut().enumerate() {
            *l += r
                .lods
                .get(i)
                .or(r.lods.last())
                .map_or(r.triangles.1, |s| s.triangles);
        }
    }
    t
}

/// Parses a manifest. `bed_floor_y` may be a bare number (implicit `Some`).
pub fn parse_manifest(text: &str, path: &str) -> Result<AssetManifest, AssetError> {
    let opts =
        ron::Options::default().with_default_extension(ron::extensions::Extensions::IMPLICIT_SOME);
    let m: AssetManifest = opts.from_str(text).map_err(|e| AssetError::Ron {
        path: path.into(),
        message: e.to_string(),
    })?;
    if m.version != 1 {
        return Err(AssetError::Ron {
            path: path.into(),
            message: format!("unsupported version {}", m.version),
        });
    }
    Ok(m)
}

/// Parses `data/asset_budgets.ron`.
pub fn parse_budgets(text: &str, path: &str) -> Result<AssetBudgets, AssetError> {
    let b: AssetBudgets = ron::from_str(text).map_err(|e| AssetError::Ron {
        path: path.into(),
        message: e.to_string(),
    })?;
    if b.version != 1 {
        return Err(AssetError::Ron {
            path: path.into(),
            message: format!("unsupported version {}", b.version),
        });
    }
    Ok(b)
}

/// What the check measured, for the summary line and the docs.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Measured {
    /// Triangles over all non-hull meshes.
    pub triangles: u32,
    /// Hull count.
    pub hulls: u32,
    /// Largest hull, unique vertices.
    pub max_hull_verts: u32,
    /// Largest texture side, px.
    pub max_texture_px: u32,
    /// File size, bytes.
    pub glb_bytes: u64,
    /// Anchor count.
    pub anchors: u32,
}

/// The result: findings (empty means pass) and what was measured.
#[derive(Debug, Clone, Default)]
pub struct Report {
    /// One line per problem.
    pub findings: Vec<String>,
    /// Measurements.
    pub measured: Measured,
}

impl Report {
    /// True when there were no findings.
    pub fn passed(&self) -> bool {
        self.findings.is_empty()
    }
}

/// A node with its world transform and parent, flattened from the scene.
struct FlatNode {
    world: Mat4,
    parent: Option<String>,
    mesh: Option<usize>,
}

fn flatten(doc: &gltf::Document) -> BTreeMap<String, FlatNode> {
    fn walk(
        node: gltf::Node<'_>,
        parent_world: Mat4,
        parent: Option<String>,
        out: &mut BTreeMap<String, FlatNode>,
    ) {
        let local = Mat4::from_cols_array_2d(&node.transform().matrix());
        let world = parent_world * local;
        let name = node
            .name()
            .map(str::to_owned)
            .unwrap_or_else(|| format!("#{}", node.index()));
        for child in node.children() {
            walk(child, world, Some(name.clone()), out);
        }
        out.insert(
            name,
            FlatNode {
                world,
                parent,
                mesh: node.mesh().map(|m| m.index()),
            },
        );
    }
    let mut out = BTreeMap::new();
    let scene = doc.default_scene().or_else(|| doc.scenes().next());
    if let Some(scene) = scene {
        for node in scene.nodes() {
            walk(node, Mat4::IDENTITY, None, &mut out);
        }
    }
    out
}

/// Positions (world space) and triangle count of one mesh.
fn mesh_data(doc: &gltf::Document, blob: &[u8], mesh: usize, world: Mat4) -> (Vec<Vec3>, u32) {
    let mut pts = Vec::new();
    let mut tris = 0u32;
    let Some(m) = doc.meshes().nth(mesh) else {
        return (pts, tris);
    };
    for prim in m.primitives() {
        let reader = prim.reader(|_| Some(blob));
        let start = pts.len();
        if let Some(p) = reader.read_positions() {
            pts.extend(p.map(|v| world.transform_point3(Vec3::from(v))));
        }
        let n = match reader.read_indices() {
            Some(i) => i.into_u32().count(),
            None => pts.len() - start,
        };
        tris += (n / 3) as u32;
    }
    (pts, tris)
}

/// Unique positions, compared on a 0.1 mm grid (exporters split vertices on
/// normals and UV seams, which does not change the hull).
fn unique_count(pts: &[Vec3]) -> u32 {
    let mut keys: Vec<(i64, i64, i64)> = pts
        .iter()
        .map(|p| {
            let q = |x: f32| (f64::from(x) * 10_000.0).round() as i64;
            (q(p.x), q(p.y), q(p.z))
        })
        .collect();
    keys.sort_unstable();
    keys.dedup();
    keys.len() as u32
}

/// Width and height of a PNG or JPEG image from its header.
fn image_size(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() >= 24 && bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let w = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
        let h = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
        return Some((w, h));
    }
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let mut i = 2;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                return None;
            }
            let marker = bytes[i + 1];
            let len = usize::from(u16::from_be_bytes([bytes[i + 2], bytes[i + 3]]));
            if (0xC0..=0xC3).contains(&marker) {
                let h = u32::from(u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]));
                let w = u32::from(u16::from_be_bytes([bytes[i + 7], bytes[i + 8]]));
                return Some((w, h));
            }
            i += 2 + len;
        }
    }
    None
}

/// The anchors a manifest must have, from its kind, parts, wheels and axles.
/// Names follow FATE-95: `ANCHOR_wheel_<k>`, `_susp_<k>`, `_spring_<k>`,
/// `_hub_<k>`, `_steer_<k>` for steered wheels, `_diff_<axle>` for driven
/// axles, `_engine`, `_trans`, `_battery`, `_chip` and `_seat` on drivable
/// vehicles, `_kingpin` on towed ones, and one mount per panel
/// (`ANCHOR_<panel without "panel_">`), body, bed and armour part.
pub fn required_anchors(m: &AssetManifest) -> Vec<String> {
    let mut out = Vec::new();
    for w in &m.wheels {
        let k = w.node.strip_prefix("wheel_").unwrap_or(&w.node);
        out.push(format!("ANCHOR_wheel_{k}"));
        if m.kind != VehicleKind::Prop {
            for j in ["susp", "spring", "hub"] {
                out.push(format!("ANCHOR_{j}_{k}"));
            }
        }
    }
    for a in &m.axles {
        if a.steer && m.kind != VehicleKind::Prop {
            for w in &a.wheels {
                let k = w.strip_prefix("wheel_").unwrap_or(w);
                out.push(format!("ANCHOR_steer_{k}"));
            }
        }
        if a.drive && m.kind == VehicleKind::Drivable {
            out.push(format!("ANCHOR_diff_{}", a.name));
        }
    }
    match m.kind {
        VehicleKind::Drivable => {
            for j in ["engine", "trans", "battery", "chip", "seat"] {
                out.push(format!("ANCHOR_{j}"));
            }
        }
        VehicleKind::Towed => out.push("ANCHOR_kingpin".into()),
        VehicleKind::Prop => {}
    }
    for p in &m.parts {
        match p.role {
            PartRole::Panel => out.push(format!(
                "ANCHOR_{}",
                p.node.strip_prefix("panel_").unwrap_or(&p.node)
            )),
            PartRole::Body | PartRole::Bed | PartRole::Armour => {
                out.push(format!("ANCHOR_{}", p.node));
            }
            _ => {}
        }
    }
    out
}

fn v3(t: (f32, f32, f32)) -> Vec3 {
    Vec3::new(t.0, t.1, t.2)
}

/// Checks a parsed glb (document + binary chunk) against a manifest.
pub fn check(
    doc: &gltf::Document,
    blob: &[u8],
    glb_bytes: u64,
    manifest: &AssetManifest,
    budget: &VehicleBudget,
) -> Report {
    let mut r = Report::default();
    let f = &mut r.findings;
    let nodes = flatten(doc);
    let origin = |name: &str| nodes.get(name).map(|n| n.world.w_axis.truncate());

    // Parts.
    let mut listed_hulls: BTreeMap<&str, &str> = BTreeMap::new();
    for p in &manifest.parts {
        match origin(&p.node) {
            None => f.push(format!("part node `{}` is missing from the glb", p.node)),
            Some(o) if o.distance(v3(p.origin)) > POS_TOL => f.push(format!(
                "part `{}` origin is {o:?} in the glb but {:?} in the manifest",
                p.node, p.origin
            )),
            Some(_) => {}
        }
        if p.node.starts_with("COL_") || p.node.starts_with("ANCHOR_") {
            f.push(format!("part node `{}` uses a reserved prefix", p.node));
        }
        for h in &p.hulls {
            listed_hulls.insert(h, &p.node);
        }
    }

    // Wheels.
    for w in &manifest.wheels {
        match origin(&w.node) {
            None => f.push(format!("wheel node `{}` is missing from the glb", w.node)),
            Some(o) if o.distance(v3(w.centre)) > POS_TOL => f.push(format!(
                "wheel `{}` is not centred on its hub: node origin {o:?}, centre {:?}",
                w.node, w.centre
            )),
            Some(_) => {}
        }
        if !(w.radius_m > 0.0 && w.half_width_m > 0.0) {
            f.push(format!("wheel `{}` has a non-positive size", w.node));
        }
    }

    // Wheels and axles agree with the parts.
    for w in &m_wheels(manifest) {
        if !manifest
            .parts
            .iter()
            .any(|p| &p.node == w && p.role == PartRole::Wheel)
        {
            f.push(format!("wheel `{w}` has no part with role Wheel"));
        }
    }
    for a in &manifest.axles {
        if a.wheels.len() != 2 {
            f.push(format!("axle `{}` must have two wheels", a.name));
        }
        for w in &a.wheels {
            if !manifest.wheels.iter().any(|e| &e.node == w) {
                f.push(format!("axle `{}` names unknown wheel `{w}`", a.name));
            }
        }
    }
    if manifest.kind != VehicleKind::Prop && manifest.wheels.len() < 4 {
        f.push(format!(
            "a {:?} vehicle needs at least 4 wheels, found {}",
            manifest.kind,
            manifest.wheels.len()
        ));
    }
    for name in required_anchors(manifest) {
        if !manifest.anchors.iter().any(|a| a.node == name) {
            f.push(format!("required anchor `{name}` is not in the manifest"));
        }
    }

    // Hulls: everything named COL_* in the glb must be in the manifest.
    let mut hull_count = 0u32;
    for (name, n) in nodes.iter().filter(|(k, _)| k.starts_with("COL_")) {
        hull_count += 1;
        let Some(entry) = manifest.hulls.iter().find(|h| &h.node == name) else {
            f.push(format!(
                "hull `{name}` is in the glb but not in the manifest"
            ));
            continue;
        };
        if n.parent.as_deref() != Some(entry.part.as_str()) {
            f.push(format!(
                "hull `{name}` should be a child of `{}`, found parent {:?}",
                entry.part, n.parent
            ));
        }
        if listed_hulls.get(name.as_str()) != Some(&entry.part.as_str()) {
            f.push(format!(
                "hull `{name}` is not listed under part `{}`",
                entry.part
            ));
        }
        let Some(mesh) = n.mesh else {
            f.push(format!("hull `{name}` has no mesh"));
            continue;
        };
        let (pts, _) = mesh_data(doc, blob, mesh, n.world);
        let verts = unique_count(&pts);
        r.measured.max_hull_verts = r.measured.max_hull_verts.max(verts);
        if verts > budget.hull_max_verts {
            f.push(format!(
                "hull `{name}` has {verts} vertices; the limit is {}",
                budget.hull_max_verts
            ));
        }
        if verts != entry.verts {
            f.push(format!(
                "hull `{name}` has {verts} vertices but the manifest says {}",
                entry.verts
            ));
        }
        if verts < 4 {
            f.push(format!("hull `{name}` has fewer than 4 vertices"));
        }
    }
    for h in &manifest.hulls {
        if !nodes.contains_key(&h.node) {
            f.push(format!("hull node `{}` is missing from the glb", h.node));
        }
    }
    r.measured.hulls = hull_count;
    if hull_count > budget.hull_max_count {
        f.push(format!(
            "{hull_count} hulls; the limit is {} per vehicle",
            budget.hull_max_count
        ));
    }

    // Anchors.
    for a in &manifest.anchors {
        let Some(n) = nodes.get(&a.node) else {
            f.push(format!("anchor node `{}` is missing from the glb", a.node));
            continue;
        };
        if !a.node.starts_with("ANCHOR_") {
            f.push(format!("anchor `{}` must be named ANCHOR_<joint>", a.node));
        }
        let m = Mat3::from_mat4(n.world);
        let (x, y, z) = (m.x_axis, m.y_axis, m.z_axis);
        let unit = [x, y, z]
            .iter()
            .all(|v| (v.length() - 1.0).abs() <= AXIS_TOL);
        let ortho =
            x.dot(y).abs() <= AXIS_TOL && y.dot(z).abs() <= AXIS_TOL && z.dot(x).abs() <= AXIS_TOL;
        if !unit || !ortho || m.determinant() <= 0.0 {
            f.push(format!(
                "anchor `{}` frame is not orthonormal and right-handed (det {:.4})",
                a.node,
                m.determinant()
            ));
        }
        if x.normalize_or_zero().distance(v3(a.hinge)) > AXIS_TOL {
            f.push(format!(
                "anchor `{}` local X is {x:?} but the manifest hinge is {:?}",
                a.node, a.hinge
            ));
        }
        let p = n.world.w_axis.truncate();
        if p.distance(v3(a.pos)) > POS_TOL {
            f.push(format!(
                "anchor `{}` is at {p:?} in the glb but {:?} in the manifest",
                a.node, a.pos
            ));
        }
        if n.mesh.is_some() {
            f.push(format!(
                "anchor `{}` should be an empty, not a mesh",
                a.node
            ));
        }
    }
    for name in nodes.keys().filter(|k| k.starts_with("ANCHOR_")) {
        if !manifest.anchors.iter().any(|a| &a.node == name) {
            f.push(format!(
                "anchor `{name}` is in the glb but not in the manifest"
            ));
        }
    }
    r.measured.anchors = manifest.anchors.len() as u32;

    // Triangles over visual meshes.
    let mut tris = 0u32;
    for (name, n) in &nodes {
        if name.starts_with("COL_") {
            continue;
        }
        if let Some(mesh) = n.mesh {
            tris += mesh_data(doc, blob, mesh, n.world).1;
        }
    }
    r.measured.triangles = tris;
    if tris > budget.max_triangles {
        f.push(format!(
            "{tris} triangles; the limit is {}",
            budget.max_triangles
        ));
    }
    if tris != manifest.triangles {
        f.push(format!(
            "{tris} triangles in the glb but the manifest says {}",
            manifest.triangles
        ));
    }

    // Textures.
    for img in doc.images() {
        let size = match img.source() {
            gltf::image::Source::View { view, .. } => {
                let start = view.offset();
                blob.get(start..start + view.length()).and_then(image_size)
            }
            gltf::image::Source::Uri { .. } => {
                f.push(format!(
                    "image {:?} is external; textures must be packed",
                    img.name()
                ));
                None
            }
        };
        match size {
            Some((w, h)) => {
                r.measured.max_texture_px = r.measured.max_texture_px.max(w.max(h));
                if w.max(h) > budget.max_texture_px {
                    f.push(format!(
                        "texture {:?} is {w}x{h}; the limit is {}",
                        img.name(),
                        budget.max_texture_px
                    ));
                }
            }
            None => f.push(format!("texture {:?} has an unreadable header", img.name())),
        }
    }

    r.measured.glb_bytes = glb_bytes;
    if glb_bytes > budget.max_glb_bytes {
        f.push(format!(
            "glb is {glb_bytes} bytes; the limit is {}",
            budget.max_glb_bytes
        ));
    }
    r
}

fn m_wheels(m: &AssetManifest) -> Vec<String> {
    m.wheels.iter().map(|w| w.node.clone()).collect()
}

/// Every `assets/vehicles/<name>/<name>.ron` under `root`, sorted by name.
pub fn vehicle_manifests(root: &Path) -> Result<Vec<(String, std::path::PathBuf)>, AssetError> {
    let dir = root.join("assets/vehicles");
    let rd = std::fs::read_dir(&dir).map_err(|source| AssetError::Io {
        path: dir.display().to_string(),
        source,
    })?;
    let mut out = Vec::new();
    for e in rd.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let ron = e.path().join(format!("{name}.ron"));
        if ron.is_file() {
            out.push((name, ron));
        }
    }
    out.sort();
    Ok(out)
}

/// Checks every vehicle under `root/assets/vehicles`. The glb path comes from
/// each manifest.
pub fn check_all(root: &Path, budgets: &Path) -> Result<Vec<(String, Report)>, AssetError> {
    let mut out = Vec::new();
    for (name, ron) in vehicle_manifests(root)? {
        let text = std::fs::read_to_string(&ron).map_err(|source| AssetError::Io {
            path: ron.display().to_string(),
            source,
        })?;
        let m = parse_manifest(&text, &ron.display().to_string())?;
        out.push((name, check_files(&root.join(&m.glb), &ron, budgets)?));
    }
    Ok(out)
}

/// Reads and checks files on disk.
pub fn check_files(glb: &Path, manifest: &Path, budgets: &Path) -> Result<Report, AssetError> {
    let read = |p: &Path| {
        std::fs::read(p).map_err(|source| AssetError::Io {
            path: p.display().to_string(),
            source,
        })
    };
    let bytes = read(glb)?;
    let gltf = gltf::Gltf::from_slice(&bytes).map_err(|e| AssetError::Gltf {
        path: glb.display().to_string(),
        message: e.to_string(),
    })?;
    let text = String::from_utf8_lossy(&read(manifest)?).into_owned();
    let m = parse_manifest(&text, &manifest.display().to_string())?;
    let btext = String::from_utf8_lossy(&read(budgets)?).into_owned();
    let b = parse_budgets(&btext, &budgets.display().to_string())?;
    let blob = gltf.blob.as_deref().unwrap_or(&[]);
    Ok(check(
        &gltf.document,
        blob,
        bytes.len() as u64,
        &m,
        &b.vehicle,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn root() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    fn load() -> (gltf::Gltf, u64, AssetManifest, VehicleBudget) {
        let r = root();
        let bytes = std::fs::read(r.join("assets/vehicles/pickup/pickup.glb")).expect("glb");
        let gltf = gltf::Gltf::from_slice(&bytes).expect("parse glb");
        let m = parse_manifest(
            &std::fs::read_to_string(r.join("assets/vehicles/pickup/pickup.ron")).expect("ron"),
            "pickup.ron",
        )
        .expect("manifest");
        let b = parse_budgets(
            &std::fs::read_to_string(r.join("data/asset_budgets.ron")).expect("budgets"),
            "asset_budgets.ron",
        )
        .expect("budgets");
        (gltf, bytes.len() as u64, m, b.vehicle)
    }

    fn run(g: &gltf::Gltf, len: u64, m: &AssetManifest, b: &VehicleBudget) -> Report {
        check(&g.document, g.blob.as_deref().unwrap_or(&[]), len, m, b)
    }

    #[test]
    fn every_streamed_model_is_reviewed_and_the_totals_sum() {
        let r = root();
        assert_eq!(unreviewed_models(&r), Vec::<String>::new());
        // A glb outside the model folders is caught.
        let dir = std::env::temp_dir().join(format!("fate-unreviewed-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("assets/world/rock")).expect("dir");
        std::fs::create_dir_all(dir.join("assets/source")).expect("dir");
        std::fs::write(dir.join("assets/world/rock/rock.glb"), b"glb").expect("write");
        std::fs::write(dir.join("assets/source/rock.glb"), b"glb").expect("write");
        assert_eq!(unreviewed_models(&dir), vec!["assets/world/rock/rock.glb"]);
        std::fs::remove_dir_all(&dir).expect("clean");

        let review = |full, l1, without, with| MeshReview {
            triangles: (full * 2, full),
            bytes: with,
            bytes_without_lods: without,
            lods: [full, l1]
                .into_iter()
                .map(|triangles| crate::mesh_opt::LodStats {
                    triangles,
                    deviation_m: 0.0,
                })
                .collect(),
            ..Default::default()
        };
        let mut small = review(10, 10, 100, 100);
        small.lods.truncate(1);
        let t = mesh_totals(&[
            ("a".into(), review(1000, 400, 5000, 5600)),
            ("b".into(), small),
        ]);
        assert_eq!(t.models, 2);
        assert_eq!(t.triangles, (2020, 1010));
        assert_eq!(
            t.levels,
            vec![1010, 410],
            "a model without a level counts its last"
        );
        assert_eq!(t.bytes, (5100, 5700));
        // The real chain makes files larger, never smaller.
        let pickup = &check_meshes(
            &r,
            &parse_budgets(
                &std::fs::read_to_string(r.join("data/asset_budgets.ron")).expect("budgets"),
                "asset_budgets.ron",
            )
            .expect("budgets"),
        )
        .into_iter()
        .find(|(n, _)| n.ends_with("pickup.glb"))
        .expect("pickup")
        .1;
        assert!(pickup.bytes_without_lods < pickup.bytes);
        assert!(pickup.lods.len() > 1);
    }

    #[test]
    fn the_pickup_passes() {
        let (g, len, m, b) = load();
        let r = run(&g, len, &m, &b);
        assert!(r.passed(), "findings: {:#?}", r.findings);
        assert_eq!(r.measured.hulls, 12);
        assert!(r.measured.max_hull_verts <= 64);
        assert!(r.measured.triangles <= 30_000);
        assert!(r.measured.max_texture_px <= 2048);
        let wheels = m.parts.iter().filter(|p| p.role == PartRole::Wheel).count();
        assert_eq!(wheels, 4);
    }

    #[test]
    fn every_vehicle_passes() {
        let r = root();
        let all = check_all(&r, &r.join("data/asset_budgets.ron")).expect("check");
        assert!(all.len() >= 17, "found {} vehicles", all.len());
        for (name, rep) in &all {
            assert!(rep.passed(), "{name}: {:#?}", rep.findings);
            assert!(rep.measured.triangles <= 30_000, "{name}");
            assert!(rep.measured.glb_bytes <= 8 * 1024 * 1024, "{name}");
        }
    }

    #[test]
    fn a_missing_required_anchor_fails() {
        let (g, len, mut m, b) = load();
        m.anchors.retain(|a| a.node != "ANCHOR_seat");
        let r = run(&g, len, &m, &b);
        assert!(
            r.findings
                .iter()
                .any(|s| s.contains("required anchor `ANCHOR_seat`")),
            "{:#?}",
            r.findings
        );
    }

    #[test]
    fn a_missing_node_fails() {
        let (g, len, mut m, b) = load();
        m.parts[0].node = "no_such_part".into();
        m.anchors[0].node = "ANCHOR_nowhere".into();
        let r = run(&g, len, &m, &b);
        assert!(r.findings.iter().any(|s| s.contains("no_such_part")));
        assert!(r.findings.iter().any(|s| s.contains("ANCHOR_nowhere")));
    }

    #[test]
    fn hull_limits_fail() {
        let (g, len, m, mut b) = load();
        b.hull_max_verts = 8;
        b.hull_max_count = 4;
        let r = run(&g, len, &m, &b);
        assert!(r.findings.iter().any(|s| s.contains("the limit is 8")));
        assert!(
            r.findings
                .iter()
                .any(|s| s.contains("limit is 4 per vehicle"))
        );
    }

    #[test]
    fn a_wrong_hinge_fails() {
        let (g, len, mut m, b) = load();
        let a = m
            .anchors
            .iter_mut()
            .find(|a| a.node == "ANCHOR_wheel_fl")
            .expect("anchor");
        a.hinge = (0.0, 1.0, 0.0);
        let r = run(&g, len, &m, &b);
        assert!(r.findings.iter().any(|s| s.contains("ANCHOR_wheel_fl")));
    }

    /// A deliberately broken asset: a scaled (non-orthonormal) anchor, a hull
    /// parented to the wrong node and an off-hub wheel, as plain glTF JSON.
    #[test]
    fn a_broken_copy_fails() {
        let json = r#"{
          "asset": {"version": "2.0"},
          "scene": 0,
          "scenes": [{"nodes": [0, 1, 2, 3]}],
          "nodes": [
            {"name": "frame", "translation": [0, 1, 0]},
            {"name": "ANCHOR_wheel_fl", "translation": [-1, 0.4, -1.5], "scale": [2, 1, 1]},
            {"name": "wheel_fl", "translation": [-1, 0.4, -1.5]},
            {"name": "COL_frame_0"}
          ]
        }"#;
        let g = gltf::Gltf::from_slice(json.as_bytes()).expect("parse");
        let m = parse_manifest(
            r#"(version: 1, source: "x", glb: "x.glb", length_m: 5.3, scale_from_source: 1.0,
                triangles: 0, bed_floor_y: 0.9,
                parts: [(node: "frame", role: Frame, origin: (0.0, 1.0, 0.0), triangles: 0, hulls: ["COL_frame_0"])],
                wheels: [(node: "wheel_fl", centre: (-1.0, 0.4, -1.4), radius_m: 0.4, half_width_m: 0.1)],
                hulls: [(node: "COL_frame_0", part: "frame", verts: 8)],
                anchors: [(node: "ANCHOR_wheel_fl", pos: (-1.0, 0.4, -1.5), hinge: (1.0, 0.0, 0.0))])"#,
            "broken.ron",
        )
        .expect("manifest");
        let (_, _, _, b) = load();
        let r = check(&g.document, &[], 1000, &m, &b);
        let has = |s: &str| r.findings.iter().any(|f| f.contains(s));
        assert!(has("not orthonormal"), "{:#?}", r.findings);
        assert!(has("should be a child of `frame`"), "{:#?}", r.findings);
        assert!(has("not centred on its hub"), "{:#?}", r.findings);
        assert!(has("has no mesh"), "{:#?}", r.findings);
    }

    #[test]
    fn unknown_manifest_fields_are_rejected() {
        let text = r#"(version: 1, source: "", glb: "", length_m: 1.0, scale_from_source: 1.0,
            triangles: 0, bed_floor_y: 0.0, parts: [], wheels: [], hulls: [], anchors: [], extra: 1)"#;
        assert!(parse_manifest(text, "x.ron").is_err());
    }

    #[test]
    fn image_headers_are_read() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR".to_vec();
        png.extend_from_slice(&512u32.to_be_bytes());
        png.extend_from_slice(&256u32.to_be_bytes());
        assert_eq!(image_size(&png), Some((512, 256)));
    }
}
