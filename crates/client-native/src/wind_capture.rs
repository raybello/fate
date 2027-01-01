//! `--wind-capture <dir>` (FATE-128 motion): the wind in the open world,
//! headless in `world.sandbox` at the High preset. Writes into `<dir>`:
//!
//! - `wind-<calm|breeze|gale>.gif` (480 × 270, 15 fps, 3 s): the plains
//!   roadside with the most trees, from the road, in no wind, the default
//!   breeze (`WindParams::BUILTIN`) and a 16 m/s gale with strong gusts;
//! - `wind-grass-<breeze|gale>.gif`: low over the grass beside the road;
//! - `wind-<calm|breeze|gale>.png` (1280 × 720): a still of each;
//! - `press-drive.gif`: the pickup driving through the grass beside the
//!   road, from the side, the grass bending under it and standing back up
//!   behind it, and `press-drive.png`, a still with the pickup in the grass.
//!
//! Frames advance by exactly 1/60 s, so the captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::{InputFrame, Vec2, Vec3};
use fate_game::foliage::Foliage;
use fate_game::physics::Physics;
use fate_game::vehicle::Vehicles;
use fate_render::day_night::TimeOption;
use fate_render::wind::{Wind, WindParams};
use fate_render::{RenderConfig, Renderer};
use fate_sim::PhysicsWorld;
use fate_world::foliage::{FoliageKind, FoliageParams, cell_of, scatter_cell};
use fate_world::worldgen::{Biome, Generator};

use crate::demo::{Demo, LiveInput};
use crate::world_capture::{View, aim, on_road, record, settle};

