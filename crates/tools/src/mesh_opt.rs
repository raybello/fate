//! `fate-tools mesh-opt` (FATE-127): the mandatory mesh optimisation step of
//! the asset import flow, built on `fate-meshopt`.
//!
//! It rewrites a glb's render meshes and nothing else. Per mesh (never
//! merging meshes, so every moving part keeps its own node, pivot and
//! children), per primitive:
//!
//! 1. duplicate vertices merge;
//! 2. when the model is over its class's triangle budget
//!    (`data/asset_budgets.ron`), the primitive is simplified to its share
//!    of the budget within the error limit;
//! 3. triangles go into vertex cache order, then overdraw order;
//! 4. vertices go into first-use order;
//! 5. normals become normalised bytes and UVs normalised shorts
//!    (`KHR_mesh_quantization`, listed in `extensionsUsed`); positions stay
//!    `f32`; indices become `u16` when they fit.
//!
//! Then [`add_lods`] gives every render primitive its LOD chain
//! (`data/model_lods.ron`): coarser index lists over the same vertices, in
//! the primitive's `extras.fate_lods`. Nodes, `COL_*` and `ANCHOR_*` are
//! shared by every level, so each moving part has its own chain and the
//! same pivot at every level. Standard glTF readers, and the sim, see only
//! the full mesh.
//!
//! The node tree, materials, textures, `COL_*` hull meshes and `ANCHOR_*`
//! empties are copied unchanged (the output's `nodes` array is checked
//! equal to the input's). Each optimised mesh gets
//! `extras.fate_meshopt` with the version and its numbers before and
//! after; `asset-check` rejects render meshes without it. Running it on an
//! optimised file is a no-op.
//!
//! `KHR_mesh_quantization` is listed in `extensionsUsed`, not
//! `extensionsRequired`: the `gltf` crate (1.4) that the engine loads
//! models with rejects files that require it, and reads the quantised
//! accessors from their component types either way.

use std::path::Path;

use fate_core::lods::{LodStep, ModelLods};
use fate_meshopt::{lod, overdraw, quantize, remap, simplify, vcache, vfetch};
use serde_json::{Map, Value, json};

/// The flow's version, stamped on every mesh it wrote. Raise it when the
/// output changes, so `asset-check` asks for a re-run.
pub const VERSION: u64 = 1;

/// The extension the quantised attributes use.
pub const QUANTIZATION: &str = "KHR_mesh_quantization";

/// How the flow simplifies and orders (`data/asset_budgets.ron`,
/// `mesh_opt`).
#[derive(Clone, Debug, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MeshOptRules {
    /// Simplification error limit, relative to each primitive's extent.
    pub simplify_error: f32,
    /// Weight of each normal component in the simplifier's attribute term.
    pub normal_weight: f32,
    /// Weight of each UV component.
    pub uv_weight: f32,
    /// Overdraw cluster threshold (1.05: the cache may lose 5 %).
    pub overdraw_threshold: f32,
    /// The most metal a material's metal-roughness texture may bake into
    /// its factor ([`crate::material_bake`]).
    pub max_texture_metallic: f32,
    /// Base colour images darker than this mean luminance (linear) are
    /// lifted to it ([`crate::material_bake`]).
    pub min_base_albedo: f32,
    /// The largest such lift.
    pub max_albedo_lift: f32,
}

/// Numbers for one primitive, before and after.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrimStats {
    /// The mesh's name.
    pub mesh: String,
    /// Triangles in and out.
    pub tris: (u32, u32),
    /// Vertices in and out.
    pub verts: (u32, u32),
    /// Vertex cache miss ratio (16-entry FIFO) in and out.
    pub acmr: (f32, f32),
    /// Vertex buffer bytes in and out (all attributes).
    pub vertex_bytes: (u64, u64),
    /// Simplification error reached: relative to the extent, or with a
    /// model budget the measured deviation in metres (0 when not
    /// simplified).
    pub error: f32,
}

/// Numbers for one glb.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GlbStats {
    /// File size in and out, bytes.
    pub bytes: (u64, u64),
    /// Every optimised primitive.
    pub prims: Vec<PrimStats>,
    /// Hull meshes copied unchanged.
    pub hulls: u32,
    /// Meshes already at this version, copied unchanged.
    pub already: u32,
    /// The full model and each LOD ([`optimise_file`]).
    pub lods: Vec<LodStats>,
}

impl GlbStats {
    /// Triangles over all primitives, in and out.
    pub fn tris(&self) -> (u32, u32) {
        self.prims
            .iter()
            .fold((0, 0), |a, p| (a.0 + p.tris.0, a.1 + p.tris.1))
    }

    /// Vertices over all primitives, in and out.
    pub fn verts(&self) -> (u32, u32) {
        self.prims
            .iter()
            .fold((0, 0), |a, p| (a.0 + p.verts.0, a.1 + p.verts.1))
    }

    /// Triangle-weighted ACMR, in and out.
    pub fn acmr(&self) -> (f32, f32) {
        let (ti, to) = self.tris();
        let (mut a, mut b) = (0.0f32, 0.0f32);
        for p in &self.prims {
            a += p.acmr.0 * p.tris.0 as f32;
            b += p.acmr.1 * p.tris.1 as f32;
        }
        (a / ti.max(1) as f32, b / to.max(1) as f32)
    }
}

fn u32_at(b: &[u8], o: usize) -> usize {
    u32::from_le_bytes(b[o..o + 4].try_into().expect("four bytes")) as usize
}

/// A glb's JSON and binary chunk.
pub fn chunks(bytes: &[u8]) -> Result<(Value, Vec<u8>), String> {
    if bytes.len() < 20 || &bytes[0..4] != b"glTF" {
        return Err("not a glb".into());
    }
    let json_len = u32_at(bytes, 12);
    let json: Value =
        serde_json::from_slice(&bytes[20..20 + json_len]).map_err(|e| e.to_string())?;
    let at = 20 + json_len;
    let bin = if at + 8 <= bytes.len() {
        let n = u32_at(bytes, at);
        bytes[at + 8..at + 8 + n].to_vec()
    } else {
        Vec::new()
    };
    Ok((json, bin))
}

