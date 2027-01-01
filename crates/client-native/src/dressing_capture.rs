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
//! With `--dressing-strays` it shows the stray items instead: a plains, a
//! rocky and a mesa group and a camp, `strays-<view>-<time>-before.png`
//! without the stray items and `-after.png` with them, the look on in both.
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
use fate_world::foliage::FoliageParams;
use fate_world::roadside::{RoadsideParams, layout};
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

/// A view of the first stray item of `ids` lying in `biome`, from across
/// its road.
fn stray_view(g: &Generator, name: &str, ids: &[&str], biome: Option<Biome>) -> Option<View> {
    let fp = FoliageParams::builtin();
    let l = layout(g);
    let at = l.cells.values().flatten().find_map(|f| {
        let id = fp.species[f.species as usize].id.as_str();
        let p = f.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + f.pos.local;
        (ids.contains(&id) && biome.is_none_or(|b| g.column(p.x, p.z).biome == b)).then_some(p)
    })?;
    let flat = Vec2::new(at.x, at.z);
    let (car, dir) = on_road(g, flat)?;
    let side = (flat - Vec2::new(car.x, car.z)).normalize_or(Vec2::X);
    Some(View {
        name: name.into(),
        car: car - Vec3::new(dir.x, 0.0, dir.y) * 14.0,
        heading: dir,
        target: at + Vec3::Y * 0.8,
        from: (-side + dir * 0.7).normalize(),
        distance: 13.0,
        pitch: 0.2,
    })
}

/// The ground cover this slice adds, hidden in the before shots of
/// `--dressing-cover`.
const COVER: [&str; 8] = [
    "rock_cliff_a",
    "rock_scree",
    "tree_stump",
    "tree_fallen",
    "rock_small_granite_a",
    "rock_small_granite_b",
    "rock_small_mossy_a",
    "rock_small_sandstone_a",
];

/// A view of the first scattered `id` near the start, from its downhill
/// side.
fn cover_view(g: &Generator, name: &str, id: &str) -> Option<View> {
    let fp = FoliageParams::builtin();
    let f = (-30i64..30)
        .flat_map(|x| (-30i64..30).map(move |z| (x, z)))
        .flat_map(|c| fate_world::foliage::scatter_cell(g, fp, c))
        .find(|f| fp.species[f.species as usize].id == id)?;
    let at = f.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + f.pos.local;
    // From the model's face (+Z after its turn), a little to one side.
    let z = fate_core::Quat::from_rotation_y(f.yaw) * Vec3::Z;
    let face = Vec2::new(z.x, z.z);
    // The pickup waits off to the face side (the world streams round it),
    // on the ground there, facing the model.
    let c = Vec2::new(at.x, at.z) + face * 25.0;
    let car = Vec3::new(c.x, g.column(c.x, c.y).height, c.y);
    let dir = -face;
    Some(View {
        name: name.into(),
        car,
        heading: dir,
        target: at + Vec3::Y * 1.5 * f.scale,
        from: (face + Vec2::new(-face.y, face.x) * 0.6).normalize(),
        distance: 14.0 * f.scale.max(1.0),
        pitch: 0.18,
    })
}

/// Captures every view at every time, before and after: the look, with
/// `strays` the stray items, or with `cover` the ground cover.
pub fn run(out: &Path, strays: bool, cover: bool) -> Result<()> {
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
    let fire = RoadsideParams::builtin().strays.camps.fire.clone();
    let common = ["stray_drum", "stray_tyres", "stray_rubble", "stray_crates"];
    let views: Vec<View> = if cover {
        vec![
            cover_view(&g, "cliff", "rock_cliff_a"),
            cover_view(&g, "boulders", "rock_small_granite_a"),
            cover_view(&g, "stump", "tree_stump"),
            cover_view(&g, "fallen", "tree_fallen"),
        ]
    } else if strays {
        vec![
            stray_view(&g, "plains", &common, Some(Biome::Plains)),
            stray_view(&g, "hills", &common, Some(Biome::RockyHills)),
            stray_view(&g, "mesa", &common, Some(Biome::Mesa)),
            stray_view(&g, "camp", &[fire.as_str()], None),
        ]
    } else {
        vec![
            road_view(&g, "plains", Biome::Plains),
            road_view(&g, "hills", Biome::RockyHills),
            road_view(&g, "mesa", Biome::Mesa),
        ]
    }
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
                if cover {
                    d.foliage.hidden = if on {
                        Vec::new()
                    } else {
                        COVER.iter().map(|s| s.to_string()).collect()
                    };
                } else if strays {
                    d.foliage.hide_litter = !on;
                } else {
                    d.look.off = !on;
                }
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
                let kind = if cover {
                    "cover"
                } else if strays {
                    "strays"
                } else {
                    "dressing"
                };
                let path = out.join(format!("{kind}-{}-{when}-{label}.png", v.name));
                crate::save_png(&path, &img)?;
                println!("wrote {}", path.display());
            }
            let _ = writeln!(report, "{} {when} {:.2} {:.2}", v.name, ms[0], ms[1]);
        }
    }
    d.look.off = false;
    d.foliage.hide_litter = false;
    d.foliage.hidden.clear();
    std::fs::write(out.join("dressing-frames.txt"), &report)?;
    print!("{report}");
    Ok(())
}

/// `--dressing-materials <label>` (FATE-128, the material step of the import
/// flow): the same views of in-world models from the TRELLIS.2 pipeline (a
/// boulder, a cliff face, stray items, the roadside wreck) and of the
/// vehicle pack's pickup (whose materials the step leaves alone), at noon
/// and dusk, as `materials-<view>-<time>-<label>.png`, with each shot's mean
/// frame time in `materials-frames-<label>.txt`. Run once on the models
/// before `fate-tools mesh-opt` bakes them and once after, with the same
/// binary (models load from disk at run time).
pub fn run_materials(out: &Path, label: &str) -> Result<()> {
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
    let mut views: Vec<View> = [
        cover_view(&g, "boulder", "rock_boulder"),
        cover_view(&g, "cliff", "rock_cliff_a"),
        stray_view(&g, "strays", &["stray_drum", "stray_tyres"], None),
        stray_view(&g, "wreck", &["wreck_roadside"], None),
    ]
    .into_iter()
    .flatten()
    .collect();
    if let Some(v) = road_view(&g, "pickup", Biome::Plains) {
        // Close on the pickup itself.
        views.push(View {
            target: v.car + Vec3::Y * 1.0,
            distance: 7.0,
            pitch: 0.2,
            ..v
        });
    }
    let mut report = String::from("view time ms\n");
    for v in &views {
        for (when, hour) in [("noon", "12.0"), ("dusk", "17.3")] {
            d.set_time(TimeOption::parse(hour).context("an hour")?);
            settle(&mut r, &mut d, v.car, v.heading, 240)?;
            aim(&mut d, v);
            let t = Instant::now();
            for _ in 0..TIMED {
                let f = d.frame(&mut r, fate_core::DT_F64, "");
                let _ = r.capture(f);
            }
            let ms = t.elapsed().as_secs_f64() * 1000.0 / f64::from(TIMED);
            let f = d.frame(&mut r, fate_core::DT_F64, "");
            let img = r.capture(f);
            let path = out.join(format!("materials-{}-{when}-{label}.png", v.name));
            crate::save_png(&path, &img)?;
            println!("wrote {}", path.display());
            let _ = writeln!(report, "{} {when} {ms:.2}", v.name);
        }
    }
    std::fs::write(out.join(format!("materials-frames-{label}.txt")), &report)?;
    print!("{report}");
    Ok(())
}
