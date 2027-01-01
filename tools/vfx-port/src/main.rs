//! Ports one dumped 00GameDevs VFX Library effect to Fate (FATE-105).
//!
//! Input: `dump/<id>.json` from `dump.mjs` (each draw's three.js
//! ShaderMaterial, geometry and blend state). Output, per effect:
//!
//! - `crates/render/src/vfx/ported/<id>/<n>.vert.wgsl` and `.frag.wgsl`:
//!   each draw's GLSL, rewritten as GLSL 4.50 and translated by naga, with the
//!   library's MIT and Three.js notices on top;
//! - `crates/render/src/vfx/ported/<id>/draws.json`: per draw, the uniform
//!   block layout, vertex inputs, blend and depth state and draw order;
//! - `assets/vfx/<id>.vfxgeo`: the draws' vertex, instance and index data.
//!
//! Usage: `cargo run --release -- <dump dir> <repo root> <id>...`

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;

use regex::Regex;

mod uniform;
use serde_json::{Value, json};

const NOTICE: &str = include_str!("../NOTICE.txt");

struct Uniform {
    ty: String,
    name: String,
    array: Option<u32>,
}

fn strip_precision(s: &str) -> String {
    // Comments first: they can mention `uniform` or `varying`.
    let s = Regex::new(r"(?s)/\*.*?\*/").unwrap().replace_all(s, "").to_string();
    let s = Regex::new(r"//[^\n]*").unwrap().replace_all(&s, "").to_string();
    let re = Regex::new(r"\b(highp|mediump|lowp)\s+").unwrap();
    let s = re.replace_all(&s, "").to_string();
    // `precision highp float;` lost its qualifier above: match either form.
    let re = Regex::new(r"(?m)^\s*precision\s+(\w+\s+)?\w+\s*;").unwrap();
    re.replace_all(&s, "").to_string()
}

/// Removes `uniform` declarations from `src`, adding them to `out`.
fn take_uniforms(src: &str, out: &mut BTreeMap<String, Uniform>) -> String {
    let re = Regex::new(r"uniform\s+(\w+)\s+([^;]+);").unwrap();
    let arr = Regex::new(r"^(\w+)\s*\[\s*(\d+)\s*\]$").unwrap();
    let res = re.replace_all(src, |c: &regex::Captures<'_>| {
        let ty = c[1].to_string();
        for n in c[2].split(',') {
            let n = n.trim();
            let (name, array) = match arr.captures(n) {
                Some(a) => (a[1].to_string(), Some(a[2].parse().unwrap())),
                None => (n.to_string(), None),
            };
            out.entry(name.clone()).or_insert(Uniform {
                ty: ty.clone(),
                name,
                array,
            });
        }
        String::new()
    });
    res.to_string()
}

/// Removes declarations with `keyword` (attribute or varying), returning
/// (type, name) pairs in order.
fn take_decls(src: &str, keyword: &str) -> (String, Vec<(String, String, bool)>) {
    let re = Regex::new(&format!(r"(flat\s+)?{keyword}\s+(\w+)\s+([^;]+);")).unwrap();
    let mut v = Vec::new();
    let res = re.replace_all(src, |c: &regex::Captures<'_>| {
        let flat = c.get(1).is_some();
        for n in c[3].split(',') {
            v.push((c[2].to_string(), n.trim().to_string(), flat));
        }
        String::new()
    });
    (res.to_string(), v)
}

fn uses(src: &str, name: &str) -> bool {
    Regex::new(&format!(r"\b{name}\b")).unwrap().is_match(src)
}

const BUILTIN_UNIFORMS: &[(&str, &str)] = &[
    ("modelMatrix", "mat4"),
    ("modelViewMatrix", "mat4"),
    ("projectionMatrix", "mat4"),
    ("viewMatrix", "mat4"),
    ("normalMatrix", "mat3"),
    ("cameraPosition", "vec3"),
];
const BUILTIN_ATTRS: &[(&str, &str)] = &[("position", "vec3"), ("normal", "vec3"), ("uv", "vec2")];