/// A glb from JSON and a binary chunk.
pub fn write_glb(json: &Value, bin: &[u8]) -> Vec<u8> {
    let mut j = serde_json::to_vec(json).expect("serialisable");
    while !j.len().is_multiple_of(4) {
        j.push(b' ');
    }
    let mut b = bin.to_vec();
    while !b.len().is_multiple_of(4) {
        b.push(0);
    }
    let total = 12 + 8 + j.len() + if b.is_empty() { 0 } else { 8 + b.len() };
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(j.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&j);
    if !b.is_empty() {
        out.extend_from_slice(&(b.len() as u32).to_le_bytes());
        out.extend_from_slice(b"BIN\0");
        out.extend_from_slice(&b);
    }
    out
}

fn components(ty: &str) -> usize {
    match ty {
        "SCALAR" => 1,
        "VEC2" => 2,
        "VEC3" => 3,
        "VEC4" => 4,
        _ => 0,
    }
}

/// An accessor's elements as floats (normalised integers decoded by the
/// glTF rule), `components` per element.
fn read_floats(doc: &Value, bin: &[u8], a: usize) -> Result<(Vec<f32>, usize), String> {
    let acc = &doc["accessors"][a];
    if acc.get("sparse").is_some() {
        return Err(format!("accessor {a}: sparse accessors are not supported"));
    }
    let n = acc["count"].as_u64().ok_or("count")? as usize;
    let c = components(acc["type"].as_str().ok_or("type")?);
    let ct = acc["componentType"].as_u64().ok_or("componentType")?;
    let norm = acc["normalized"].as_bool().unwrap_or(false);
    let size = match ct {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => return Err(format!("accessor {a}: component type {ct}")),
    };
    let view = &doc["bufferViews"][acc["bufferView"].as_u64().ok_or("bufferView")? as usize];
    let base = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + acc["byteOffset"].as_u64().unwrap_or(0) as usize;
    let stride = view["byteStride"].as_u64().map_or(c * size, |s| s as usize);
    let mut out = Vec::with_capacity(n * c);
    for i in 0..n {
        for k in 0..c {
            let o = base + i * stride + k * size;
            let b = bin.get(o..o + size).ok_or("accessor past the buffer")?;
            out.push(match (ct, norm) {
                (5126, _) => f32::from_le_bytes(b.try_into().expect("4")),
                (5120, true) => (b[0] as i8 as f32 / 127.0).max(-1.0),
                (5121, true) => b[0] as f32 / 255.0,
                (5122, true) => (i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).max(-1.0),
                (5123, true) => u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0,
                (5120, false) => b[0] as i8 as f32,
                (5121, false) => b[0] as f32,
                (5122, false) => i16::from_le_bytes([b[0], b[1]]) as f32,
                (5123, false) => u16::from_le_bytes([b[0], b[1]]) as f32,
                _ => u32::from_le_bytes(b.try_into().expect("4")) as f32,
            });
        }
    }
    Ok((out, c))
}

fn read_indices(doc: &Value, bin: &[u8], a: usize) -> Result<Vec<u32>, String> {
    let acc = &doc["accessors"][a];
    let ct = acc["componentType"].as_u64().ok_or("componentType")?;
    let n = acc["count"].as_u64().ok_or("count")? as usize;
    let view = &doc["bufferViews"][acc["bufferView"].as_u64().ok_or("bufferView")? as usize];
    let base = view["byteOffset"].as_u64().unwrap_or(0) as usize
        + acc["byteOffset"].as_u64().unwrap_or(0) as usize;
    let size = match ct {
        5121 => 1,
        5123 => 2,
        5125 => 4,
        _ => return Err(format!("indices: component type {ct}")),
    };
    (0..n)
        .map(|i| {
            let o = base + i * size;
            let b = bin.get(o..o + size).ok_or("indices past the buffer")?;
            Ok(match size {
                1 => b[0] as u32,
                2 => u16::from_le_bytes([b[0], b[1]]) as u32,
                _ => u32::from_le_bytes(b.try_into().expect("4")),
            })
        })
        .collect()
}

/// The output buffer: views and accessors written in order.
struct Out {
    bin: Vec<u8>,
    views: Vec<Value>,
    accessors: Vec<Value>,
}

impl Out {
    fn view(&mut self, bytes: &[u8], stride: Option<usize>, target: Option<u64>) -> usize {
        while !self.bin.len().is_multiple_of(4) {
            self.bin.push(0);
        }
        let mut v = Map::new();
        v.insert("buffer".into(), json!(0));
        v.insert("byteOffset".into(), json!(self.bin.len()));
        v.insert("byteLength".into(), json!(bytes.len()));
        if let Some(s) = stride {
            v.insert("byteStride".into(), json!(s));
        }
        if let Some(t) = target {
            v.insert("target".into(), json!(t));
        }
        self.bin.extend_from_slice(bytes);
        self.views.push(Value::Object(v));
        self.views.len() - 1
    }

    fn accessor(&mut self, a: Value) -> usize {
        self.accessors.push(a);
        self.accessors.len() - 1
    }

    /// A list of whole numbers, as `u16` when they fit.
    fn integers(&mut self, idx: &[u32], target: Option<u64>) -> usize {
        let (bytes, ty) = match quantize::indices_u16(idx) {
            Some(s) => (bytes_of(&s, |i| i.to_le_bytes().to_vec()), 5123),
            None => (bytes_of(idx, |i| i.to_le_bytes().to_vec()), 5125),
        };
        let v = self.view(&bytes, None, target);
        self.accessor(
            json!({"bufferView": v, "componentType": ty, "count": idx.len(), "type": "SCALAR"}),
        )
    }
}

/// Copies old views and accessors on first use, so whatever the flow does
/// not rewrite keeps its bytes.
struct Copier<'a> {
    doc: &'a Value,
    bin: &'a [u8],
    views: Vec<Option<usize>>,
    accessors: Vec<Option<usize>>,
}