/// The winds captured: name and wind.
fn winds() -> [(&'static str, Wind); 3] {
    let breeze = WindParams::builtin().default;
    [
        (
            "calm",
            Wind {
                speed_mps: 0.0,
                gust: 0.0,
                ..breeze
            },
        ),
        ("breeze", breeze),
        (
            "gale",
            Wind {
                speed_mps: 16.0,
                gust: 0.8,
                ..breeze
            },
        ),
    ]
}

/// Trees within `r` m of `p` (x, z).
fn trees_near(g: &Generator, fp: &FoliageParams, p: Vec2, r: f32) -> usize {
    let (a, b) = (cell_of(fp, p.x - r, p.y - r), cell_of(fp, p.x + r, p.y + r));
    let mut n = 0;
    for cx in a.0..=b.0 {
        for cz in a.1..=b.1 {
            n += scatter_cell(g, fp, (cx, cz))
                .iter()
                .filter(|f| fp.species[f.species as usize].kind == FoliageKind::Tree)
                .filter(|f| {
                    let at = f.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + f.pos.local;
                    (Vec2::new(at.x, at.z) - p).length() < r
                })
                .count();
        }
    }
    n
}

/// No tree, rock or prop within 4 m of the `len` m from `a` along `dir`.
fn path_clear(g: &Generator, fp: &FoliageParams, a: Vec2, dir: Vec2, len: f32) -> bool {
    let b = a + dir * len;
    let (lo, hi) = (a.min(b) - Vec2::splat(4.0), a.max(b) + Vec2::splat(4.0));
    let (c0, c1) = (cell_of(fp, lo.x, lo.y), cell_of(fp, hi.x, hi.y));
    for cx in c0.0..=c1.0 {
        for cz in c0.1..=c1.1 {
            for f in scatter_cell(g, fp, (cx, cz)) {
                if matches!(fp.species[f.species as usize].kind, FoliageKind::Bush) {
                    continue;
                }
                let at = f.pos.chunk.as_vec3() * fate_core::CHUNK_SIZE + f.pos.local;
                let p = Vec2::new(at.x, at.z) - a;
                let t = p.dot(dir).clamp(0.0, len);
                if (p - dir * t).length() < 4.0 {
                    return false;
                }
            }
        }
    }
    true
}

/// The plains roadside with the most trees on one side: (road point, road
/// direction, the side the trees are on).
fn woodland(g: &Generator) -> Result<(Vec3, Vec2, Vec2)> {
    let net = g.roads().context("an open world")?;
    let fp = FoliageParams::builtin();
    let mut best: Option<(usize, Vec2, Vec2)> = None;
    for road in &net.roads {
        for p in road.points.iter().step_by(12) {
            if p.tunnel || g.column(p.pos.x, p.pos.y).biome != Biome::Plains {
                continue;
            }
            let (_, dir) = on_road(g, p.pos).context("a road")?;
            for side in [Vec2::new(-dir.y, dir.x), Vec2::new(dir.y, -dir.x)] {
                let n = trees_near(g, fp, p.pos + side * 30.0, 22.0);
                if best.is_none_or(|b| n > b.0) {
                    best = Some((n, p.pos, side));
                }
            }
        }
    }
    let (n, at, side) = best.context("a plains road")?;
    println!("woodland: {n} trees");
    let (car, dir) = on_road(g, at).context("a road")?;
    Ok((car, dir, side))
}

/// Captures the woodland and the grass in each wind.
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
    let (car, dir, side) = woodland(&g)?;
    d.set_time(TimeOption::parse("10.5").context("an hour")?);
    let trees = View {
        name: "trees".into(),
        car: car - Vec3::new(dir.x, 0.0, dir.y) * 14.0,
        heading: dir,
        target: car + Vec3::new(side.x, 0.0, side.y) * 26.0 + Vec3::Y * 5.0,
        from: (-side + dir * 0.35).normalize(),
        distance: 34.0,
        pitch: 0.1,
    };
    let grass = View {
        name: "grass".into(),
        car: trees.car,
        heading: dir,
        target: car + Vec3::new(side.x, 0.0, side.y) * 11.0 + Vec3::Y * 0.4,
        from: (-side + dir * 0.6).normalize(),
        distance: 9.0,
        pitch: 0.22,
    };
    settle(&mut r, &mut d, trees.car, trees.heading, 120)?;
    let calm_breeze = WindParams::builtin().default;
    for (name, wind) in winds() {
        r.set_wind(wind);
        aim(&mut d, &trees);
        for _ in 0..120 {
            let _ = d.frame(&mut r, fate_core::DT_F64, "");
        }
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        let img = r.capture(f);
        let png = out.join(format!("wind-{name}.png"));
        crate::save_png(&png, &img)?;
        println!("wrote {}", png.display());
        record(
            &mut r,
            &mut d,
            &out.join(format!("wind-{name}.gif")),
            180,
            |_, _| {},
        )?;
        if name != "calm" {
            aim(&mut d, &grass);
            for _ in 0..60 {
                let _ = d.frame(&mut r, fate_core::DT_F64, "");
            }
            record(
                &mut r,
                &mut d,
                &out.join(format!("wind-grass-{name}.gif")),
                180,
                |_, _| {},
            )?;
        }
    }
    // The pickup through the grass: off the road on the woodland side,
    // driving along it past a camera low on the road side.
    r.set_wind(calm_breeze);
    let sd = Vec3::new(side.x, 0.0, side.y);
    let fwd = Vec3::new(dir.x, 0.0, dir.y);
    let fp = FoliageParams::builtin();
    let start = [11.0f32, -11.0, 8.0, -8.0, 14.0, -14.0]
        .into_iter()
        .map(|o| car + sd * o - fwd * 12.0)
        .find(|a| path_clear(&g, fp, Vec2::new(a.x, a.z), dir, 80.0))
        .context("a clear path through the grass")?;
    let start = Vec3::new(start.x, g.column(start.x, start.z).height, start.z);
    settle(&mut r, &mut d, start, dir, 120)?;
    let drive = View {
        name: "press".into(),
        car: start,
        heading: dir,
        target: start,
        from: (-side * 0.9 - dir * 0.35).normalize(),
        distance: 11.0,
        pitch: 0.55,
    };
    aim(&mut d, &drive);
    for _ in 0..30 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    let root = d.app.world.resource::<Vehicles>().0[0].assembly.root;
    // The camera keeps beside the pickup, low, a little ahead, so the
    // grass is seen bending at the wheels and standing up behind.
    record(&mut r, &mut d, &out.join("press-drive.gif"), 300, |d, k| {
        let s = d.app.world.resource::<Physics>().world.body_state(root);
        d.orbit.target = s.pos - fwd * 2.0;
        if k % 60 == 0 {
            println!("press: frame {k} pickup at {:.1?}", s.pos);
        }
        d.app.world.insert_resource(LiveInput(InputFrame {
            throttle: InputFrame::axis(0.75),

            ..Default::default()
        }));
    })?;
    // The same frame with and without the press.
    let f = d.frame(&mut r, fate_core::DT_F64, "");
    let img = r.capture(f);
    let png = out.join("press-drive.png");
    crate::save_png(&png, &img)?;
    println!("wrote {}", png.display());
    r.set_foliage_press(false);
    let f = d.frame(&mut r, fate_core::DT_F64, "");
    let off = r.capture(f);
    r.set_foliage_press(true);
    let png = out.join("press-off.png");
    crate::save_png(&png, &off)?;
    let moved = img
        .rgba
        .chunks(4)
        .zip(off.rgba.chunks(4))
        .filter(|(a, b)| a.iter().zip(*b).any(|(x, y)| x.abs_diff(*y) > 24))
        .count();
    println!(
        "wrote {}: {moved} pixels differ from the pressed frame",
        png.display()
    );
    // What pressing costs at its worst, a pickup driving through grass with
    // its trail: the GPU time of frames rendered with and without it,
    // alternating in blocks, so both see the same load.
    settle(&mut r, &mut d, start, dir, 60)?;
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for k in 0..720u32 {
        d.app.world.insert_resource(LiveInput(InputFrame {
            throttle: InputFrame::axis(0.75),
            ..Default::default()
        }));
        let s = d.app.world.resource::<Physics>().world.body_state(root);
        d.orbit.target = s.pos - fwd * 2.0;
        // Blocks of ten frames each way: the GPU timer reports a frame or
        // two late, so the first three of each block are left out.
        let pressed = (k / 10) % 2 == 0;
        r.set_foliage_press(pressed);
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        r.render_offscreen(f);
        r.wait_idle();
        if k >= 120
            && k % 10 >= 3
            && let Some(ms) = r.stats().gpu_total_ms()
        {
            if pressed {
                on.push(ms);
            } else {
                off.push(ms);
            }
        }
    }
    r.set_foliage_press(true);
    let med = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let p99 = |v: &Vec<f32>| v.get(v.len() * 99 / 100).copied().unwrap_or(0.0);
    let (m_on, m_off) = (med(&mut on), med(&mut off));
    let json = format!(
        "{{\"frames\":{},\"gpu_p50_on_ms\":{m_on:.3},\"gpu_p50_off_ms\":{m_off:.3},\"gpu_p99_on_ms\":{:.3},\"gpu_p99_off_ms\":{:.3},\"adapter\":\"{}\"}}",
        on.len() + off.len(),
        p99(&on),
        p99(&off),
        r.adapter_name().replace('"', "'"),
    );
    std::fs::write(out.join("press-gpu.json"), &json)?;
    println!("press gpu: {json}");
    trails(&mut r, &mut d, out, start, dir, root)?;
    Ok(())
}

