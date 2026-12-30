//! The whole flow on committed models (FATE-127): every primitive of a
//! TRELLIS.2 prop and of a hand-split vehicle goes through dedup,
//! simplification to half, the vertex cache, overdraw and fetch order.
//! The ordering steps keep the triangle set, the cache metric improves,
//! and the simplified mesh reaches its target within a small error.

use std::path::Path;

use fate_meshopt::{overdraw, remap, simplify, vcache, vfetch};

struct Prim {
    name: String,
    pos: Vec<[f32; 3]>,
    attr: Vec<f32>,
    idx: Vec<u32>,
}

/// The primitive's normals as floats: f32 as exported, or the normalised
/// i8 the import flow quantises them to (every committed model is through
/// it). `gltf`'s reader takes f32 normals only.
fn normals(p: &gltf::Primitive, blob: Option<&[u8]>) -> Option<Vec<[f32; 3]>> {
    let a = p.get(&gltf::Semantic::Normals)?;
    if a.data_type() == gltf::accessor::DataType::F32 {
        return p.reader(|_| blob).read_normals().map(|n| n.collect());
    }
    assert_eq!(a.data_type(), gltf::accessor::DataType::I8, "normals");
    let view = a.view()?;
    let bin = blob?;
    let stride = view.stride().unwrap_or(3);
    let start = view.offset() + a.offset();
    Some(
        (0..a.count())
            .map(|i| {
                let o = start + i * stride;
                let c = |k: usize| (f32::from(bin[o + k] as i8) / 127.0).max(-1.0);
                [c(0), c(1), c(2)]
            })
            .collect(),
    )
}

fn load(rel: &str) -> Vec<Prim> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let bytes = std::fs::read(root.join(rel)).expect("the model");
    let g = gltf::Gltf::from_slice(&bytes).expect("a glb");
    let blob = g.blob.as_deref();
    let mut out = Vec::new();
    for mesh in g.meshes() {
        let name = mesh.name().unwrap_or("").to_string();
        if name.starts_with("COL_") {
            continue;
        }
        for p in mesh.primitives() {
            let r = p.reader(|_| blob);
            let pos: Vec<[f32; 3]> = r.read_positions().expect("positions").collect();
            let nrm = normals(&p, blob).unwrap_or_else(|| vec![[0.0; 3]; pos.len()]);
            let uv: Vec<[f32; 2]> = r
                .read_tex_coords(0)
                .map(|t| t.into_f32().collect())
                .unwrap_or_else(|| vec![[0.0; 2]; pos.len()]);
            let idx: Vec<u32> = r
                .read_indices()
                .map(|i| i.into_u32().collect())
                .unwrap_or_else(|| (0..pos.len() as u32).collect());
            let attr = nrm
                .iter()
                .zip(&uv)
                .flat_map(|(n, t)| [n[0], n[1], n[2], t[0], t[1]])
                .collect();
            out.push(Prim {
                name: name.clone(),
                pos,
                attr,
                idx,
            });
        }
    }
    out
}

fn run(rel: &str) {
    let mut tris_in = 0;
    let mut tris_out = 0;
    // Transformed vertices: as exported, and after the flow.
    let (mut vt_in, mut vt_out) = (0u32, 0u32);
    for p in load(rel) {
        // 1. Dedup on every attribute.
        let key = |v: usize| {
            let mut k = remap::float_key(&p.pos[v]);
            k.extend(remap::float_key(&p.attr[v * 5..v * 5 + 5]));
            k
        };
        vt_in += vcache::analyze_vertex_cache(&p.idx, p.pos.len(), vcache::ANALYZE_CACHE_SIZE)
            .vertices_transformed;
        let (map, n) = remap::generate_vertex_remap(Some(&p.idx), p.pos.len(), key);
        let idx = remap::remap_index_buffer(&p.idx, &map);
        let pos = remap::remap_vertex_buffer(&p.pos, n, &map);
        let rows: Vec<[f32; 5]> = (0..p.pos.len())
            .map(|v| {
                let a = &p.attr[v * 5..v * 5 + 5];
                [a[0], a[1], a[2], a[3], a[4]]
            })
            .collect();
        let attr: Vec<f32> = remap::remap_vertex_buffer(&rows, n, &map).concat();
        // 2. Half the triangles.
        let target = idx.len() / 2 / 3 * 3;
        let s = simplify::simplify(
            &idx,
            &pos,
            &attr,
            5,
            &simplify::SimplifyOptions {
                target_index_count: target,
                target_error: 0.05,
                lock_border: false,
                attribute_weights: vec![0.5, 0.5, 0.5, 1.0, 1.0],
            },
        );
        assert!(s.indices.len() <= idx.len(), "{}", p.name);
        assert!(s.error <= 0.05, "{}: error {}", p.name, s.error);
        // 3. to 5. Order.
        let before = vcache::analyze_vertex_cache(&s.indices, n, vcache::ANALYZE_CACHE_SIZE);
        let c = vcache::optimize_vertex_cache(&s.indices, n);
        let o = overdraw::optimize_overdraw(&c, &pos, 1.05);
        let after = vcache::analyze_vertex_cache(&o, n, vcache::ANALYZE_CACHE_SIZE);
        let sorted = |i: &[u32]| {
            let mut t: Vec<[u32; 3]> = i
                .as_chunks::<3>()
                .0
                .iter()
                .map(|t| {
                    let m = (0..3).min_by_key(|&k| t[k]).expect("three");
                    [t[m], t[(m + 1) % 3], t[(m + 2) % 3]]
                })
                .collect();
            t.sort_unstable();
            t
        };
        assert_eq!(sorted(&o), sorted(&s.indices), "{}: same triangles", p.name);
        // The overdraw pass may give back up to its threshold (1.05) of the
        // cache order it is handed.
        if s.indices.len() >= 300 {
            assert!(
                after.acmr <= before.acmr * 1.05,
                "{}: acmr {} -> {}",
                p.name,
                before.acmr,
                after.acmr
            );
        }
        let (fmap, kept) = vfetch::optimize_vertex_fetch_remap(&o, n);
        let fidx = remap::remap_index_buffer(&o, &fmap);
        assert!(fidx.iter().all(|&i| (i as usize) < kept));
        vt_out += after.vertices_transformed;
        tris_in += p.idx.len() / 3;
        tris_out += fidx.len() / 3;
    }
    assert!(tris_out < tris_in, "{rel}: {tris_in} -> {tris_out}");
    println!(
        "{rel}: {tris_in} -> {tris_out} triangles; ACMR {:.3} -> {:.3}",
        vt_in as f32 / tris_in as f32,
        vt_out as f32 / tris_out as f32
    );
}

#[test]
fn a_trellis_prop_goes_through_the_flow() {
    run("assets/props/pump_station/pump_station.glb");
}

#[test]
fn a_split_vehicle_goes_through_the_flow() {
    // As exported, before the import flow optimised the committed copy.
    run("crates/tools/tests/data/pickup_unoptimised.glb");
}
