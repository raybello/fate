//! FATE-119: the sim needs only each vehicle glb's node tree, vertex
//! positions and triangles, not its textures, normals or UVs (about 75 % of
//! the bytes). This writes a geometry-only copy of every
//! `assets/vehicles/*/*.glb` and `assets/weapons/*/*.glb` (FATE-49) into `OUT_DIR/sim/`, which `content::MODELS`
//! embeds; clients stream the full glb for drawing. Node order, names,
//! transforms, positions and indices are copied unchanged, so the sim's
//! `Model` is identical (a test in `content.rs` checks it).

use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

fn chunks(bytes: &[u8], path: &Path) -> (Value, Vec<u8>) {
    let u32_at = |o: usize| u32::from_le_bytes(bytes[o..o + 4].try_into().unwrap()) as usize;
    assert!(
        bytes.len() >= 20 && &bytes[0..4] == b"glTF",
        "{}: not a glb",
        path.display()
    );
    let json_len = u32_at(12);
    let json: Value = serde_json::from_slice(&bytes[20..20 + json_len])
        .unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let at = 20 + json_len;
    let bin = if at + 8 <= bytes.len() {
        let n = u32_at(at);
        bytes[at + 8..at + 8 + n].to_vec()
    } else {
        Vec::new()
    };
    (json, bin)
}

/// The geometry-only glb of `bytes`. With `hulls_only` (the weapons,
/// FATE-49) only the `COL_*` nodes keep a mesh: the sim reads a weapon's
/// node tree, hulls and anchors, and the clients stream the full glb to
/// draw it, so its render meshes would only grow the wasm.
fn strip(bytes: &[u8], path: &Path, hulls_only: bool) -> Vec<u8> {
    let (mut doc, bin) = chunks(bytes, path);
    if hulls_only {
        hull_meshes_only(&mut doc);
    }
    let accessors = doc["accessors"].as_array().cloned().unwrap_or_default();
    let views = doc["bufferViews"].as_array().cloned().unwrap_or_default();
    let mut new_acc: Vec<Value> = Vec::new();
    let mut acc_map: Vec<Option<usize>> = vec![None; accessors.len()];
    let mut view_map: Vec<Option<usize>> = vec![None; views.len()];
    let mut new_views: Vec<Value> = Vec::new();
    let mut new_bin: Vec<u8> = Vec::new();
    let mut keep = |a: usize,
                    new_acc: &mut Vec<Value>,
                    new_views: &mut Vec<Value>,
                    new_bin: &mut Vec<u8>|
     -> usize {
        if let Some(n) = acc_map[a] {
            return n;
        }
        let mut acc = accessors[a].clone();
        assert!(
            acc.get("sparse").is_none(),
            "{}: sparse accessors are not supported",
            path.display()
        );
        if let Some(v) = acc["bufferView"].as_u64().map(|v| v as usize) {
            let nv = *view_map[v].get_or_insert_with(|| {
                let view = &views[v];
                let off = view["byteOffset"].as_u64().unwrap_or(0) as usize;
                let len = view["byteLength"].as_u64().unwrap() as usize;
                while !new_bin.len().is_multiple_of(4) {
                    new_bin.push(0);
                }
                let mut nvw = Map::new();
                nvw.insert("buffer".into(), json!(0));
                nvw.insert("byteOffset".into(), json!(new_bin.len()));
                nvw.insert("byteLength".into(), json!(len));
                if let Some(s) = view.get("byteStride") {
                    nvw.insert("byteStride".into(), s.clone());
                }
                if let Some(t) = view.get("target") {
                    nvw.insert("target".into(), t.clone());
                }
                new_bin.extend_from_slice(&bin[off..off + len]);
                new_views.push(Value::Object(nvw));
                new_views.len() - 1
            });
            acc["bufferView"] = json!(nv);
        }
        new_acc.push(acc);
        acc_map[a] = Some(new_acc.len() - 1);
        new_acc.len() - 1
    };
    if let Some(meshes) = doc["meshes"].as_array_mut() {
        for mesh in meshes {
            for prim in mesh["primitives"].as_array_mut().into_iter().flatten() {
                let pos = prim["attributes"]["POSITION"].as_u64().map(|a| a as usize);
                let idx = prim["indices"].as_u64().map(|a| a as usize);
                let mut out = Map::new();
                let mut attrs = Map::new();
                if let Some(p) = pos {
                    attrs.insert(
                        "POSITION".into(),
                        json!(keep(p, &mut new_acc, &mut new_views, &mut new_bin)),
                    );
                }
                out.insert("attributes".into(), Value::Object(attrs));
                if let Some(i) = idx {
                    out.insert(
                        "indices".into(),
                        json!(keep(i, &mut new_acc, &mut new_views, &mut new_bin)),
                    );
                }
                if let Some(m) = prim.get("mode") {
                    out.insert("mode".into(), m.clone());
                }
                *prim = Value::Object(out);
            }
        }
    }
    while !new_bin.len().is_multiple_of(4) {
        new_bin.push(0);
    }
    let obj = doc.as_object_mut().expect("glTF root is an object");
    for k in [
        "images",
        "textures",
        "samplers",
        "materials",
        "extensionsUsed",
        "extensionsRequired",
    ] {
        obj.remove(k);
    }
    obj.insert("accessors".into(), Value::Array(new_acc));
    obj.insert("bufferViews".into(), Value::Array(new_views));
    obj.insert("buffers".into(), json!([{ "byteLength": new_bin.len() }]));

    let mut text = serde_json::to_vec(&doc).expect("json");
    while !text.len().is_multiple_of(4) {
        text.push(b' ');
    }
    let total = 12 + 8 + text.len() + 8 + new_bin.len();
    let mut out = Vec::with_capacity(total);
    out.extend_from_slice(b"glTF");
    out.extend_from_slice(&2u32.to_le_bytes());
    out.extend_from_slice(&(total as u32).to_le_bytes());
    out.extend_from_slice(&(text.len() as u32).to_le_bytes());
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(&text);
    out.extend_from_slice(&(new_bin.len() as u32).to_le_bytes());
    out.extend_from_slice(b"BIN\0");
    out.extend_from_slice(&new_bin);
    out
}

