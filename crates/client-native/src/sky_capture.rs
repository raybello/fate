//! `--sky-capture <dir>` (FATE-128 sky): the clouds, the moon and the stars,
//! headless in `world.sandbox` at the High preset. Writes into `<dir>`:
//!
//! - `sky-<dawn|noon|dusk|night>.png` (1280 × 720): from the road, looking
//!   along it towards the horizon, tilted up;
//! - `sky-drift.gif` (480 × 270, 15 fps): the clouds drifting over the
//!   road in a 30 m/s wind at noon, looking up;
//! - `sky-shadow-on.png`, `sky-shadow-off.png`: the same noon frame with
//!   the clouds and their shadows, and with the sky clear;
//! - `sky-gpu.json`: the GPU time of frames at 1920 × 1080 with the clouds
//!   on (the default cover) and off (cover 0), alternating in blocks, at
//!   noon and at night.
//!
//! Frames advance by exactly 1/60 s, so the captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::{InputFrame, Vec2, Vec3};
use fate_game::foliage::Foliage;
use fate_render::day_night::TimeOption;
use fate_render::sky::SkyParams;
use fate_render::wind::{Wind, WindParams};
use fate_render::{RenderConfig, Renderer};
use fate_world::worldgen::Biome;

use crate::demo::{Demo, LiveInput};
use crate::world_capture::{View, aim, on_road, record, settle};

/// A plains road point, its direction.
fn plains_road(g: &fate_world::worldgen::Generator) -> Result<(Vec3, Vec2)> {
    let net = g.roads().context("an open world")?;
    for road in &net.roads {
        for p in road.points.iter().step_by(10) {
            if !p.tunnel && g.column(p.pos.x, p.pos.y).biome == Biome::Plains {
                return on_road(g, p.pos).context("a road");
            }
        }
    }
    anyhow::bail!("no plains road")
}

/// Captures the sky at four hours, the drift GIF and the cost.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(1280, 720);
    cfg.vsync = false;
    cfg.preset = fate_render::PresetId::High;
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
    let (car, dir) = plains_road(&g)?;
    settle(&mut r, &mut d, car, dir, 120)?;
    let view = View {
        name: "sky".into(),
        car,
        heading: dir,
        target: car + Vec3::new(dir.x, 0.0, dir.y) * 30.0 + Vec3::Y * 14.0,
        from: -dir,
        distance: 40.0,
        pitch: -0.05,
    };
    for (name, hour) in [
        ("dawn", "6.3"),
        ("noon", "12.5"),
        ("dusk", "18.4"),
        ("night", "23.0"),
    ] {
        d.set_time(TimeOption::parse(hour).context("an hour")?);
        aim(&mut d, &view);
        for _ in 0..90 {
            let _ = d.frame(&mut r, fate_core::DT_F64, "");
        }
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        let img = r.capture(f);
        let png = out.join(format!("sky-{name}.png"));
        crate::save_png(&png, &img)?;
        println!("wrote {}", png.display());
    }
    // The drift: a strong wind, so a few seconds show the clouds and their
    // shadows moving; from higher up, over the plains.
    d.set_time(TimeOption::parse("12.5").context("an hour")?);
    let breeze = WindParams::builtin().default;
    r.set_wind(Wind {
        speed_mps: 30.0,
        ..breeze
    });
    aim(
        &mut d,
        &View {
            pitch: -0.3,
            distance: 30.0,
            target: car + Vec3::new(dir.x, 0.0, dir.y) * 30.0 + Vec3::Y * 24.0,
            ..view.clone()
        },
    );
    for _ in 0..60 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    record(&mut r, &mut d, &out.join("sky-drift.gif"), 480, |_, _| {})?;
    r.set_wind(breeze);
    // The same noon frame with and without the clouds, looking down the
    // road at the plains.
    aim(
        &mut d,
        &View {
            pitch: 0.18,
            ..view.clone()
        },
    );
    for _ in 0..60 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    for (name, on) in [("on", true), ("off", false)] {
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        if !on {
            r.set_cloud_cover(0.0);
        }
        let img = r.capture(f);
        let png = out.join(format!("sky-shadow-{name}.png"));
        crate::save_png(&png, &img)?;
        println!("wrote {}", png.display());
    }
    // The cost at 1080p: cover on and off in blocks of twenty frames, the
    // first five of each left out (the GPU timer reports late).
    r.resize(1920, 1080);
    aim(&mut d, &view);
    let cover = SkyParams::builtin().cover;
    let mut rows = Vec::new();
    for (name, hour) in [("noon", "12.5"), ("night", "23.0")] {
        d.set_time(TimeOption::parse(hour).context("an hour")?);
        for _ in 0..60 {
            let _ = d.frame(&mut r, fate_core::DT_F64, "");
        }
        let (mut on, mut off) = (Vec::new(), Vec::new());
        for k in 0..640u32 {
            let shown = (k / 20) % 2 == 0;
            let f = d.frame(&mut r, fate_core::DT_F64, "");
            // After the frame, which sets the open world's cover.
            r.set_cloud_cover(if shown { cover } else { 0.0 });
            r.render_offscreen(f);
            r.wait_idle();
            if k % 20 >= 5
                && let Some(ms) = r.stats().gpu_total_ms()
            {
                if shown {
                    on.push(ms);
                } else {
                    off.push(ms);
                }
            }
        }
        r.set_cloud_cover(cover);
        let med = |v: &mut Vec<f32>| {
            v.sort_by(f32::total_cmp);
            v.get(v.len() / 2).copied().unwrap_or(0.0)
        };
        rows.push(format!(
            "{{\"hour\":\"{name}\",\"frames\":{},\"gpu_p50_on_ms\":{:.3},\"gpu_p50_off_ms\":{:.3}}}",
            on.len() + off.len(),
            med(&mut on),
            med(&mut off)
        ));
    }
    let json = format!(
        "{{\"size\":\"1920x1080\",\"adapter\":\"{}\",\"rows\":[{}]}}",
        r.adapter_name().replace('"', "'"),
        rows.join(",")
    );
    std::fs::write(out.join("sky-gpu.json"), &json)?;
    println!("sky gpu: {json}");
    Ok(())
}