/// The wheel trails: dust behind the pickup accelerating through the grass
/// (`trail-dust.gif`), the same drive on ground the weather has wetted
/// (`trail-mud.gif`, `trails.wet` = 1), stills of both, and what the dust
/// costs at its worst (`trail-gpu.json`: trails on and off in alternating
/// blocks of frames, and the particles emitted).
fn trails(
    r: &mut Renderer,
    d: &mut Demo,
    out: &Path,
    start: Vec3,
    dir: Vec2,
    root: fate_sim::BodyHandle,
) -> Result<()> {
    let fwd = Vec3::new(dir.x, 0.0, dir.y);
    let side = Vec2::new(-dir.y, dir.x);
    let follow = |d: &mut Demo, k: u32| {
        let s = d.app.world.resource::<Physics>().world.body_state(root);
        d.orbit.target = s.pos - fwd * 3.0 + Vec3::Y * 0.5;
        // Full throttle for three seconds, then easing off.
        d.app.world.insert_resource(LiveInput(InputFrame {
            throttle: InputFrame::axis(if k < 180 { 1.0 } else { 0.5 }),
            ..Default::default()
        }));
    };
    for (name, wet) in [("dust", 0.0f32), ("mud", 1.0)] {
        d.trails.wet = wet;
        settle(r, d, start, dir, 90)?;
        aim(
            d,
            &View {
                name: name.into(),
                car: start,
                heading: dir,
                target: start,
                from: (Vec2::new(side.x, side.y) * 0.7 - dir * 0.7).normalize(),
                distance: 15.0,
                pitch: 0.3,
            },
        );
        record(r, d, &out.join(format!("trail-{name}.gif")), 240, follow)?;
        let f = d.frame(r, fate_core::DT_F64, "");
        let img = r.capture(f);
        let png = out.join(format!("trail-{name}.png"));
        crate::save_png(&png, &img)?;
        println!("wrote {}", png.display());
    }
    d.trails.wet = 0.0;
    // The cost: the same drive, trails on and off in blocks of twenty
    // frames (particles live up to three seconds, so each block is
    // measured from its tenth frame).
    settle(r, d, start, dir, 60)?;
    let (mut on, mut off) = (Vec::new(), Vec::new());
    let mut emitted = 0u64;
    for k in 0..900u32 {
        // Back to the start every four seconds, so the drive stays on the
        // clear path.
        if k % 240 == 0 {
            settle(r, d, start, dir, 2)?;
        }
        follow(d, k % 240);
        let shown = (k / 60) % 2 == 0;
        d.trails.hidden = !shown;
        let f = d.frame(r, fate_core::DT_F64, "");
        r.render_offscreen(f);
        r.wait_idle();
        emitted += u64::from(d.trails.emitted);
        if k >= 120
            && k % 60 >= 40
            && let Some(ms) = r.stats().gpu_total_ms()
        {
            if shown {
                on.push(ms);
            } else {
                off.push(ms);
            }
        }
    }
    d.trails.hidden = false;
    let med = |v: &mut Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let (m_on, m_off) = (med(&mut on), med(&mut off));
    let json = format!(
        "{{\"frames\":{},\"gpu_p50_on_ms\":{m_on:.3},\"gpu_p50_off_ms\":{m_off:.3},\"particles_per_s\":{:.1},\"live_particles\":{},\"adapter\":\"{}\"}}",
        on.len() + off.len(),
        emitted as f64 / (450.0 / 60.0),
        r.stats().particles,
        r.adapter_name().replace('"', "'"),
    );
    std::fs::write(out.join("trail-gpu.json"), &json)?;
    println!("trail gpu: {json}");
    Ok(())
}