/// Drops the mesh of every node not named `COL_*`, and the meshes no node
/// uses then, renumbering the rest.
fn hull_meshes_only(doc: &mut Value) {
    let meshes = doc["meshes"].as_array().cloned().unwrap_or_default();
    let mut map: Vec<Option<usize>> = vec![None; meshes.len()];
    let mut kept: Vec<Value> = Vec::new();
    for node in doc["nodes"].as_array_mut().into_iter().flatten() {
        let Some(m) = node["mesh"].as_u64().map(|m| m as usize) else {
            continue;
        };
        let hull = node["name"].as_str().is_some_and(|n| n.starts_with("COL_"));
        let obj = node.as_object_mut().expect("node is an object");
        if !hull {
            obj.remove("mesh");
            continue;
        }
        let n = *map[m].get_or_insert_with(|| {
            kept.push(meshes[m].clone());
            kept.len() - 1
        });
        obj.insert("mesh".into(), json!(n));
    }
    doc["meshes"] = Value::Array(kept);
}

/// FATE-134: the scenario registry, assembled from the files in
/// `src/scenarios/`. Each `*.rs` file there except `mod.rs` becomes a module
/// (`#[path]`, so the files stay where they are), its public items are
/// re-exported, and its `scenarios()` function, when it has one, joins the
/// list `scenarios::registry` reads. Adding a scenario touches no shared file.
fn scenarios(manifest: &Path) {
    let dir = manifest.join("src/scenarios");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
        .expect("src/scenarios")
        .filter_map(Result::ok)
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "rs"))
        .filter(|p| p.file_name().is_some_and(|n| n != "mod.rs"))
        .collect();
    files.sort();
    let mut decls = String::new();
    let mut calls = String::new();
    for f in &files {
        println!("cargo:rerun-if-changed={}", f.display());
        let name = f.file_stem().unwrap().to_string_lossy().to_string();
        let text = std::fs::read_to_string(f).expect("read scenario module");
        decls.push_str(&format!(
            "#[path = {:?}]\nmod {name};\n#[allow(unused_imports)]\npub use {name}::*;\n",
            f.display().to_string()
        ));
        if text.contains("pub(super) fn scenarios() -> Vec<super::Factory>") {
            calls.push_str(&format!("    all.extend({name}::scenarios());\n"));
        }
    }
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("scenarios.rs");
    let code = format!(
        "// Generated by crates/game/build.rs from src/scenarios/*.rs (FATE-134).\n{decls}\n/// Every scenario module's factories, in file order.\nfn discovered() -> Vec<Factory> {{\n    let mut all: Vec<Factory> = Vec::new();\n{calls}    all\n}}\n"
    );
    if std::fs::read_to_string(&out).ok().as_deref() != Some(code.as_str()) {
        std::fs::write(&out, code).expect("write scenarios.rs");
    }
}