fn components(ty: &str) -> u32 {
    match ty {
        "float" => 1,
        "vec2" => 2,
        "vec3" => 3,
        "vec4" => 4,
        _ => panic!("unsupported attribute type {ty}"),
    }
}

struct Ported {
    textures: Vec<String>,
    vert: String,
    frag: String,
    uniforms: Vec<Value>,
    block_size: u32,
    inputs: Vec<Value>,
}

fn translate(stage: naga::ShaderStage, src: &str, defines: &[(String, String)]) -> Result<(naga::Module, String), String> {
    let mut opts = naga::front::glsl::Options::from(stage);
    for (k, v) in defines {
        opts.defines.insert(k.clone(), v.clone());
    }
    let module = naga::front::glsl::Frontend::default()
        .parse(&opts, src)
        .map_err(|e| e.emit_to_string(src))?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::all())
        .validate(&module)
        .map_err(|e| format!("{e:?}"))?;
    let wgsl = naga::back::wgsl::write_string(&module, &info, naga::back::wgsl::WriterFlags::empty())
        .map_err(|e| e.to_string())?;
    Ok((module, wgsl))
}

fn port_draw(vs: &str, fs: &str, defines: &[(String, String)]) -> Result<Ported, String> {
    // crimson-slash-hit's `finalizeOutColor` writes linear colour when its
    // `uEncodeSrgb` is 0 (dumped with `outputColorSpace: 'linear'`).
    let srgb_encoded_output = fs.contains("colorspace_fragment") || fs.contains("finalizeOutColor");
    let inc = Regex::new(r"#include\s*<\w+>").unwrap();
    let tex2d = Regex::new(r"\btexture2D\s*\(").unwrap();
    let vs = tex2d.replace_all(&inc.replace_all(&strip_precision(vs), ""), "texture(").to_string();
    let fs = tex2d.replace_all(&inc.replace_all(&strip_precision(fs), ""), "texture(").to_string();
    let mut uniforms = BTreeMap::new();
    let vs = take_uniforms(&vs, &mut uniforms);
    let fs = take_uniforms(&fs, &mut uniforms);
    for (n, t) in BUILTIN_UNIFORMS {
        if uses(&vs, n) || uses(&fs, n) {
            uniforms.entry(n.to_string()).or_insert(Uniform { ty: t.to_string(), name: n.to_string(), array: None });
        }
    }
    // Booleans cannot live in a uniform block in WGSL; the library only
    // declares them, so turn them into floats.
    let mut block = String::from("layout(set = 0, binding = 0, std140) uniform FxUniforms {\n");
    for u in uniforms.values() {
        let ty = if u.ty == "bool" { "float" } else { u.ty.as_str() };
        if ty.starts_with("sampler") {
            continue;
        }
        match u.array {
            Some(n) => writeln!(block, "    {ty} {}[{n}];", u.name).unwrap(),
            None => writeln!(block, "    {ty} {};", u.name).unwrap(),
        }
    }
    block.push_str("};\n");
    // Textures: group 1, a texture and a sampler each.
    let mut textures = Vec::new();
    for u in uniforms.values().filter(|u| u.ty.starts_with("sampler")) {
        let b = textures.len() * 2;
        writeln!(block, "layout(set = 1, binding = {b}) uniform texture2D {n}_tex;\nlayout(set = 1, binding = {}) uniform sampler {n}_smp;\n#define {n} sampler2D({n}_tex, {n}_smp)", b + 1, n = u.name).unwrap();
        textures.push(u.name.clone());
    }

    let (vs, mut attrs) = take_decls(&vs, "attribute");
    if uses(&vs, "instanceMatrix") && !attrs.iter().any(|a| a.1 == "instanceMatrix") {
        attrs.push(("mat4".into(), "instanceMatrix".into(), false));
    }
    for (n, t) in BUILTIN_ATTRS.iter().rev() {
        if uses(&vs, n) && !attrs.iter().any(|a| a.1 == *n) {
            attrs.insert(0, (t.to_string(), n.to_string(), false));
        }
    }
    attrs.sort_by_key(|a| (BUILTIN_ATTRS.iter().position(|b| b.0 == a.1).unwrap_or(9), a.1.clone()));
    let (vs, vary_v) = take_decls(&vs, "varying");
    let (fs, vary_f) = take_decls(&fs, "varying");
    let mut loc: BTreeMap<String, usize> = BTreeMap::new();
    for (i, v) in vary_v.iter().enumerate() {
        loc.insert(v.1.clone(), i);
    }
    let mut vhead = String::from("#version 450\n");
    vhead.push_str(&block);
    let mut inputs = Vec::new();
    let mut loc_next = 0;
    for (t, n, _) in &attrs {
        if t == "mat4" {
            // A mat4 attribute: four vec4 locations.
            for c in 0..4 {
                writeln!(vhead, "layout(location = {}) in vec4 {n}_{c};", loc_next + c).unwrap();
            }
            writeln!(vhead, "#define {n} mat4({n}_0, {n}_1, {n}_2, {n}_3)").unwrap();
            inputs.push(json!({"name": n, "location": loc_next, "components": 16}));
            loc_next += 4;
        } else {
            writeln!(vhead, "layout(location = {loc_next}) in {t} {n};").unwrap();
            inputs.push(json!({"name": n, "location": loc_next, "components": components(t)}));
            loc_next += 1;
        }
    }
    for (t, n, flat) in &vary_v {
        let q = if *flat || t.starts_with("int") || t.starts_with("ivec") { "flat " } else { "" };
        writeln!(vhead, "layout(location = {}) {q}out {t} {n};", loc[n]).unwrap();
    }
    let mut fhead = String::from("#version 450\n");
    fhead.push_str(&block);
    for (t, n, flat) in &vary_f {
        let l = *loc.get(n).ok_or_else(|| format!("varying {n} is not written by the vertex stage"))?;
        let q = if *flat || t.starts_with("int") || t.starts_with("ivec") { "flat " } else { "" };
        writeln!(fhead, "layout(location = {l}) {q}in {t} {n};").unwrap();
    }
    fhead.push_str("layout(location = 0) out vec4 fxFragColor;\n#define gl_FragColor fxFragColor\n");
    let vsrc = format!("{vhead}{vs}");
    let fsrc = format!("{fhead}{fs}");
    let (vm, vert) = translate(naga::ShaderStage::Vertex, &vsrc, defines).map_err(|e| format!("vertex: {e}"))?;
    let (_fm, mut frag) = translate(naga::ShaderStage::Fragment, &fsrc, defines).map_err(|e| format!("fragment: {e}"))?;
    // Without `#include <colorspace_fragment>`, three.js writes the colour
    // straight to the sRGB framebuffer: it is a display value. Fate's HDR
    // target is linear, so decode it.
    if !srgb_encoded_output {
        let ret = Regex::new(r"return FragmentOutput\((\w+)\);").unwrap();
        frag = ret.replace_all(&frag, "return FragmentOutput(fx_display_to_linear($1));").to_string();
        frag.push_str("\n// The library wrote this colour to an sRGB framebuffer unconverted.\nfn fx_display_to_linear(c: vec4<f32>) -> vec4<f32> {\n    let lo = c.rgb / 12.92;\n    let hi = pow((max(c.rgb, vec3<f32>(0.0)) + 0.055) / 1.055, vec3<f32>(2.4));\n    return vec4<f32>(select(hi, lo, c.rgb <= vec3<f32>(0.04045)), c.a);\n}\n");
    }

    // Uniform block layout from the vertex module (both stages share it).
    let mut out_uniforms = Vec::new();
    let mut block_size = 0;
    for (_, gv) in vm.global_variables.iter() {
        if gv.space != naga::AddressSpace::Uniform {
            continue;
        }
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(vm.to_ctx()).unwrap();
        block_size = layouter[gv.ty].size;
        if let naga::TypeInner::Struct { members, span } = &vm.types[gv.ty].inner {
            block_size = *span;
            for m in members {
                let size = layouter[m.ty].size;
                out_uniforms.push(json!({"name": m.name, "offset": m.offset, "size": size,
                    "type": uniforms.get(m.name.as_deref().unwrap_or("")).map(|u| u.ty.clone()),
                    "array": uniforms.get(m.name.as_deref().unwrap_or("")).and_then(|u| u.array)}));
            }
        }
    }
    let _ = vsrc;
    Ok(Ported { textures, vert, frag, uniforms: out_uniforms, block_size, inputs })
}

