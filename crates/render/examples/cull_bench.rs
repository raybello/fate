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
    for &(label, gpu) in &[("CPU cull", false), ("GPU cull", true)] {
        r.set_gpu_culling(gpu);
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

fn main() {
    for &n in &[1_000, 10_000, 50_000] {
        bench_count(n);
    }
}
