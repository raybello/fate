//! `--weather-capture <dir>` (FATE-160): the open world's weather, headless
//! in `world.sandbox`. Writes into `<dir>`:
//!
//! - `weather-<view>-<weather>-<day|night>.png` (1280 × 720): a mesa road
//!   clear and in a dust storm, a plains road clear and after rain (wet
//!   asphalt and puddles);
//! - `weather-dust.gif` and `weather-rain.gif` (480 × 270, 15 fps): each
//!   view by day, the camera orbiting slowly;
//! - `weather-cost.json`: for each view and hour, the GPU and CPU frame
//!   time with the weather off and on, alternating every frame on one build
//!   so drift and load fall on both alike (medians of `--frames` frames each
//!   way, 60 by default), and the weather's live particles.
//!
//! Frames advance by exactly 1/60 s and the weather's draws come from a
//! counter, so the captures are the same every run.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use fate_core::{InputFrame, Vec2, Vec3};
use fate_game::foliage::Foliage;
use fate_render::day_night::TimeOption;
use fate_render::{RenderConfig, Renderer};
use fate_world::worldgen::{Biome, Generator};

use crate::demo::{Demo, LiveInput};
use crate::world_capture::{View, aim, on_road, record, settle};

/// A straight, level stretch of road in `biome`: the car on it, the camera
/// low beside it looking along.
fn road_view(g: &Generator, biome: Biome, name: &str) -> Result<View> {
    let net = g.roads().context("an open world")?;
    let mut best: Option<(f32, Vec3, Vec2)> = None;
    for road in &net.roads {
        for w in road.points.windows(3) {
            if w.iter().any(|p| p.tunnel || (p.h - p.ground).abs() > 1.5) {
                continue;
            }
            let p = w[1].pos;
            if g.column(p.x, p.y).biome != biome {
                continue;
            }
            let a = (w[1].pos - w[0].pos).normalize_or(Vec2::X);
            let b = (w[2].pos - w[1].pos).normalize_or(Vec2::X);
            // Straight and level scores lowest.
            let score = (1.0 - a.dot(b)) * 40.0 + (w[2].h - w[0].h).abs();
            if best.is_none_or(|x| score < x.0) {
                best = Some((score, Vec3::new(p.x, w[1].h, p.y), a));
            }
        }
    }
    let (_, at, dir) = best.with_context(|| format!("a road in {biome:?}"))?;
    let (car, heading) = on_road(g, Vec2::new(at.x, at.z)).unwrap_or((at, dir));
    // Beside the road, a little behind the car, looking along the road.
    let side = Vec2::new(-heading.y, heading.x);
    Ok(View {
        name: name.into(),
        car,
        heading,
        target: car + Vec3::new(heading.x, 0.0, heading.y) * 9.0 + Vec3::Y * 0.8,
        from: -(heading * 0.85 + side * 0.5).normalize(),
        distance: 14.0,
        pitch: 0.22,
    })
}

/// Median of `v` (0 when empty).
fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// One frame, its CPU time (the demo's frame and the encode) in ms.
fn timed_frame(r: &mut Renderer, d: &mut Demo) -> f64 {
    let t = Instant::now();
    let f = d.frame(r, fate_core::DT_F64, "");
    let _ = r.capture(f);
    t.elapsed().as_secs_f64() * 1e3
}

/// Captures the views and the cost table.
pub fn run(out: &Path, frames: u32) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(1280, 720);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::with_mode(&mut r, "world.sandbox", 1, true).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    for _ in 0..60 {
        d.app
            .world
            .insert_resource(LiveInput(InputFrame::default()));
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    let g = d.app.world.resource::<Foliage>().generator.clone();
    let views = [
        (road_view(&g, Biome::Mesa, "mesa")?, "dust"),
        (road_view(&g, Biome::Plains, "plains")?, "rain"),
    ];
    let mut rows = Vec::new();
    for (v, label) in &views {
        for (when, hour) in [("day", "11.5"), ("night", "22.5")] {
            d.set_time(TimeOption::parse(hour).context("an hour")?);
            d.weather.set_option("off");
            settle(&mut r, &mut d, v.car, v.heading, 90)?;
            aim(&mut d, v);
            for _ in 0..120 {
                let _ = d.frame(&mut r, fate_core::DT_F64, "");
            }
            for (w, name) in [("clear", "clear"), (*label, *label)] {
                d.weather.set_option(w);
                // Particles fill the air and the ground soaks.
                for _ in 0..150 {
                    let _ = d.frame(&mut r, fate_core::DT_F64, "");
                }
                let f = d.frame(&mut r, fate_core::DT_F64, "");
                let img = r.capture(f);
                let path = out.join(format!("weather-{}-{name}-{when}.png", v.name));
                crate::save_png(&path, &img)?;
                println!("wrote {}", path.display());
            }
            if when == "day" {
                let mut yaw = d.orbit.yaw;
                record(
                    &mut r,
                    &mut d,
                    &out.join(format!("weather-{label}.gif")),
                    160,
                    |d, _| {
                        yaw += 0.0025;
                        d.orbit.yaw = yaw;
                    },
                )?;
                aim(&mut d, v);
            }
            // The cost: weather off and on, alternating every frame. The
            // weather stays at full strength (`forced`), and switching it
            // off for a frame only hands the renderer a clear look and
            // skips the bursts, so the particles in the air stay.
            let (mut gpu_on, mut gpu_off, mut cpu_on, mut cpu_off) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let mut particles = Vec::new();
            let frames = frames.max(1);
            for k in 0..4 + 2 * frames {
                let on = k % 2 == 0;
                d.weather.hidden = !on;
                let cpu = timed_frame(&mut r, &mut d);
                if k < 4 {
                    continue;
                }
                let gpu = f64::from(r.stats().gpu_total_ms().unwrap_or(0.0));
                if on {
                    gpu_on.push(gpu);
                    cpu_on.push(cpu);
                    particles.push(f64::from(r.stats().particles));
                } else {
                    gpu_off.push(gpu);
                    cpu_off.push(cpu);
                }
            }
            d.weather.hidden = false;
            rows.push(format!(
                "{{\"view\": \"{}\", \"weather\": \"{label}\", \"time\": \"{when}\", \"gpu_ms_off\": {:.4}, \"gpu_ms_on\": {:.4}, \"cpu_ms_off\": {:.4}, \"cpu_ms_on\": {:.4}, \"particles\": {}}}",
                v.name,
                median(gpu_off),
                median(gpu_on),
                median(cpu_off),
                median(cpu_on),
                median(particles)
            ));
        }
    }
    let json = format!(
        "{{\"backend\": \"{}\", \"adapter\": \"{}\", \"timing\": {}, \"frames\": {frames}, \"rows\": [\n  {}\n]}}\n",
        r.backend().name(),
        r.adapter_name(),
        r.gpu_timing(),
        rows.join(",\n  ")
    );
    print!("{json}");
    std::fs::write(out.join("weather-cost.json"), json)?;
    Ok(())
}
