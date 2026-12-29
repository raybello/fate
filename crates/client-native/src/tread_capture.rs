//! `--tread-capture <dir>` (FATE-135): renders `test.excavator.drive`
//! headless and writes the docs media, 640 × 360 GIFs:
//!
//! - `excavator-treads.gif`: the excavator driving forward, turning on the
//!   spot both ways and backing up, its treads running with the tracks;
//! - `tread-close.gif`: close on the left tread while it drives and turns;
//! - `tread-close.png`: a 1280 × 720 still of it;
//! - `tread-side.png`: a 1280 × 720 still side on and low through the left
//!   loop at tick 300, for the track frame and its running gear;
//! - `tread-cost.json`: the scene pass's GPU time with the treads drawn and
//!   left out (as before FATE-135), close on them while it turns: the
//!   median of three alternating 60-frame blocks each.
//!
//! The orbit camera follows the possessed excavator; every frame advances
//! one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;
/// The side-on still's camera (`tread-side.png`).
const SIDE_YAW: f32 = 1.45;
const SIDE_PITCH: f32 = 0.06;
const SIDE_DISTANCE: f32 = 5.5;

fn gif_writer(path: &Path) -> Result<gif::Encoder<std::io::BufWriter<std::fs::File>>> {
    let file = std::fs::File::create(path)?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    Ok(enc)
}

fn push(
    enc: &mut gif::Encoder<std::io::BufWriter<std::fs::File>>,
    img: &fate_render::Image,
    delay: u16,
) -> Result<()> {
    let mut px = crate::camp_capture::halve(img);
    let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
    frame.delay = delay;
    enc.write_frame(&frame)?;
    Ok(())
}

/// Renders the drive; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.excavator.drive", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let dt = fate_core::DT_F64;
    let step = |d: &mut Demo, r: &mut Renderer| {
        let f = d.frame(r, dt, "");
        r.capture(f)
    };
    let tick = |d: &Demo| d.app.world.resource::<fate_core::Tick>().0;
    // Possess the excavator and let the model load.
    while tick(&d) < 50 {
        let _ = step(&mut d, &mut r);
    }
    d.mode = CameraMode::Orbit;
    d.orbit.yaw = 1.1;
    d.orbit.pitch = 0.3;
    d.orbit.distance = 13.0;
    let mut wide = gif_writer(&out.join("excavator-treads.gif"))?;
    while tick(&d) < 760 {
        let img = step(&mut d, &mut r);
        if tick(&d).is_multiple_of(6) {
            push(&mut wide, &img, 10)?;
        }
    }
    drop(wide);
    // Back to the start of the schedule is not possible, so the close-up
    // is a second run.
    let mut d = Demo::new(&mut r, "test.excavator.drive", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    while tick(&d) < 50 {
        let _ = step(&mut d, &mut r);
    }
    d.mode = CameraMode::Orbit;
    d.orbit.yaw = 1.3;
    d.orbit.pitch = 0.42;
    d.orbit.distance = 4.2;
    let mut close = gif_writer(&out.join("tread-close.gif"))?;
    let mut still = None;
    while tick(&d) < 420 {
        let img = step(&mut d, &mut r);
        if tick(&d) == 150 {
            still = Some(img.clone());
        }
        if tick(&d).is_multiple_of(3) {
            push(&mut close, &img, 5)?;
        }
    }
    drop(close);
    if let Some(img) = still {
        crate::save_png(&out.join("tread-close.png"), &img)?;
    }
    // The cost: close on the treads while it turns, blocks alternating
    // treads drawn and left out.
    let mut d = Demo::new(&mut r, "test.excavator.drive", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    while tick(&d) < 300 {
        let _ = d.frame(&mut r, dt, "");
    }
    d.mode = CameraMode::Orbit;
    // Side on, low, through the left loop: the track frame and its wheels.
    d.orbit.yaw = SIDE_YAW;
    d.orbit.pitch = SIDE_PITCH;
    d.orbit.distance = SIDE_DISTANCE;
    for _ in 0..2 {
        let _ = step(&mut d, &mut r);
    }
    let img = step(&mut d, &mut r);
    crate::save_png(&out.join("tread-side.png"), &img)?;
    d.orbit.yaw = 1.45;
    d.orbit.pitch = 0.08;
    d.orbit.distance = 3.6;
    let median = |mut v: Vec<f32>| {
        v.sort_by(f32::total_cmp);
        v.get(v.len() / 2).copied().unwrap_or(0.0)
    };
    let (mut on, mut off) = (Vec::new(), Vec::new());
    for block in 0..6 {
        d.draw_treads = block % 2 == 0;
        let mut ms = Vec::new();
        for _ in 0..60 {
            let f = d.frame(&mut r, dt, "");
            r.render_offscreen(f);
            r.wait_idle();
            if let Some((_, t)) = r.stats().gpu_ms.iter().find(|(n, _)| *n == "scene") {
                ms.push(*t);
            }
        }
        if d.draw_treads {
            on.push(median(ms));
        } else {
            off.push(median(ms));
        }
    }
    let json = format!(
        "{{\"scene_ms_treads\": {:.4}, \"scene_ms_without\": {:.4}, \"blocks_treads\": {:?}, \"blocks_without\": {:?}, \"backend\": \"{}\"}}",
        median(on.clone()),
        median(off.clone()),
        on,
        off,
        r.backend().name()
    );
    std::fs::write(out.join("tread-cost.json"), json.clone() + "\n")?;
    println!("{json}");
    println!("wrote the tread GIFs to {}", out.display());
    Ok(())
}
