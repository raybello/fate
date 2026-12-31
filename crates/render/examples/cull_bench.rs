//! Micro-benchmark comparing CPU culling vs GPU-driven culling + indirect
//! draw at 1080p across increasing instance counts (1k, 10k, 50k).

use std::time::Instant;

use fate_core::{Mat4, Vec3};
use fate_render::{
    Camera, MaterialDesc, MeshData, PresetId, RenderConfig, Renderer, StaticInstance,
};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

fn bench_count(count: usize) {
    let mut cfg = RenderConfig::new(1920, 1080);
    cfg.vsync = false;
    cfg.preset = PresetId::Medium;
    let mut r = pollster::block_on(Renderer::headless(cfg)).expect("headless renderer");

    // 8 distinct meshes x 4 materials so batching/MDI has realistic variety.
    let meshes: Vec<_> = (0..8)
        .map(|k| {
            let s = 0.6 + k as f32 * 0.15;
            r.upload_mesh(&MeshData::cuboid(Vec3::new(s, s * 1.4, s)))
        })
        .collect();
    let mats: Vec<_> = [
        [0.45, 0.55, 0.25],
        [0.52, 0.44, 0.35],
        [0.35, 0.38, 0.40],
        [0.65, 0.58, 0.42],
    ]
    .iter()
    .map(|&rgb| r.upload_material(&MaterialDesc::solid(rgb)))
    .collect();

    let side = (count as f32).sqrt().ceil() as usize;
    let mut instances = Vec::with_capacity(count);
    for i in 0..count {
        let gx = (i % side) as f32 - side as f32 * 0.5;
        let gz = (i / side) as f32 - side as f32 * 0.5;
        let pos = Vec3::new(gx * 3.2, 0.5, gz * 3.2);
        instances.push(StaticInstance {
            mesh: meshes[i % meshes.len()],
            material: mats[i % mats.len()],
            transform: Mat4::from_translation(pos),
            sway_m: if i % 3 == 0 { 0.15 } else { 0.0 },
            tint: [1.0; 3],
        });
    }
    let group = r.upload_instance_group(&instances);
    let cam = Camera::look_at(Vec3::new(0.0, 12.0, 35.0), Vec3::new(0.0, 2.0, -40.0));

    let frames = 15u32;
    for &(label, gpu, hiz) in &[
        ("CPU cull", false, false),
        ("GPU cull", true, false),
        ("GPU+HiZ ", true, true),
    ] {
        r.set_gpu_culling(gpu);
        r.set_hiz_culling(hiz);
        let mut cpu_ms = Vec::new();
        let mut gpu_ms = Vec::new();
        let mut draws = 0u32;
        for k in 0..frames + 3 {
            let t0 = Instant::now();
            let mut f = r.begin_frame(&cam);
            f.draw_instance_group(group);
            let _ = r.capture(f);
            let dt = t0.elapsed().as_secs_f64() * 1000.0;
            if k >= 3 {
                let st = r.stats();
                cpu_ms.push(dt);
                if let Some(g) = st.gpu_total_ms() {
                    gpu_ms.push(f64::from(g));
                }
                draws = st.draw_calls;
            }
        }
        println!(
            "{count:>6} inst | {label:<8} | total+readback: {:>6.2} ms | gpu: {:>6.2} ms | draws: {draws:>4} | mdi={}",
            median(cpu_ms),
            if gpu_ms.is_empty() {
                0.0
            } else {
                median(gpu_ms)
            },
            r.multi_draw_indirect()
        );
    }
}

fn bench_occluded(count: usize) {
    let mut cfg = RenderConfig::new(1920, 1080);
    cfg.vsync = false;
    cfg.preset = PresetId::Medium;
    let mut r = pollster::block_on(Renderer::headless(cfg)).expect("headless renderer");

    let wall = r.upload_mesh(&MeshData::cuboid(Vec3::new(80.0, 30.0, 1.0)));
    // ~256-triangle prop mesh (typical rock/tree LOD) hidden behind the ridge wall.
    let cube = r.upload_mesh(&MeshData::sphere(0.8, 16));
    let mat_wall = r.upload_material(&MaterialDesc::solid([0.35, 0.38, 0.42]));
    let mat_prop = r.upload_material(&MaterialDesc::solid([0.55, 0.48, 0.32]));

    let mut instances = Vec::with_capacity(count + 1);
    instances.push(StaticInstance {
        mesh: wall,
        material: mat_wall,
        transform: Mat4::from_translation(Vec3::new(0.0, 10.0, 5.0)),
        sway_m: 0.0,
        tint: [1.0; 3],
    });
    let side = (count as f32).sqrt().ceil() as usize;
    for i in 0..count {
        let gx = (i % side) as f32 - side as f32 * 0.5;
        let gz = (i / side) as f32;
        instances.push(StaticInstance {
            mesh: cube,
            material: mat_prop,
            transform: Mat4::from_translation(Vec3::new(gx * 0.4, 2.0, -5.0 - gz * 0.4)),
            sway_m: 0.0,
            tint: [1.0; 3],
        });
    }
    let group = r.upload_instance_group(&instances);
    let cam = Camera::look_at(Vec3::new(0.0, 6.0, 20.0), Vec3::new(0.0, 6.0, -10.0));

    let frames = 15u32;
    for &(label, gpu, hiz) in &[
        ("CPU cull", false, false),
        ("GPU cull", true, false),
        ("GPU+HiZ ", true, true),
    ] {
        r.set_gpu_culling(gpu);
        r.set_hiz_culling(hiz);
        let mut gpu_ms = Vec::new();
        let mut scene_ms = Vec::new();
        let mut hiz_ms = Vec::new();
        for k in 0..frames + 3 {
            let mut f = r.begin_frame(&cam);
            f.draw_instance_group(group);
            let _ = r.capture(f);
            if k >= 3 {
                let st = r.stats();
                if let Some(g) = st.gpu_total_ms() {
                    gpu_ms.push(f64::from(g));
                }
                if let Some(&(_, s)) = st.gpu_ms.iter().find(|(l, _)| *l == "scene") {
                    scene_ms.push(f64::from(s));
                }
                if let Some(&(_, hz)) = st.gpu_ms.iter().find(|(l, _)| *l == "hiz") {
                    hiz_ms.push(f64::from(hz));
                }
            }
        }
        println!(
            "{count:>6} occl | {label:<8} | gpu: {:>6.2} ms | scene: {:>5.2} ms | hiz: {:>4.2} ms",
            if gpu_ms.is_empty() {
                0.0
            } else {
                median(gpu_ms)
            },
            if scene_ms.is_empty() {
                0.0
            } else {
                median(scene_ms)
            },
            if hiz_ms.is_empty() {
                0.0
            } else {
                median(hiz_ms)
            }
        );
    }
}

fn main() {
    for &n in &[1_000, 10_000, 50_000] {
        bench_count(n);
    }
    bench_occluded(50_000);
}
