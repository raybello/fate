//! `--cull-gpu <json>` and `--cull-capture <dir>`: GPU-driven culling stress
//! benchmark and visual-parity captures for `world.sandbox` at 5× scatter
//! density (noon 12:00 and night 22:00) at 1080p with GPU timestamps.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use fate_render::day_night::TimeOption;
use fate_render::{PresetId, RenderConfig, Renderer};

use crate::demo::Demo;

fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

struct StressTiming {
    name: &'static str,
    density: u32,
    cpu_submit_before_ms: f64,
    cpu_submit_after_ms: f64,
    gpu_before_ms: f64,
    gpu_after_ms: f64,
    draws_before: u32,
    draws_after: u32,
    instances: u32,
    mdi: bool,
}

fn measure_case(
    name: &'static str,
    time_opt: &str,
    density: u32,
    size: (u32, u32),
    preset: PresetId,
    frames: u32,
) -> Result<(StressTiming, bool, String)> {
    let (w, h) = size;
    let mut cfg = RenderConfig::new(w, h);
    cfg.vsync = false;
    cfg.preset = preset;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "world.sandbox", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    d.foliage.density_scale = density;
    if let Some(opt) = TimeOption::parse(time_opt) {
        d.set_time(opt);
    }
    // Warm up streaming so all surrounding terrain and foliage cells are built.
    for _ in 0..120 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }

    let frames = frames.max(1);
    let mut run_mode = |gpu_on: bool| -> (f64, f64, u32, u32) {
        r.set_gpu_culling(gpu_on);
        r.set_hiz_culling(gpu_on);
        let mut cpu_ms = Vec::with_capacity(frames as usize);
        let mut gpu_ms = Vec::with_capacity(frames as usize);
        let mut draws = 0u32;
        let mut instances = 0u32;
        for k in 0..4 + frames {
            let t0 = Instant::now();
            let f = d.frame(&mut r, 0.0, "");
            r.render_offscreen(f);
            let submit_ms = t0.elapsed().as_secs_f64() * 1000.0;
            r.wait_idle();
            if k >= 4 {
                let st = r.stats();
                cpu_ms.push(submit_ms);
                if let Some(g) = st.gpu_total_ms() {
                    gpu_ms.push(f64::from(g));
                }
                draws = st.draw_calls;
                instances = st.instances;
            }
        }
        (median(cpu_ms), median(gpu_ms), draws, instances)
    };

    let (cpu_before, gpu_before, draws_before, _) = run_mode(false);
    let (cpu_after, gpu_after, draws_after, instances) = run_mode(true);

    Ok((
        StressTiming {
            name,
            density,
            cpu_submit_before_ms: cpu_before,
            cpu_submit_after_ms: cpu_after,
            gpu_before_ms: gpu_before,
            gpu_after_ms: gpu_after,
            draws_before,
            draws_after,
            instances,
            mdi: r.multi_draw_indirect(),
        },
        r.gpu_timing(),
        r.backend().name().to_string(),
    ))
}

/// `--cull-gpu <json>`: measures `world.sandbox` at 5× scatter density (noon
/// and night) at `size` (1920×1080) with GPU timestamps, comparing CPU culling
/// against GPU-driven culling + Hi-Z + indirect draw.
pub fn gpu(out: &Path, size: (u32, u32), preset: PresetId, frames: u32) -> Result<()> {
    let cases = [
        ("sandbox_1x_noon", "12.0", 1u32),
        ("sandbox_5x_noon", "12.0", 5u32),
        ("sandbox_5x_night", "22.0", 5u32),
    ];
    let mut results = Vec::with_capacity(cases.len());
    let mut has_timing = false;
    let mut backend = String::new();
    for (name, time_opt, density) in cases {
        let (t, timing, b) = measure_case(name, time_opt, density, size, preset, frames)?;
        has_timing = has_timing || timing;
        backend = b;
        results.push(t);
    }
    let noon_5x = results
        .iter()
        .find(|r| r.name == "sandbox_5x_noon")
        .map_or(0.0, |r| r.gpu_after_ms);
    let night_5x = results
        .iter()
        .find(|r| r.name == "sandbox_5x_night")
        .map_or(0.0, |r| r.gpu_after_ms);

    let scenes_json: Vec<String> = results
        .iter()
        .map(|r| {
            format!(
                "\"{name}\": {{\"density\": {density}, \"instances\": {inst}, \"cpu_before_ms\": {cb:.3}, \"cpu_after_ms\": {ca:.3}, \"gpu_before_ms\": {gb:.3}, \"gpu_after_ms\": {ga:.3}, \"draws_before\": {db}, \"draws_after\": {da}, \"mdi\": {mdi}}}",
                name = r.name,
                density = r.density,
                inst = r.instances,
                cb = r.cpu_submit_before_ms,
                ca = r.cpu_submit_after_ms,
                gb = r.gpu_before_ms,
                ga = r.gpu_after_ms,
                db = r.draws_before,
                da = r.draws_after,
                mdi = r.mdi,
            )
        })
        .collect();
    let json = format!(
        "{{\"cull_stress_noon_ms\": {noon_5x:.3}, \"cull_stress_night_ms\": {night_5x:.3}, \"preset\": \"{preset}\", \"size\": \"{w}x{h}\", \"timing\": {has_timing}, \"backend\": \"{backend}\", \"scenes\": {{{scenes}}}}}",
        preset = preset.name(),
        w = size.0,
        h = size.1,
        scenes = scenes_json.join(", "),
    );
    println!("{json}");
    if let Some(parent) = out.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(out, json + "\n")?;
    Ok(())
}

/// `--cull-capture <dir>`: captures before/after 1080p stills (CPU cull vs
/// GPU cull + Hi-Z) of `world.sandbox` at 5× scatter density at noon and night.
pub fn run(out: &Path, size: (u32, u32), preset: PresetId) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let (w, h) = size;
    for (stem, time_opt) in [("cull-5x-noon", "12.0"), ("cull-5x-night", "22.0")] {
        let mut cfg = RenderConfig::new(w, h);
        cfg.vsync = false;
        cfg.preset = preset;
        let mut r = pollster::block_on(Renderer::headless(cfg))?;
        let mut d = Demo::new(&mut r, "world.sandbox", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.foliage.density_scale = 5;
        if let Some(opt) = TimeOption::parse(time_opt) {
            d.set_time(opt);
        }
        for _ in 0..120 {
            let _ = d.frame(&mut r, fate_core::DT_F64, "");
        }

        r.set_gpu_culling(false);
        let f_cpu = d.frame(&mut r, 0.0, "");
        crate::save_png(&out.join(format!("{stem}-cpu.png")), &r.capture(f_cpu))?;

        r.set_gpu_culling(true);
        r.set_hiz_culling(true);
        // Frame 1 populates Hi-Z; frame 2 captures with Hi-Z occlusion active.
        let f_warm = d.frame(&mut r, 0.0, "");
        let _ = r.capture(f_warm);
        let f_gpu = d.frame(&mut r, 0.0, "");
        crate::save_png(&out.join(format!("{stem}-gpu.png")), &r.capture(f_gpu))?;
    }
    println!("wrote gpu-culling captures to {}", out.display());
    Ok(())
}
