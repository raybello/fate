//! `--decals-capture <dir>` (FATE-161): the open world's ground decals,
//! headless in `world.sandbox`. Writes into `<dir>`:
//!
//! - `decals-<view>-<off|on>-<day|night>.png` (1280 × 720): a straight road
//!   (lane paint, cracks, potholes, oil), a bend with skid marks, and a
//!   scorch mark at a wreck or outpost, without and with the decals;
//! - `decals-road.gif` (480 × 270, 15 fps): the road view, the camera
//!   orbiting slowly;
//! - `decals-cost.json`: per view and hour, the GPU and CPU frame time with
//!   the decals off and on, alternating every frame on one build (medians
//!   of `--frames` frames each way, 60 by default), and the decals drawn.
//!
//! Frames advance by exactly 1/60 s, so the captures are the same every run.

use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use fate_core::{InputFrame, Vec2, Vec3};
use fate_game::foliage::Foliage;
use fate_render::day_night::TimeOption;
use fate_render::{RenderConfig, Renderer};
use fate_world::ground_decals::{GroundDecal, GroundDecalKind, layout};
use fate_world::worldgen::{Biome, Generator};

use crate::demo::{Demo, LiveInput};
use crate::world_capture::{View, aim, on_road, record, settle};

/// A view of decal `d`: the car on the road nearest it, the camera low
/// beside it, `distance` m out.
fn view_of(g: &Generator, name: &str, d: &GroundDecal, distance: f32, pitch: f32) -> View {
    let at = Vec2::new(d.centre.x, d.centre.z);
    let (car, heading) = on_road(g, at).unwrap_or((d.centre, d.dir));
    let side = Vec2::new(-heading.y, heading.x);
    // The car a little up the road, out of the way of the decal.
    let car = car + Vec3::new(heading.x, 0.0, heading.y) * 14.0;
    View {
        name: name.into(),
        car,
        heading,
        target: d.centre + Vec3::Y * 0.3,
        from: -(heading * 0.8 + side * 0.6).normalize(),
        distance,
        pitch,
    }
}

/// The capture's views, from the world's decal layout.
fn views(g: &Generator) -> Result<Vec<View>> {
    let l = layout(g);
    let all: Vec<&GroundDecal> = l.cells.values().flatten().collect();
    // A straight stretch of plains road with a pothole near its centre line.
    let road = all
        .iter()
        .filter(|d| d.kind == GroundDecalKind::Pothole)
        .filter(|d| g.column(d.centre.x, d.centre.z).biome == Biome::Plains)
        .max_by_key(|d| {
            // The most decals within 15 m: a lively patch.
            all.iter()
                .filter(|o| (o.centre - d.centre).length() < 15.0)
                .count()
        })
        .context("a pothole")?;
    // The longest run of skid pieces.
    let skid = all
        .iter()
        .filter(|d| d.kind == GroundDecalKind::Skid)
        .max_by_key(|d| {
            all.iter()
                .filter(|o| {
                    o.kind == GroundDecalKind::Skid && (o.centre - d.centre).length() < 10.0
                })
                .count()
        })
        .context("a skid mark")?;
    let scorch = all
        .iter()
        .filter(|d| d.kind == GroundDecalKind::Scorch && d.length > 4.0)
        .min_by(|a, b| a.grade.abs().total_cmp(&b.grade.abs()))
        .context("a scorch mark")?;
    Ok(vec![
        view_of(g, "road", road, 11.0, 0.32),
        view_of(g, "skids", skid, 12.0, 0.45),
        view_of(g, "scorch", scorch, 10.0, 0.5),
    ])
}

/// Median of `v` (0 when empty).
fn median(mut v: Vec<f64>) -> f64 {
    if v.is_empty() {
        return 0.0;
    }
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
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
    let vs = views(&g)?;
    let mut rows = Vec::new();
    for v in &vs {
        for (when, hour) in [("day", "15.5"), ("night", "22.5")] {
            d.set_time(TimeOption::parse(hour).context("an hour")?);
            settle(&mut r, &mut d, v.car, v.heading, 90)?;
            aim(&mut d, v);
            for _ in 0..120 {
                let _ = d.frame(&mut r, fate_core::DT_F64, "");
            }
            for (on, name) in [(false, "off"), (true, "on")] {
                d.decals.hidden = !on;
                for _ in 0..3 {
                    let _ = d.frame(&mut r, fate_core::DT_F64, "");
                }
                let f = d.frame(&mut r, fate_core::DT_F64, "");
                let img = r.capture(f);
                let path = out.join(format!("decals-{}-{name}-{when}.png", v.name));
                crate::save_png(&path, &img)?;
                println!("wrote {}", path.display());
            }
            if v.name == "road" && when == "day" {
                let mut yaw = d.orbit.yaw;
                record(&mut r, &mut d, &out.join("decals-road.gif"), 160, |d, _| {
                    yaw += 0.003;
                    d.orbit.yaw = yaw;
                })?;
                aim(&mut d, v);
            }
            // The cost, alternating every frame.
            let (mut gpu_on, mut gpu_off, mut cpu_on, mut cpu_off, mut drawn) =
                (Vec::new(), Vec::new(), Vec::new(), Vec::new(), Vec::new());
            let frames = frames.max(1);
            for k in 0..4 + 2 * frames {
                let on = k % 2 == 0;
                d.decals.hidden = !on;
                let t = Instant::now();
                let f = d.frame(&mut r, fate_core::DT_F64, "");
                let _ = r.capture(f);
                let cpu = t.elapsed().as_secs_f64() * 1e3;
                if k < 4 {
                    continue;
                }
                let gpu = f64::from(r.stats().gpu_total_ms().unwrap_or(0.0));
                if on {
                    gpu_on.push(gpu);
                    cpu_on.push(cpu);
                    drawn.push(f64::from(r.stats().ground_decals));
                } else {
                    gpu_off.push(gpu);
                    cpu_off.push(cpu);
                }
            }
            d.decals.hidden = false;
            rows.push(format!(
                "{{\"view\": \"{}\", \"time\": \"{when}\", \"gpu_ms_off\": {:.4}, \"gpu_ms_on\": {:.4}, \"cpu_ms_off\": {:.4}, \"cpu_ms_on\": {:.4}, \"decals\": {}}}",
                v.name,
                median(gpu_off),
                median(gpu_on),
                median(cpu_off),
                median(cpu_on),
                median(drawn)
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
    std::fs::write(out.join("decals-cost.json"), json)?;
    Ok(())
}