impl Copier<'_> {
    fn view(&mut self, out: &mut Out, v: usize) -> usize {
        if let Some(n) = self.views[v] {
            return n;
        }
        let old = &self.doc["bufferViews"][v];
        let off = old["byteOffset"].as_u64().unwrap_or(0) as usize;
        let len = old["byteLength"].as_u64().unwrap_or(0) as usize;
        let n = out.view(
            &self.bin[off..off + len],
            old["byteStride"].as_u64().map(|s| s as usize),
            old["target"].as_u64(),
        );
        self.views[v] = Some(n);
        n
    }

    fn accessor(&mut self, out: &mut Out, a: usize) -> usize {
        if let Some(n) = self.accessors[a] {
            return n;
        }
        let mut acc = self.doc["accessors"][a].clone();
        if let Some(v) = acc["bufferView"].as_u64() {
            acc["bufferView"] = json!(self.view(out, v as usize));
        }
        let n = out.accessor(acc);
        self.accessors[a] = Some(n);
        n
    }

    /// Points primitive `p` at copies of its attributes and indices.
    fn prim(&mut self, out: &mut Out, p: &mut Value) {
        let attrs: Vec<(String, usize)> = p["attributes"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(k, v)| v.as_u64().map(|a| (k.clone(), a as usize)))
            .collect();
        for (k, a) in attrs {
            p["attributes"][k] = json!(self.accessor(out, a));
        }
        if let Some(i) = p["indices"].as_u64() {
            p["indices"] = json!(self.accessor(out, i as usize));
        }
    }

    /// Points `doc`'s images at copies of theirs.
    fn images(&mut self, out: &mut Out, doc: &mut Value) {
        for i in 0..self.doc["images"].as_array().map_or(0, Vec::len) {
            if let Some(v) = self.doc["images"][i]["bufferView"].as_u64() {
                doc["images"][i]["bufferView"] = json!(self.view(out, v as usize));
            }
        }
    }
}

fn bytes_of<T: Copy>(v: &[T], f: impl Fn(&T) -> Vec<u8>) -> Vec<u8> {
    v.iter().flat_map(f).collect()
}