fn write_registry(root: &Path) {
    let dir = root.join("crates/render/src/vfx/ported");
    let mut ids: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    ids.sort();
    let mut out = String::from("//! Generated by tools/vfx-port; do not edit. Every ported library effect:\n//! its draw list and each draw's WGSL (the geometry streams from assets/vfx).\n\nuse super::PortedSource;\n\n/// Every ported effect, by library id.\npub const PORTED: &[PortedSource] = &[\n");
    for id in &ids {
        let d: Value = serde_json::from_str(&std::fs::read_to_string(dir.join(id).join("draws.json")).unwrap()).unwrap();
        let n = d["draws"].as_array().unwrap().len();
        writeln!(out, "    PortedSource {{\n        id: \"{id}\",\n        draws: include_str!(\"{id}/draws.json\"),\n        shaders: &[").unwrap();
        for k in 0..n {
            writeln!(out, "            (vfx_wgsl!(\"ported/{id}/{k}.vert.wgsl\"), vfx_wgsl!(\"ported/{id}/{k}.frag.wgsl\")),").unwrap();
        }
        out.push_str("        ],\n    },\n");
    }
    out.push_str("];\n");
    std::fs::write(dir.join("mod.rs"), out).unwrap();
    // The workspace's `cargo fmt --check` covers this file: format it here.
    let _ = std::process::Command::new("rustfmt")
        .args(["--edition", "2024"])
        .arg(dir.join("mod.rs"))
        .status();
}

