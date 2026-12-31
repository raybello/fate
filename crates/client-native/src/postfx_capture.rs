//! `--postfx-gpu <json>` and `--postfx-capture <dir>`: GPU timing and
//! before/after screenshots for the post-processing stack.
//!
//! Measures post-stack GPU time (alternating post on/off frames so thermal
//! drift falls on both equally) across the busiest scenes:
//! - `world.sandbox` at night (22:00, sodium lamps + headlights + ambient glow)
//! - `activity.scrapyard_brawl` (12 vehicles in combat)
//! - `test.m1.autoplay` (Mission 1)

use std::path::Path;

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

struct SceneTiming {
    name: &'static str,
    scene: &'static str,
    with_post_ms: f64,
    without_post_ms: f64,
    delta_ms: f64,
    post_pass_ms: f64,
    passes: String,
}

fn time_scene(
    name: &'static str,
    scene: &'static str,
    time_opt: Option<&str>,
    size: (u32, u32),
    preset: PresetId,
    frames: u32,
) -> Result<(SceneTiming, bool, String)> {
    let (w, h) = size;
    let mut cfg = RenderConfig::new(w, h);
    cfg.vsync = false;
    cfg.preset = preset;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, scene, 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    if let Some(t) = time_opt
        && let Some(opt) = TimeOption::parse(t)
    {
        d.set_time(opt);
    }
    // Warm up streaming/sim for 60 ticks.
    for _ in 0..60 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }

    let (mut on, mut off, mut post_sum) = (Vec::new(), Vec::new(), Vec::new());
    let mut last_passes = String::new();
    let frames = frames.max(1);
    for k in 0..4 + 2 * frames {
        let post_on = k % 2 == 0;
        r.post_mut().enabled = post_on;
        // Freeze simulation (dt = 0) so alternating on/off frames render the
        // exact same camera and world state.
        let f = d.frame(&mut r, 0.0, "");
        let _ = r.capture(f);
        if k < 4 {
            continue;
        }
        let st = r.stats();
        let gpu = f64::from(st.gpu_total_ms().unwrap_or(0.0));
        if post_on {
            on.push(gpu);
            post_sum.push(f64::from(st.post_ms().unwrap_or(0.0)));
            last_passes = st
                .gpu_ms
                .iter()
                .map(|(l, v)| format!("{l}={v:.3}"))
                .collect::<Vec<_>>()
                .join(",");
        } else {
            off.push(gpu);
        }
    }
    r.post_mut().enabled = true;
    let with_post_ms = median(on);
    let without_post_ms = median(off);
    let timing = SceneTiming {
        name,
        scene,
        with_post_ms,
        without_post_ms,
        delta_ms: (with_post_ms - without_post_ms).max(0.0),
        post_pass_ms: median(post_sum),
        passes: last_passes,
    };
    Ok((timing, r.gpu_timing(), r.backend().name().to_string()))
}

/// `--postfx-gpu <json>`: measures post-stack GPU cost on the busiest scenes
/// (`world.sandbox` at night, `activity.scrapyard_brawl`, and `test.m1.autoplay`)
/// at `size` (default 1920x1080 for 1080p budget checks) and writes a JSON
/// report compatible with `fate-tools budget-check`.
pub fn gpu(out: &Path, size: (u32, u32), preset: PresetId, frames: u32) -> Result<()> {
    let cases = [
        ("sandbox_night", "world.sandbox", Some("22.0")),
        ("brawl", "activity.scrapyard_brawl", None),
        ("m1", "test.m1.autoplay", None),
    ];
    let mut results = Vec::with_capacity(cases.len());
    let mut has_timing = false;
    let mut backend = String::new();
    for (name, scene, time_opt) in cases {
        let (t, timing, b) = time_scene(name, scene, time_opt, size, preset, frames)?;
        has_timing = has_timing || timing;
        backend = b;
        results.push(t);
    }
    let worst_post_ms = results
        .iter()
        .map(|r| r.post_pass_ms)
        .fold(0.0f64, f64::max);
    let worst_delta_ms = results.iter().map(|r| r.delta_ms).fold(0.0f64, f64::max);
    let scenes_json: Vec<String> = results
        .iter()
        .map(|r| {
            format!(
                "\"{name}\": {{\"scene\": \"{scene}\", \"gpu_ms_with_post\": {with:.4}, \"gpu_ms_without_post\": {without:.4}, \"delta_ms\": {delta:.4}, \"post_span_ms\": {post:.4}, \"passes\": \"{passes}\"}}",
                name = r.name,
                scene = r.scene,
                with = r.with_post_ms,
                without = r.without_post_ms,
                delta = r.delta_ms,
                post = r.post_pass_ms,
                passes = r.passes,
            )
        })
        .collect();
    let json = format!(
        "{{\"post_gpu_ms\": {worst_post_ms:.4}, \"post_delta_ms\": {worst_delta_ms:.4}, \"preset\": \"{preset}\", \"size\": \"{w}x{h}\", \"timing\": {has_timing}, \"backend\": \"{backend}\", \"scenes\": {{{scenes}}}}}",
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

/// `--postfx-capture <dir>`: captures before/after stills (bloom off vs on)
/// of `render.showcase` at dusk and `world.sandbox` at night.
pub fn run(out: &Path, size: (u32, u32), preset: PresetId) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let (w, h) = size;
    let shots = [
        ("showcase-dusk", "render.showcase", Some("dusk"), 90u32),
        ("sandbox-night", "world.sandbox", Some("22.0"), 90u32),
    ];
    for (stem, scene, time_opt, warmup) in shots {
        let mut cfg = RenderConfig::new(w, h);
        cfg.vsync = false;
        cfg.preset = preset;
        let mut r = pollster::block_on(Renderer::headless(cfg))?;
        let mut d = Demo::new(&mut r, scene, 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        if let Some(t) = time_opt
            && let Some(opt) = TimeOption::parse(t)
        {
            d.set_time(opt);
        }
        for _ in 0..warmup {
            let _ = d.frame(&mut r, fate_core::DT_F64, "");
        }
        r.post_mut().enabled = false;
        let f_off = d.frame(&mut r, 0.0, "");
        crate::save_png(&out.join(format!("{stem}-off.png")), &r.capture(f_off))?;

        r.post_mut().enabled = true;
        // Let temporal volumetric history settle over a few frames.
        for _ in 0..6 {
            let f_warm = d.frame(&mut r, 0.0, "");
            let _ = r.capture(f_warm);
        }
        let f_on = d.frame(&mut r, 0.0, "");
        crate::save_png(&out.join(format!("{stem}-on.png")), &r.capture(f_on))?;

        if stem == "showcase-dusk" {
            r.trigger_ca_spike(0.018, 0.35);
            let f_spike = d.frame(&mut r, 0.0, "");
            crate::save_png(&out.join("lens-ca-spike.png"), &r.capture(f_spike))?;
            r.post_mut().ca.spike = 0.0;

            // Camera optics DoF captures: focus on the foreground pickup (~10 m).
            r.optics_mut().snap_focus(10.0);
            for (label, mode) in [
                ("dof-dialogue.png", fate_render::OpticsMode::Dialogue),
                ("dof-cutscene.png", fate_render::OpticsMode::Cutscene),
            ] {
                r.optics_mut().snap_mode(mode);
                let f_dof = d.frame(&mut r, 0.0, "");
                crate::save_png(&out.join(label), &r.capture(f_dof))?;
            }
            r.optics_mut().snap_mode(fate_render::OpticsMode::Gameplay);
        }
    }
    println!("wrote postfx captures to {}", out.display());
    Ok(())
}