/// Meshes drawn by `COL_*` nodes (collision hulls): copied as they are.
fn hull_meshes(doc: &Value) -> Vec<usize> {
    doc["nodes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|n| n["name"].as_str().is_some_and(|s| s.starts_with("COL_")))
        .filter_map(|n| n["mesh"].as_u64().map(|m| m as usize))
        .collect()
}

/// Whether mesh `m` carries this version's stamp.
pub fn stamped(doc: &Value, m: usize) -> bool {
    doc["meshes"][m]["extras"]["fate_meshopt"]["version"].as_u64() == Some(VERSION)
}

/// The render meshes of a glb (every mesh but the hulls).
pub fn render_meshes(doc: &Value) -> Vec<usize> {
    let hulls = hull_meshes(doc);
    (0..doc["meshes"].as_array().map_or(0, Vec::len))
        .filter(|m| !hulls.contains(m))
        .collect()
}

/// Triangles of every render primitive.
fn render_triangles(doc: &Value) -> u64 {
    render_meshes(doc)
        .iter()
        .flat_map(|&m| {
            doc["meshes"][m]["primitives"]
                .as_array()
                .cloned()
                .unwrap_or_default()
        })
        .map(|p| {
            let a = p["indices"]
                .as_u64()
                .or_else(|| p["attributes"]["POSITION"].as_u64())
                .unwrap_or(0) as usize;
            doc["accessors"][a]["count"].as_u64().unwrap_or(0) / 3
        })
        .sum()
}

/// One primitive through the flow: its new attributes and indices
/// written to `out`, the primitive's JSON updated.
#[allow(clippy::too_many_arguments)]
fn optimise_prim(
    doc: &Value,
    bin: &[u8],
    prim: &mut Value,
    mesh_name: &str,
    target_ratio: Option<f64>,
    fit_m: Option<f32>,
    rules: &MeshOptRules,
    out: &mut Out,
) -> Result<PrimStats, String> {
    let mode = prim["mode"].as_u64().unwrap_or(4);
    if mode != 4 {
        return Err(format!(
            "{mesh_name}: primitive mode {mode} (only triangles)"
        ));
    }
    if prim.get("targets").is_some() {
        return Err(format!("{mesh_name}: morph targets are not supported"));
    }
    let attrs = prim["attributes"]
        .as_object()
        .cloned()
        .ok_or("attributes")?;
    for k in attrs.keys() {
        if !matches!(
            k.as_str(),
            "POSITION" | "NORMAL" | "TEXCOORD_0" | "TEXCOORD_1"
        ) {
            return Err(format!("{mesh_name}: attribute {k} is not supported yet"));
        }
    }
    let pos_a = attrs["POSITION"].as_u64().ok_or("POSITION")? as usize;
    let (pf, _) = read_floats(doc, bin, pos_a)?;
    let n = pf.len() / 3;
    let pos: Vec<[f32; 3]> = pf.as_chunks::<3>().0.to_vec();
    let nrm: Option<Vec<[f32; 3]>> = attrs
        .get("NORMAL")
        .and_then(Value::as_u64)
        .map(|a| read_floats(doc, bin, a as usize).map(|(v, _)| v.as_chunks::<3>().0.to_vec()))
        .transpose()?;
    let read_uv = |k: &str| -> Result<Option<Vec<[f32; 2]>>, String> {
        attrs
            .get(k)
            .and_then(Value::as_u64)
            .map(|a| read_floats(doc, bin, a as usize).map(|(v, _)| v.as_chunks::<2>().0.to_vec()))
            .transpose()
    };
    let (uv0, uv1) = (read_uv("TEXCOORD_0")?, read_uv("TEXCOORD_1")?);
    let idx0: Vec<u32> = match prim["indices"].as_u64() {
        Some(a) => read_indices(doc, bin, a as usize)?,
        None => (0..n as u32).collect(),
    };
    let stride_in = 12
        + nrm.as_ref().map_or(0, |_| 12)
        + uv0.as_ref().map_or(0, |_| 8)
        + uv1.as_ref().map_or(0, |_| 8);
    let before = vcache::analyze_vertex_cache(&idx0, n, vcache::ANALYZE_CACHE_SIZE);

    // 1. Duplicates.
    let row = |v: usize| -> Vec<f32> {
        let mut r = pos[v].to_vec();
        if let Some(x) = &nrm {
            r.extend(x[v]);
        }
        if let Some(x) = &uv0 {
            r.extend(x[v]);
        }
        if let Some(x) = &uv1 {
            r.extend(x[v]);
        }
        r
    };
    let (map, unique) = remap::generate_vertex_remap(Some(&idx0), n, |v| remap::float_key(&row(v)));
    let mut idx = remap::remap_index_buffer(&idx0, &map);
    let mut pos1 = remap::remap_vertex_buffer(&pos, unique, &map);
    let mut nrm1 = nrm
        .as_ref()
        .map(|x| remap::remap_vertex_buffer(x, unique, &map));
    let mut uv01 = uv0
        .as_ref()
        .map(|x| remap::remap_vertex_buffer(x, unique, &map));
    let mut uv11 = uv1
        .as_ref()
        .map(|x| remap::remap_vertex_buffer(x, unique, &map));
    let mut unique = unique;

    // 2. Simplify, when the model is over budget: with the LOD simplifier
    // when the model has its own budget (`models` in
    // data/asset_budgets.ron), which checks the distance and the look and
    // keeps a chart's texture with extra vertices; else with the
    // seam-keeping one.
    let mut error = 0.0;
    if let (Some(r), Some(fit)) = (target_ratio, fit_m) {
        let target = ((idx.len() / 3) as f64 * r) as usize;
        let chain = lod::simplify_chain(
            &idx,
            &pos1,
            uv01.as_deref().unwrap_or(&[]),
            nrm1.as_deref().unwrap_or(&[]),
            &[lod::LodTarget {
                triangles: target,
                error: fit,
            }],
        );
        let full = idx.clone();
        for &[p, t, n] in &chain.extra {
            pos1.push(pos1[p as usize]);
            if let Some(x) = &mut nrm1 {
                x.push(x[n as usize]);
            }
            if let Some(x) = &mut uv01 {
                x.push(x[t as usize]);
            }
            if let Some(x) = &mut uv11 {
                x.push(x[t as usize]);
            }
        }
        unique += chain.extra.len();
        idx = chain.levels.into_iter().next().unwrap_or_default().indices;
        error = lod::deviation(&full, &idx, &pos1, DEVIATION_SAMPLES);
    } else if let Some(r) = target_ratio {
        let mut attr = Vec::new();
        let mut weights = Vec::new();
        if nrm1.is_some() {
            weights.extend([rules.normal_weight; 3]);
        }
        if uv01.is_some() {
            weights.extend([rules.uv_weight; 2]);
        }
        for v in 0..unique {
            if let Some(x) = &nrm1 {
                attr.extend(x[v]);
            }
            if let Some(x) = &uv01 {
                attr.extend(x[v]);
            }
        }
        let target = ((idx.len() / 3) as f64 * r) as usize * 3;
        let s = simplify::simplify(
            &idx,
            &pos1,
            &attr,
            weights.len(),
            &simplify::SimplifyOptions {
                target_index_count: target,
                target_error: rules.simplify_error,
                lock_border: false,
                attribute_weights: weights,
            },
        );
        idx = s.indices;
        error = s.error;
    }

    // 3. and 4. Order.
    let idx = vcache::optimize_vertex_cache(&idx, unique);
    let idx = overdraw::optimize_overdraw(&idx, &pos1, rules.overdraw_threshold);
    let (fmap, kept) = vfetch::optimize_vertex_fetch_remap(&idx, unique);
    let idx = remap::remap_index_buffer(&idx, &fmap);
    let pos2 = remap::remap_vertex_buffer(&pos1, kept, &fmap);
    let nrm2 = nrm1.map(|x| remap::remap_vertex_buffer(&x, kept, &fmap));
    let uv02 = uv01.map(|x| remap::remap_vertex_buffer(&x, kept, &fmap));
    let uv12 = uv11.map(|x| remap::remap_vertex_buffer(&x, kept, &fmap));
    let after = vcache::analyze_vertex_cache(&idx, kept, vcache::ANALYZE_CACHE_SIZE);

    // 5. Write, quantised.
    let mut new_attrs = Map::new();
    let (lo, hi) = pos2
        .iter()
        .fold(([f32::MAX; 3], [f32::MIN; 3]), |(lo, hi), p| {
            (
                [lo[0].min(p[0]), lo[1].min(p[1]), lo[2].min(p[2])],
                [hi[0].max(p[0]), hi[1].max(p[1]), hi[2].max(p[2])],
            )
        });
    let v = out.view(
        &bytes_of(&pos2, |p| p.iter().flat_map(|c| c.to_le_bytes()).collect()),
        None,
        Some(34962),
    );
    let a = out.accessor(json!({
        "bufferView": v, "componentType": 5126, "count": kept, "type": "VEC3",
        "min": lo, "max": hi,
    }));
    new_attrs.insert("POSITION".into(), json!(a));
    let mut stride_out = 12;
    if let Some(x) = &nrm2 {
        let v = out.view(
            &bytes_of(x, |n| {
                quantize::normal_i8x4(*n).iter().map(|b| *b as u8).collect()
            }),
            Some(4),
            Some(34962),
        );
        let a = out.accessor(json!({
            "bufferView": v, "componentType": 5120, "normalized": true, "count": kept, "type": "VEC3",
        }));
        new_attrs.insert("NORMAL".into(), json!(a));
        stride_out += 4;
    }
    for (k, uv) in [("TEXCOORD_0", &uv02), ("TEXCOORD_1", &uv12)] {
        let Some(uv) = uv else { continue };
        let a = if quantize::uvs_fit_unorm(uv) {
            let v = out.view(
                &bytes_of(uv, |t| {
                    quantize::uv_u16x2(*t)
                        .iter()
                        .flat_map(|c| c.to_le_bytes())
                        .collect()
                }),
                None,
                Some(34962),
            );
            stride_out += 4;
            out.accessor(json!({
                "bufferView": v, "componentType": 5123, "normalized": true, "count": kept, "type": "VEC2",
            }))
        } else {
            let v = out.view(
                &bytes_of(uv, |t| t.iter().flat_map(|c| c.to_le_bytes()).collect()),
                None,
                Some(34962),
            );
            stride_out += 8;
            out.accessor(json!({
                "bufferView": v, "componentType": 5126, "count": kept, "type": "VEC2",
            }))
        };
        new_attrs.insert(k.into(), json!(a));
    }
    let ia = out.integers(&idx, Some(34963));
    prim["attributes"] = Value::Object(new_attrs);
    prim["indices"] = json!(ia);
    Ok(PrimStats {
        mesh: mesh_name.to_string(),
        tris: ((idx0.len() / 3) as u32, (idx.len() / 3) as u32),
        verts: (n as u32, kept as u32),
        acmr: (before.acmr, after.acmr),
        vertex_bytes: ((n * stride_in) as u64, (kept * stride_out) as u64),
        error,
    })
}

/// `bytes` (a glb) through the flow. `budget_triangles` is the model's
/// class budget: over it, render primitives are simplified to their share.
pub fn optimise_glb(
    bytes: &[u8],
    budget_triangles: Option<u64>,
    rules: &MeshOptRules,
) -> Result<(Vec<u8>, GlbStats), String> {
    optimise_glb_fit(bytes, budget_triangles, None, rules)
}

/// [`optimise_glb`], with `fit_m` for a model with a budget of its own
/// (`models` in `data/asset_budgets.ron`): over its budget, every render
/// mesh, stamped or not, is simplified by the LOD simplifier to its share,
/// never farther than `fit_m` from the full mesh. It fails when the model
/// is still over budget at that distance.
pub fn optimise_glb_fit(
    bytes: &[u8],
    budget_triangles: Option<u64>,
    fit_m: Option<f32>,
    rules: &MeshOptRules,
) -> Result<(Vec<u8>, GlbStats), String> {
    // Parts that cannot reach their share within the distance leave the
    // model over; the others then aim lower, a few times.
    let mut scale = 1.0;
    for _ in 0..6 {
        let (glb, stats) = optimise_pass(bytes, budget_triangles, fit_m, scale, rules)?;
        let out: u64 = stats.prims.iter().map(|p| u64::from(p.tris.1)).sum();
        match (budget_triangles, fit_m) {
            (Some(b), Some(_)) if !stats.prims.is_empty() && out > b => {
                scale *= b as f64 / out as f64 * 0.998;
            }
            _ => return Ok((glb, stats)),
        }
    }
    let (_, stats) = optimise_pass(bytes, budget_triangles, fit_m, scale, rules)?;
    let out: u64 = stats.prims.iter().map(|p| u64::from(p.tris.1)).sum();
    Err(format!(
        "{out} triangles within {} m, over the model's budget of {}: raise its error_m or its budget",
        fit_m.unwrap_or(0.0),
        budget_triangles.unwrap_or(0)
    ))
}

/// One run of [`optimise_glb_fit`], each primitive aiming for `scale` times
/// its share of the budget.
fn optimise_pass(
    bytes: &[u8],
    budget_triangles: Option<u64>,
    fit_m: Option<f32>,
    scale: f64,
    rules: &MeshOptRules,
) -> Result<(Vec<u8>, GlbStats), String> {
    let (doc, bin) = chunks(bytes)?;
    for k in ["animations", "skins"] {
        if doc[k].as_array().is_some_and(|a| !a.is_empty()) {
            return Err(format!("{k} are not supported yet"));
        }
    }
    if doc["buffers"].as_array().is_some_and(|b| b.len() > 1) {
        return Err("more than one buffer".into());
    }
    let mut stats = GlbStats {
        bytes: (bytes.len() as u64, 0),
        ..Default::default()
    };
    let hulls = hull_meshes(&doc);
    // Already through the flow at this version: the file as it is.
    let render = render_meshes(&doc);
    let tris = render_triangles(&doc);
    let over = budget_triangles.filter(|b| tris > *b);
    // A stamped model over its own budget goes through again.
    let refit = fit_m.is_some() && over.is_some();
    if !refit && render.iter().all(|&m| stamped(&doc, m)) {
        stats.bytes.1 = stats.bytes.0;
        stats.hulls = hulls.len() as u32;
        stats.already = render.len() as u32;
        return Ok((bytes.to_vec(), stats));
    }
    let ratio = over.map(|b| b as f64 / tris as f64 * scale);
    let mut new_doc = doc.clone();
    let mut out = Out {
        bin: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };
    let mut copier = Copier {
        doc: &doc,
        bin: &bin,
        views: vec![None; doc["bufferViews"].as_array().map_or(0, Vec::len)],
        accessors: vec![None; doc["accessors"].as_array().map_or(0, Vec::len)],
    };
    let meshes = doc["meshes"].as_array().map_or(0, Vec::len);
    for m in 0..meshes {
        let name = doc["meshes"][m]["name"].as_str().unwrap_or("").to_string();
        let keep = hulls.contains(&m) || (stamped(&doc, m) && !refit);
        if hulls.contains(&m) {
            stats.hulls += 1;
        } else if keep {
            stats.already += 1;
        }
        let prims = doc["meshes"][m]["primitives"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        let mut new_prims = Vec::new();
        let mut mine = Vec::new();
        for mut p in prims {
            // Built again on the output ([`add_lods`]); their accessors
            // are not copied.
            drop_lods(&mut p);
            if keep {
                copier.prim(&mut out, &mut p);
            } else {
                mine.push(optimise_prim(
                    &doc, &bin, &mut p, &name, ratio, fit_m, rules, &mut out,
                )?);
            }
            new_prims.push(p);
        }
        new_doc["meshes"][m]["primitives"] = Value::Array(new_prims);
        if !keep {
            // A mesh through the flow before keeps its numbers from before
            // it: what was imported.
            let old = &doc["meshes"][m]["extras"]["fate_meshopt"];
            let first = |k: &str| old[k][0].as_f64();
            for p in &mut mine {
                if let (Some(t), Some(v), Some(a)) =
                    (first("triangles"), first("vertices"), first("acmr"))
                {
                    let share =
                        f64::from(p.tris.0) / old["triangles"][1].as_f64().unwrap_or(1.0).max(1.0);
                    p.tris.0 = (t * share).round() as u32;
                    p.verts.0 = (v * share).round() as u32;
                    p.acmr.0 = a as f32;
                }
            }
            let (t, v, a) = mine
                .iter()
                .fold(((0, 0), (0, 0), (0.0f32, 0.0f32)), |acc, p| {
                    (
                        (acc.0.0 + p.tris.0, acc.0.1 + p.tris.1),
                        (acc.1.0 + p.verts.0, acc.1.1 + p.verts.1),
                        (
                            acc.2.0 + p.acmr.0 * p.tris.0 as f32,
                            acc.2.1 + p.acmr.1 * p.tris.1 as f32,
                        ),
                    )
                });
            new_doc["meshes"][m]["extras"]["fate_meshopt"] = json!({
                "version": VERSION,
                "triangles": [t.0, t.1],
                "vertices": [v.0, v.1],
                "acmr": [
                    (a.0 / t.0.max(1) as f32 * 1000.0).round() / 1000.0,
                    (a.1 / t.1.max(1) as f32 * 1000.0).round() / 1000.0,
                ],
            });
            stats.prims.extend(mine);
        }
    }
    // Images keep their bytes.
    copier.images(&mut out, &mut new_doc);
    new_doc["accessors"] = Value::Array(out.accessors);
    new_doc["bufferViews"] = Value::Array(out.views);
    new_doc["buffers"] = json!([{ "byteLength": out.bin.len() }]);
    if !stats.prims.is_empty() {
        let used = new_doc["extensionsUsed"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        if !used.iter().any(|e| e == QUANTIZATION) {
            let mut used = used;
            used.push(json!(QUANTIZATION));
            new_doc["extensionsUsed"] = Value::Array(used);
        }
    }
    // The moving-parts rule: the node tree is untouched.
    if new_doc["nodes"] != doc["nodes"] || new_doc["scenes"] != doc["scenes"] {
        return Err("the node tree changed".into());
    }
    let glb = write_glb(&new_doc, &out.bin);
    stats.bytes.1 = glb.len() as u64;
    Ok((glb, stats))
}

/// The LOD chain's version, part of its stamp. Raise it when the chains
/// change for the same rules.
pub const LOD_VERSION: u64 = 1;

/// Most vertices [`lod::deviation`] measures per level.
const DEVIATION_SAMPLES: usize = 2000;

/// What a chain was built from, so a change of the rules asks for a re-run.
/// Switch distances are not in it: they apply at load.
fn lod_key(steps: &[LodStep], rules: &ModelLods) -> String {
    let levels: Vec<String> = steps
        .iter()
        .map(|s| format!("{}@{}m", s.triangles, s.error_m))
        .collect();
    format!(
        "v{LOD_VERSION} {} min {} keep {}",
        levels.join(" "),
        rules.min_triangles,
        rules.keep_below
    )
}

fn drop_lods(prim: &mut Value) {
    if let Some(e) = prim.get_mut("extras").and_then(Value::as_object_mut) {
        e.remove("fate_lods");
        if e.is_empty() {
            prim.as_object_mut().expect("a primitive").remove("extras");
        }
    }
}

/// Whether every primitive of render mesh `m` carries the chain `steps` ask
/// for.
pub fn lods_current(doc: &Value, m: usize, steps: &[LodStep], rules: &ModelLods) -> bool {
    let key = lod_key(steps, rules);
    doc["meshes"][m]["primitives"]
        .as_array()
        .into_iter()
        .flatten()
        .all(|p| p["extras"]["fate_lods"]["key"].as_str() == Some(&key))
}

/// A model's numbers at one level, over its render meshes; a mesh without
/// the level counts with the last one it has.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct LodStats {
    /// Triangles.
    pub triangles: u64,
    /// The largest measured deviation, m.
    pub deviation_m: f64,
}

/// [`LodStats`] of the full model and of each of `levels` coarser levels.
pub fn lod_stats(doc: &Value, levels: usize) -> Vec<LodStats> {
    let mut out = vec![LodStats::default(); levels + 1];
    for m in render_meshes(doc) {
        for p in doc["meshes"][m]["primitives"]
            .as_array()
            .into_iter()
            .flatten()
        {
            let count = |a: &Value| {
                a.as_u64()
                    .and_then(|a| doc["accessors"][a as usize]["count"].as_u64())
                    .unwrap_or(0)
                    / 3
            };
            let (mut tris, mut dev) = (count(&p["indices"]), 0.0f64);
            let list = p["extras"]["fate_lods"]["levels"].as_array();
            for (l, s) in out.iter_mut().enumerate() {
                if let Some(x) = list
                    .into_iter()
                    .flatten()
                    .find(|x| l > 0 && x["level"].as_u64() == Some(l as u64))
                {
                    tris = count(&x["indices"]);
                    dev = x["deviation_m"].as_f64().unwrap_or(0.0);
                }
                s.triangles += tris;
                s.deviation_m = s.deviation_m.max(dev);
            }
        }
    }
    out
}

/// The `extras.fate_lods` of one primitive: its extra vertices and levels,
/// their accessors written to `out`.
fn prim_lods(
    doc: &Value,
    bin: &[u8],
    prim: &Value,
    steps: &[LodStep],
    rules: &ModelLods,
    overdraw_threshold: f32,
    out: &mut Out,
) -> Result<Value, String> {
    let pos_a = prim["attributes"]["POSITION"].as_u64().ok_or("POSITION")? as usize;
    let (pf, _) = read_floats(doc, bin, pos_a)?;
    let pos: &[[f32; 3]] = pf.as_chunks::<3>().0;
    let idx = read_indices(
        doc,
        bin,
        prim["indices"].as_u64().ok_or("indices")? as usize,
    )?;
    let full = idx.len() / 3;
    let mut found = json!({ "key": lod_key(steps, rules), "levels": [] });
    if full < rules.min_triangles as usize {
        return Ok(found);
    }
    let targets: Vec<lod::LodTarget> = steps
        .iter()
        .map(|s| lod::LodTarget {
            triangles: (full as f32 * s.triangles) as usize,
            error: s.error_m,
        })
        .collect();
    let uf = match prim["attributes"]["TEXCOORD_0"].as_u64() {
        Some(a) => read_floats(doc, bin, a as usize)?.0,
        None => Vec::new(),
    };
    let nf = match prim["attributes"]["NORMAL"].as_u64() {
        Some(a) => read_floats(doc, bin, a as usize)?.0,
        None => Vec::new(),
    };
    let chain = lod::simplify_chain(
        &idx,
        pos,
        uf.as_chunks::<2>().0,
        nf.as_chunks::<3>().0,
        &targets,
    );
    // Positions of the input's vertices, then the extras'.
    let mut all = pos.to_vec();
    all.extend(chain.extra.iter().map(|e| pos[e[0] as usize]));
    let mut last = full;
    let mut levels = Vec::new();
    let mut used = 0;
    for (i, l) in chain.levels.iter().enumerate() {
        let tris = l.indices.len() / 3;
        if tris == 0 || tris as f32 > last as f32 * rules.keep_below {
            continue;
        }
        last = tris;
        let list = vcache::optimize_vertex_cache(&l.indices, all.len());
        let list = overdraw::optimize_overdraw(&list, &all, overdraw_threshold);
        used = used.max(list.iter().map(|v| *v as usize + 1).max().unwrap_or(0));
        let dev = lod::deviation(&idx, &list, &all, DEVIATION_SAMPLES);
        levels.push(json!({
            "level": i + 1,
            "indices": out.integers(&list, Some(34963)),
            "deviation_m": (f64::from(dev) * 1e5).ceil() / 1e5,
        }));
    }
    let extra = used.saturating_sub(pos.len());
    if extra > 0 {
        let flat: Vec<u32> = chain.extra[..extra].iter().flatten().copied().collect();
        found["extra"] = json!(out.integers(&flat, None));
    }
    found["levels"] = Value::Array(levels);
    Ok(found)
}

/// `bytes` (a glb through [`optimise_glb`]) with the LOD chain `steps` ask
/// for on every render primitive. Everything else is copied unchanged, and
/// a model whose chains are current comes back as it is.
pub fn add_lods(
    bytes: &[u8],
    steps: &[LodStep],
    rules: &ModelLods,
    overdraw_threshold: f32,
) -> Result<Vec<u8>, String> {
    let (doc, bin) = chunks(bytes)?;
    let render = render_meshes(&doc);
    if render.iter().all(|&m| lods_current(&doc, m, steps, rules)) {
        return Ok(bytes.to_vec());
    }
    let mut new_doc = doc.clone();
    let mut out = Out {
        bin: Vec::new(),
        views: Vec::new(),
        accessors: Vec::new(),
    };
    let mut copier = Copier {
        doc: &doc,
        bin: &bin,
        views: vec![None; doc["bufferViews"].as_array().map_or(0, Vec::len)],
        accessors: vec![None; doc["accessors"].as_array().map_or(0, Vec::len)],
    };
    for m in 0..doc["meshes"].as_array().map_or(0, Vec::len) {
        let prims = new_doc["meshes"][m]["primitives"].as_array_mut();
        for (i, p) in prims.into_iter().flatten().enumerate() {
            drop_lods(p);
            copier.prim(&mut out, p);
            if render.contains(&m) {
                let old = &doc["meshes"][m]["primitives"][i];
                p["extras"]["fate_lods"] =
                    prim_lods(&doc, &bin, old, steps, rules, overdraw_threshold, &mut out)?;
            }
        }
    }
    copier.images(&mut out, &mut new_doc);
    new_doc["accessors"] = Value::Array(out.accessors);
    new_doc["bufferViews"] = Value::Array(out.views);
    new_doc["buffers"] = json!([{ "byteLength": out.bin.len() }]);
    Ok(write_glb(&new_doc, &out.bin))
}

/// [`optimise_glb`] then [`add_lods`] on a file, in place.
pub fn optimise_file(
    path: &Path,
    budget_triangles: Option<u64>,
    fit_m: Option<f32>,
    rules: &MeshOptRules,
    steps: &[LodStep],
    lods: &ModelLods,
) -> Result<GlbStats, String> {
    let at = |e: String| format!("{}: {e}", path.display());
    let bytes = std::fs::read(path).map_err(|e| at(e.to_string()))?;
    let (glb, mut stats) = optimise_glb_fit(&bytes, budget_triangles, fit_m, rules).map_err(at)?;
    let glb = add_lods(&glb, steps, lods, rules.overdraw_threshold).map_err(at)?;
    let glb = crate::material_bake::bake(
        &glb,
        &crate::material_bake::BakeRules {
            max_texture_metallic: rules.max_texture_metallic,
            min_base_albedo: rules.min_base_albedo,
            max_albedo_lift: rules.max_albedo_lift,
        },
    )
    .map_err(at)?;
    stats.bytes.1 = glb.len() as u64;
    stats.lods = lod_stats(&chunks(&glb)?.0, steps.len());
    if glb != bytes {
        std::fs::write(path, &glb).map_err(|e| at(e.to_string()))?;
    }
    Ok(stats)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> MeshOptRules {
        MeshOptRules {
            simplify_error: 0.02,
            normal_weight: 0.5,
            uv_weight: 1.0,
            overdraw_threshold: 1.05,
            max_texture_metallic: 0.15,
            min_base_albedo: 0.18,
            max_albedo_lift: 2.5,
        }
    }

    fn root() -> std::path::PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
    }

    /// The model as the engine's loader (the `gltf` crate) reads it: per
    /// render node, its positions as a sorted set, and its triangle count.
    fn shape(bytes: &[u8]) -> Vec<(String, Vec<[u32; 3]>, usize)> {
        let g = gltf::Gltf::from_slice(bytes).expect("the gltf crate reads it");
        let blob = g.blob.as_deref();
        let mut out = Vec::new();
        for node in g.nodes() {
            let Some(mesh) = node.mesh() else { continue };
            let mut pts = Vec::new();
            let mut tris = 0;
            for p in mesh.primitives() {
                let r = p.reader(|_| blob);
                pts.extend(
                    r.read_positions()
                        .expect("positions")
                        .map(|q| q.map(f32::to_bits)),
                );
                tris += r.read_indices().map_or(0, |i| i.into_u32().count()) / 3;
            }
            pts.sort_unstable();
            pts.dedup();
            out.push((node.name().unwrap_or("").to_string(), pts, tris));
        }
        out
    }

    /// The pickup as it was before the flow ran on the committed models: an
    /// input the flow has not seen (every model under `assets/` is through
    /// it now).
    const RAW_PICKUP: &str = "crates/tools/tests/data/pickup_unoptimised.glb";

    #[test]
    fn a_model_keeps_its_tree_positions_and_triangles() {
        let bytes = std::fs::read(root().join(RAW_PICKUP)).expect("the model");
        let (glb, stats) = optimise_glb(&bytes, None, &rules()).expect("optimised");
        let (a, b) = (chunks(&bytes).expect("in").0, chunks(&glb).expect("out").0);
        assert_eq!(a["nodes"], b["nodes"], "node tree");
        assert_eq!(a["materials"], b["materials"], "materials");
        // Within budget nothing is simplified: the same position sets and
        // triangle counts per node (the sim reads these).
        assert_eq!(shape(&bytes), shape(&glb));
        let (ai, ao) = stats.acmr();
        assert!(ao <= ai, "acmr {ai} -> {ao}");
        assert!(stats.bytes.1 < stats.bytes.0, "{:?}", stats.bytes);
        // Every render mesh is stamped, every hull untouched, and a second
        // run changes nothing.
        for m in render_meshes(&b) {
            assert!(stamped(&b, m), "mesh {m}");
        }
        let (again, s2) = optimise_glb(&glb, None, &rules()).expect("again");
        assert_eq!(again, glb, "idempotent");
        assert!(s2.prims.is_empty());
    }

    #[test]
    fn committed_models_are_already_through_the_flow() {
        for rel in [
            "assets/vehicles/pickup/pickup.glb",
            "assets/props/pump_station/pump_station.glb",
        ] {
            let bytes = std::fs::read(root().join(rel)).expect("the model");
            let (doc, _) = chunks(&bytes).expect("glb");
            let (glb, s) = optimise_glb(&bytes, None, &rules()).expect("optimised");
            assert_eq!(glb, bytes, "{rel}: unchanged");
            assert!(s.prims.is_empty(), "{rel}");
            assert_eq!(s.already as usize, render_meshes(&doc).len(), "{rel}");
            let lods = ModelLods::builtin();
            let again = add_lods(&bytes, &lods.steps(rel), lods, 1.05).expect("LODs");
            assert_eq!(again, bytes, "{rel}: its chain is current");
        }
    }

    #[test]
    fn lods_are_invisible_to_everything_but_the_renderer() {
        let bytes = std::fs::read(root().join(RAW_PICKUP)).expect("the model");
        let (full, _) = optimise_glb(&bytes, None, &rules()).expect("optimised");
        let lods = ModelLods::builtin();
        let with = |steps: &[LodStep], b: &[u8]| add_lods(b, steps, lods, 1.05).expect("LODs");
        let glb = with(&lods.vehicle, &full);
        let (a, b) = (chunks(&full).expect("in").0, chunks(&glb).expect("out").0);
        for k in ["nodes", "scenes", "materials", "images", "textures"] {
            let strip = |v: &Value| {
                let mut v = v.clone();
                for x in v.as_array_mut().into_iter().flatten() {
                    // Images keep their bytes, but their view may move.
                    x.as_object_mut().expect("object").remove("bufferView");
                }
                v
            };
            assert_eq!(strip(&a[k]), strip(&b[k]), "{k}");
        }
        // The sim reads these: every node, hull and anchor as it was.
        assert_eq!(shape(&full), shape(&glb));
        for m in render_meshes(&b) {
            assert!(lods_current(&b, m, &lods.vehicle, lods), "mesh {m}");
        }
        for m in hull_meshes(&b) {
            assert!(b["meshes"][m]["primitives"][0].get("extras").is_none());
        }
        let s = lod_stats(&b, lods.vehicle.len());
        assert_eq!(s[0].triangles, 3_219);
        for w in s.windows(2) {
            assert!(w[1].triangles < w[0].triangles, "{s:?}");
        }
        assert_eq!(with(&lods.vehicle, &glb), glb, "idempotent");
        // Other rules build other chains, and the old ones' data goes.
        let other = with(&lods.weapon, &glb);
        assert_ne!(other, glb);
        assert_eq!(with(&lods.vehicle, &other), glb);
        // So does running the first step again on a changed mesh.
        assert_eq!(other, with(&lods.weapon, &full));
    }

    #[test]
    fn a_model_budget_fits_within_its_distance_and_keeps_the_tree() {
        let bytes = std::fs::read(root().join(RAW_PICKUP)).expect("the model");
        let (full, _) = optimise_glb(&bytes, None, &rules()).expect("optimised");
        // The pickup has 3,219 render triangles; 2 cm lets it reach 2,900.
        let (glb, s) = optimise_glb_fit(&full, Some(2_900), Some(0.02), &rules()).expect("fitted");
        let (ti, to) = s.tris();
        assert_eq!(ti, 3_219, "the imported count is kept");
        assert!(to <= 2_900 && to > 2_000, "{ti} -> {to}");
        assert!(
            s.prims.iter().all(|p| p.error <= 0.02 + 1e-4),
            "{:?}",
            s.prims
        );
        let (a, b) = (chunks(&full).expect("in").0, chunks(&glb).expect("out").0);
        for k in ["nodes", "scenes", "materials"] {
            assert_eq!(a[k], b[k], "{k}");
        }
        for m in hull_meshes(&a) {
            assert_eq!(a["meshes"][m], b["meshes"][m], "hull {m}");
        }
        // Within budget now: a second run changes nothing.
        let (again, s2) = optimise_glb_fit(&glb, Some(2_900), Some(0.02), &rules()).expect("again");
        assert_eq!(again, glb, "idempotent");
        assert!(s2.prims.is_empty());
        // A budget the distance cannot reach is refused.
        let e = optimise_glb_fit(&full, Some(500), Some(0.005), &rules()).expect_err("too far");
        assert!(e.contains("over the model's budget"), "{e}");
    }

    #[test]
    fn over_budget_models_are_simplified_to_their_share() {
        let bytes = std::fs::read(root().join(RAW_PICKUP)).expect("the model");
        // The pickup has 3,219 render triangles.
        let (_, s) = optimise_glb(&bytes, Some(1_500), &rules()).expect("optimised");
        let (ti, to) = s.tris();
        assert!(to < ti, "{ti} -> {to}");
        assert!(s.prims.iter().all(|p| p.error <= 0.02 + 1e-6));
    }

    #[test]
    fn quantised_attributes_decode_close_to_the_originals() {
        let bytes = std::fs::read(root().join("assets/props/crystal_seed/crystal_seed.glb"))
            .expect("the model");
        let (glb, _) = optimise_glb(&bytes, None, &rules()).expect("optimised");
        let (doc, bin) = chunks(&glb).expect("out");
        let m = render_meshes(&doc)[0];
        let p = &doc["meshes"][m]["primitives"][0];
        let n = p["attributes"]["NORMAL"].as_u64().expect("normals") as usize;
        assert_eq!(doc["accessors"][n]["componentType"], 5120);
        let (v, _) = read_floats(&doc, &bin, n).expect("read");
        for c in v.as_chunks::<3>().0 {
            let l = (c[0] * c[0] + c[1] * c[1] + c[2] * c[2]).sqrt();
            assert!((l - 1.0).abs() < 0.02, "a decoded normal of length {l}");
        }
        assert!(
            doc["extensionsUsed"]
                .as_array()
                .is_some_and(|e| e.iter().any(|x| x == QUANTIZATION))
        );
    }
}