/// FATE-136: the solo store's rules (`data/meta.ron` and its companions)
/// and content bundle (`backend/spacetime/content/content.ron`), parsed here
/// and written as one bincode file, `OUT_DIR/meta.bin`, which
/// `meta_bridge::solo_parts` decodes: the web build carries no RON parser
/// for them.
fn meta_bundle(root: &Path) {
    let read = |rel: &str| {
        let p = root.join(rel);
        println!("cargo:rerun-if-changed={}", p.display());
        std::fs::read_to_string(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))
    };
    let rules = fate_meta::MetaRules::from_ron(
        &read("data/meta.ron"),
        &read("data/rarity.ron"),
        &read("data/crafting.ron"),
        &read("data/garage.ron"),
        &read("data/economy.ron"),
    )
    .unwrap_or_else(|e| panic!("data/meta.ron and its companions: {e}"));
    let content: fate_meta::content::Content =
        ron::from_str(&read("backend/spacetime/content/content.ron"))
            .unwrap_or_else(|e| panic!("backend/spacetime/content/content.ron: {e}"));
    let bytes = fate_meta::content::encode_solo_bundle(&rules, &content);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("meta.bin");
    std::fs::write(&out, bytes).unwrap_or_else(|e| panic!("{}: {e}", out.display()));
}

/// Embed structures in filename order so both clients and the server see the same catalog.
fn structures(root: &Path) {
    let dir = root.join("data/structures");
    println!("cargo:rerun-if-changed={}", dir.display());
    let mut files: Vec<_> = std::fs::read_dir(&dir)
        .expect("read data/structures")
        .map(|entry| entry.expect("structure directory entry").path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "ron"))
        .collect();
    files.sort();
    let mut entries = String::new();
    for file in files {
        let name = file
            .file_name()
            .unwrap()
            .to_str()
            .expect("UTF-8 structure filename");
        let key = format!("data/structures/{name}");
        entries.push_str(&format!("({key:?}, include_str!({file:?})),\n"));
    }
    let out = PathBuf::from(std::env::var_os("OUT_DIR").unwrap()).join("structures.rs");
    std::fs::write(out, format!("&[{entries}]")).expect("write structure catalog");
}

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    scenarios(&manifest);
    let root = manifest.join("../..");
    structures(&root);
    meta_bundle(&root);
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("sim");
    // Vehicles, the structures' props (FATE-98) and the weapons (FATE-49).
    let mut dirs: Vec<PathBuf> = Vec::new();
    for top in ["assets/vehicles", "assets/props", "assets/weapons"] {
        let top = root.join(top);
        println!("cargo:rerun-if-changed={}", top.display());
        let Ok(rd) = std::fs::read_dir(&top) else {
            continue;
        };
        dirs.extend(
            rd.filter_map(Result::ok)
                .map(|e| e.path())
                .filter(|p| p.is_dir()),
        );
    }
    dirs.sort();
    for dir in dirs {
        println!("cargo:rerun-if-changed={}", dir.display());
        let mut files: Vec<PathBuf> = std::fs::read_dir(&dir)
            .expect("model dir")
            .filter_map(Result::ok)
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "glb"))
            .collect();
        files.sort();
        for f in files {
            println!("cargo:rerun-if-changed={}", f.display());
            let rel = f.strip_prefix(&root).expect("under the repo");
            let dst = out.join(rel);
            std::fs::create_dir_all(dst.parent().unwrap()).expect("mkdir");
            let bytes = std::fs::read(&f).expect("read glb");
            let hulls_only = rel.starts_with("assets/weapons");
            std::fs::write(&dst, strip(&bytes, &f, hulls_only)).expect("write glb");
        }
    }
}