/// Ports a GLSL3 post-process fragment shader (impact-frame): samplers become
/// texture and sampler bindings, float arrays of up to 4 become vec4s.
fn port_post(fs: &str) -> Result<(String, Vec<Value>, u32), String> {
    let inc = Regex::new(r"#include\s*<\w+>").unwrap();
    let mut fs = inc.replace_all(&strip_precision(fs), "").to_string();
    let mut uniforms = BTreeMap::new();
    fs = take_uniforms(&fs, &mut uniforms);
    let mut head = String::from("#version 450\n");
    let mut block = String::from("layout(set = 0, binding = 0, std140) uniform FxUniforms {\n");
    let mut binding = 1;
    for u in uniforms.values() {
        if u.ty == "sampler2D" {
            writeln!(head, "layout(set = 0, binding = {binding}) uniform texture2D {n}_tex;\nlayout(set = 0, binding = {}) uniform sampler {n}_smp;\n#define {n} sampler2D({n}_tex, {n}_smp)", binding + 1, n = u.name).unwrap();
            binding += 2;
            continue;
        }
        match (u.ty.as_str(), u.array) {
            ("float", Some(n)) if n <= 4 => {
                writeln!(block, "    vec4 {}_v;", u.name).unwrap();
                fs = Regex::new(&format!(r"\b{}\[", u.name)).unwrap().replace_all(&fs, format!("{}_v[", u.name).as_str()).to_string();
            }
            (t, Some(n)) => writeln!(block, "    {t} {}[{n}];", u.name).unwrap(),
            (t, None) => writeln!(block, "    {t} {};", u.name).unwrap(),
        }
    }
    block.push_str("};\n");
    fs = Regex::new(r"(?m)^\s*in\s+vec2\s+vUv\s*;").unwrap().replace(&fs, "layout(location = 0) in vec2 vUv;").to_string();
    fs = Regex::new(r"(?m)^\s*out\s+vec4\s+(\w+)\s*;").unwrap().replace(&fs, "layout(location = 0) out vec4 $1;").to_string();
    let src = format!("{head}{block}{fs}");
    let (m, wgsl) = translate(naga::ShaderStage::Fragment, &src, &[])?;
    // Three.js textures put v = 0 at the bottom, wgpu at the top: the shader
    // keeps its y-up uv and only texture reads flip.
    let wgsl = wgsl.replace("textureSampleLevel(", "fx_sample(")
        + "\n// Samples with three.js's bottom-left uv origin.\nfn fx_sample(t: texture_2d<f32>, s: sampler, uv: vec2<f32>, level: f32) -> vec4<f32> {\n    return textureSampleLevel(t, s, vec2<f32>(uv.x, 1.0 - uv.y), level);\n}\n";
    let mut out = Vec::new();
    let mut size = 0;
    for (_, gv) in m.global_variables.iter() {
        if gv.space != naga::AddressSpace::Uniform {
            continue;
        }
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(m.to_ctx()).unwrap();
        if let naga::TypeInner::Struct { members, span } = &m.types[gv.ty].inner {
            size = *span;
            for mem in members {
                out.push(json!({"name": mem.name, "offset": mem.offset, "size": layouter[mem.ty].size}));
            }
        }
    }
    Ok((wgsl, out, size))
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(String::as_str) == Some("post") {
        let d: Value = serde_json::from_str(&std::fs::read_to_string(&args[2]).unwrap()).unwrap();
        let dir = Path::new(&args[3]).join("crates/render/src/vfx/ported_post/impact-frame");
        std::fs::create_dir_all(&dir).unwrap();
        let names = ["passthrough", "brush", "clean", "terminal"];
        let mut layouts = serde_json::Map::new();
        for (i, m) in d["materials"].as_array().unwrap().iter().enumerate().skip(1) {
            let fs = uniform::patch("impact-frame", i, m["fragmentShader"].as_str().unwrap()).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            let (wgsl, u, size) = port_post(&fs).unwrap_or_else(|e| {
                eprintln!("impact-frame {}: {e}", names[i]);
                std::process::exit(1)
            });
            let header = format!("// Ported from the 00GameDevs VFX Library effect `impact-frame`, pass `{}`.\n// Generated by tools/vfx-port from the library's GLSL; do not edit by hand.\n{NOTICE}\n", names[i]);
            if let Err(e) = uniform::check(&wgsl) {
                eprintln!("impact-frame {}: {e}", names[i]);
                std::process::exit(1);
            }
            std::fs::write(dir.join(format!("{}.frag.wgsl", names[i])), format!("{header}{wgsl}")).unwrap();
            layouts.insert(names[i].to_string(), json!({"size": size, "uniforms": u}));
        }
        std::fs::write(dir.join("layout.json"), serde_json::to_string_pretty(&json!({"passes": layouts, "defaults": d["defaults"]})).unwrap()).unwrap();
        println!("impact-frame: {} passes", layouts.len());
        return;
    }
    let (dump, root) = (Path::new(&args[1]), Path::new(&args[2]));
    if args.len() == 3 {
        write_registry(root);
        return;
    }
    for id in &args[3..] {
        let d: Value = serde_json::from_str(&std::fs::read_to_string(dump.join(format!("{id}.json"))).unwrap()).unwrap();
        let dir = root.join("crates/render/src/vfx/ported").join(id);
        std::fs::create_dir_all(&dir).unwrap();
        let mut draws = Vec::new();
        let mut geo: Vec<u8> = Vec::new();
        geo.extend_from_slice(b"FVFX");
        geo.extend_from_slice(&1u32.to_le_bytes());
        let list = d["draws"].as_array().unwrap();
        geo.extend_from_slice(&(list.len() as u32).to_le_bytes());
        for (n, dr) in list.iter().enumerate() {
            let m = &dr["material"];
            let defines: Vec<(String, String)> = m["defines"]
                .as_object()
                .map(|o| o.iter().map(|(k, v)| (k.clone(), v.to_string())).collect())
                .unwrap_or_default();
            let fs = uniform::patch(id, n, m["fragmentShader"].as_str().unwrap()).unwrap_or_else(|e| {
                eprintln!("{e}");
                std::process::exit(1)
            });
            let p = match port_draw(m["vertexShader"].as_str().unwrap(), &fs, &defines) {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("{id} draw {n}: {e}");
                    std::process::exit(1);
                }
            };
            let header = format!("// Ported from the 00GameDevs VFX Library effect `{id}`, draw {n} ({}).\n// Generated by tools/vfx-port from the library's GLSL; do not edit by hand.\n{NOTICE}\n", dr["name"].as_str().unwrap_or(""));
            std::fs::write(dir.join(format!("{n}.vert.wgsl")), format!("{header}{}", p.vert)).unwrap();
            if let Err(e) = uniform::check(&p.frag) {
                eprintln!("{id} draw {n}: {e}");
                std::process::exit(1);
            }
            std::fs::write(dir.join(format!("{n}.frag.wgsl")), format!("{header}{}", p.frag)).unwrap();
            // Geometry: only the inputs the vertex stage reads.
            let attrs = dr["attrs"].as_object().unwrap();
            let used: Vec<&Value> = p.inputs.iter().collect();
            let verts = used
                .iter()
                .filter(|i| !attrs[i["name"].as_str().unwrap()]["instanced"].as_bool().unwrap())
                .map(|i| attrs[i["name"].as_str().unwrap()]["count"].as_u64().unwrap())
                .max()
                .unwrap_or(0);
            let max_inst = used
                .iter()
                .filter(|i| attrs[i["name"].as_str().unwrap()]["instanced"].as_bool().unwrap())
                .map(|i| attrs[i["name"].as_str().unwrap()]["count"].as_u64().unwrap())
                .max();
            let index: Vec<u32> = dr["index"].as_array().map(|a| a.iter().map(|x| x.as_u64().unwrap() as u32).collect()).unwrap_or_default();
            geo.extend_from_slice(&(verts as u32).to_le_bytes());
            geo.extend_from_slice(&(max_inst.unwrap_or(0) as u32).to_le_bytes());
            geo.extend_from_slice(&(index.len() as u32).to_le_bytes());
            geo.extend_from_slice(&(used.len() as u32).to_le_bytes());
            for i in &used {
                let name = i["name"].as_str().unwrap();
                let a = &attrs[name];
                geo.push(name.len() as u8);
                geo.extend_from_slice(name.as_bytes());
                geo.push(a["itemSize"].as_u64().unwrap() as u8);
                geo.push(u8::from(a["instanced"].as_bool().unwrap()));
                let data = a["data"].as_array().unwrap();
                geo.extend_from_slice(&(data.len() as u32).to_le_bytes());
                for x in data {
                    geo.extend_from_slice(&(x.as_f64().unwrap() as f32).to_le_bytes());
                }
            }
            for i in &index {
                geo.extend_from_slice(&i.to_le_bytes());
            }
            draws.push(json!({
                "draw": n, "name": dr["name"], "render_order": dr["renderOrder"],
                "instance_count": dr["instanceCount"], "matrix": dr["matrix"],
                "blending": m["blending"], "blend_src": m["blendSrc"], "blend_dst": m["blendDst"],
                "side": m["side"], "depth_write": m["depthWrite"], "depth_test": m["depthTest"],
                "transparent": m["transparent"], "defines": m["defines"],
                "uniform_block_size": p.block_size, "uniforms": p.uniforms, "inputs": p.inputs,
                "defaults": m["uniformValues"], "textures": p.textures,
            }));
        }
        std::fs::write(dir.join("draws.json"), serde_json::to_string_pretty(&json!({"id": id, "draws": draws})).unwrap()).unwrap();
        let assets = root.join("assets/vfx");
        std::fs::create_dir_all(&assets).unwrap();
        std::fs::write(assets.join(format!("{id}.vfxgeo")), &geo).unwrap();
        println!("{id}: {} draws, {} KB geometry", list.len(), geo.len() / 1024);
    }
    write_registry(root);
}
