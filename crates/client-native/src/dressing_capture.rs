//! `--dressing-capture <dir>` (FATE-128): the open world's look (grade, sky
//! and fog by biome and time of day), headless in `world.sandbox`. For a
//! plains, a rocky and a mesa roadside, at dawn, noon, dusk and night,
//! writes into `<dir>`:
//!
//! - `dressing-<view>-<time>-before.png`: without the look (the world as it
//!   was);
//! - `dressing-<view>-<time>-after.png`: with it (1280 × 720);
//! - `dressing-frames.txt`: the mean frame time of each pair, before and
//!   after, over the same frames.
//!
//! Frames advance by exactly 1/60 s, so the captures are the same every
//! run.

use std::fmt::Write as _;
use std::path::Path;
use std::time::Instant;

use anyhow::{Context, Result};
use fate_core::{InputFrame, Vec2, Vec3};
use fate_game::foliage::Foliage;
use fate_render::day_night::TimeOption;
use fate_render::{RenderConfig, Renderer};
use fate_world::worldgen::{Biome, Generator};

use crate::demo::{Demo, LiveInput};
use crate::world_capture::{View, aim, on_road, settle};

/// The four times of day and their hours.
const TIMES: [(&str, &str); 4] = [
    ("dawn", "6.9"),
    ("noon", "12.0"),
    ("dusk", "17.3"),
    ("night", "23.0"),
];

/// Frames timed per shot.
const TIMED: u32 = 60;

/// A view along the first open stretch of road in `biome`, from beside it,
/// looking down the road so the distance and sky show.
fn road_view(g: &Generator, name: &str, biome: Biome) -> Option<View> {
    let net = g.roads()?;
    let p = net.roads.iter().find_map(|road| {
        road.points
            .iter()
            .skip(12)
            .step_by(4)
            .find(|p| {
                !p.tunnel
                    && [-30.0f32, 0.0, 30.0]
                        .iter()
                        .all(|o| g.column(p.pos.x + o, p.pos.y + o).biome == biome)
            })
            .map(|p| p.pos)
    })?;
    let (car, dir) = on_road(g, p)?;
    let side = Vec2::new(-dir.y, dir.x);
    Some(View {
        name: name.into(),
        car,
        heading: dir,
        target: car + Vec3::new(dir.x, 0.0, dir.y) * 25.0 + Vec3::Y * 3.0,
        // Behind and to one side of the road, low, so the road runs away
        // into the haze.
        from: (-dir + side * 0.45).normalize(),
        distance: 30.0,
        pitch: 0.1,
    })
}

/// Captures every view at every time, before and after.
pub fn run(out: &Path) -> Result<()> {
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
    let views: Vec<View> = [
        road_view(&g, "plains", Biome::Plains),
        road_view(&g, "hills", Biome::RockyHills),
        road_view(&g, "mesa", Biome::Mesa),
    ]
    .into_iter()
    .flatten()
    .collect();
    let mut report = String::from("view time before_ms after_ms\n");
    for v in &views {
        for (when, hour) in TIMES {
            d.set_time(TimeOption::parse(hour).context("an hour")?);
            settle(&mut r, &mut d, v.car, v.heading, 90)?;
            aim(&mut d, v);
            let mut ms = [0.0f64; 2];
            for (k, (label, on)) in [("before", false), ("after", true)].into_iter().enumerate() {
                d.look.off = !on;
                // Let shadows, meshes and the look's blend settle, the pickup
                // held in place so both shots frame the same.
                settle(&mut r, &mut d, v.car, v.heading, 150)?;
                aim(&mut d, v);
                let t = Instant::now();
                for _ in 0..TIMED {
                    let f = d.frame(&mut r, fate_core::DT_F64, "");
                    let _ = r.capture(f);
                }
                ms[k] = t.elapsed().as_secs_f64() * 1000.0 / f64::from(TIMED);
                let f = d.frame(&mut r, fate_core::DT_F64, "");
                let img = r.capture(f);
                let path = out.join(format!("dressing-{}-{when}-{label}.png", v.name));
                crate::save_png(&path, &img)?;
                println!("wrote {}", path.display());
            }
            let _ = writeln!(report, "{} {when} {:.2} {:.2}", v.name, ms[0], ms[1]);
        }
    }
    d.look.off = false;
    std::fs::write(out.join("dressing-frames.txt"), &report)?;
    print!("{report}");
    Ok(())
}
