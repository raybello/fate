//! `--m2-capture <dir>` (FATE-52): plays `test.m2.autoplay` headless and
//! writes the docs media for Mission 2 "Running Water":
//!
//! - `m2-dig.gif`: the excavator digging the channel, 480 × 270;
//! - `m2-dig.png`, `m2-pipes.png`, `m2-hold.png`, `m2-done.png`: the
//!   channel, the pickup leaving the depot with six pipe sections, the
//!   pump hold with Hollow drones closing in, and the end;
//! - `m2-channel-before.png`, `m2-channel-dug.png`, `m2-channel-water.png`
//!   (FATE-137): the channel by the camp from one fixed camera, before the
//!   dig, dug but dry while the pipes are hauled, and holding water once
//!   the camp has the Water utility.
//!
//! Every frame advances one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

/// Plays and renders Mission 2; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let dt = fate_core::DT_F64;
    let step = |d: &mut Demo, r: &mut Renderer| {
        let f = d.frame(r, dt, "");
        r.capture(f)
    };
    let tick = |d: &Demo| d.app.world.resource::<fate_core::Tick>().0;
    let until = |d: &mut Demo, r: &mut Renderer, t: u32| {
        let mut img = step(d, r);
        while tick(d) < t {
            img = step(d, r);
        }
        img
    };
    let mut d = Demo::new(&mut r, "test.m2.autoplay", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;

    // The channel by the camp, before the dig.
    let _ = until(&mut d, &mut r, 60);
    let img = channel_shot(&mut d, &mut r, step);
    crate::save_png(&out.join("m2-channel-before.png"), &img)?;

    // The dig, about a minute in.
    let _ = until(&mut d, &mut r, 3900);
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.35;
    d.orbit.distance = 20.0;
    d.orbit.yaw = 1.3;
    let file = std::fs::File::create(out.join("m2-dig.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for k in 0..900 {
        let img = step(&mut d, &mut r);
        if k % 9 != 0 {
            continue;
        }
        if k == 450 {
            crate::save_png(&out.join("m2-dig.png"), &img)?;
        }
        let mut px = crate::camp_capture::halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = 12;
        enc.write_frame(&frame)?;
    }
    drop(enc);
    // The pickup leaving the depot with the pipes, then the hold.
    d.mode = CameraMode::Chase;
    let img = until(&mut d, &mut r, 13_150);
    crate::save_png(&out.join("m2-pipes.png"), &img)?;
    let img = channel_shot(&mut d, &mut r, step);
    crate::save_png(&out.join("m2-channel-dug.png"), &img)?;
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.5;
    d.orbit.distance = 26.0;
    d.orbit.yaw = 2.2;
    let img = until(&mut d, &mut r, 16_800);
    crate::save_png(&out.join("m2-hold.png"), &img)?;
    let img = until(&mut d, &mut r, 19_420);
    crate::save_png(&out.join("m2-done.png"), &img)?;
    let img = channel_shot(&mut d, &mut r, step);
    crate::save_png(&out.join("m2-channel-water.png"), &img)?;
    println!("wrote {}", out.join("m2-dig.gif").display());
    Ok(())
}

/// Renders the channel by the camp from a fixed orbit camera (FATE-137),
/// then gives the camera back to the player. Frames still advance ticks.
fn channel_shot(
    d: &mut Demo,
    r: &mut Renderer,
    step: impl Fn(&mut Demo, &mut Renderer) -> fate_render::Image,
) -> fate_render::Image {
    let (focus, mode, orbit) = (d.focus, d.mode, d.orbit);
    let run = d.app.world.resource::<fate_game::mission::MissionRun>();
    let origin = *d.app.world.resource::<fate_core::WorldOrigin>();
    let s = &run.channels["water_channel"].samples;
    let (a, b) = (origin.to_local(s[4]), origin.to_local(s[24]));
    let along = (b - a).normalize_or_zero();
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = a + (b - a) * 0.5;
    d.orbit.yaw = (-along.x).atan2(-along.z) + 0.5;
    d.orbit.pitch = 0.5;
    d.orbit.distance = 16.0;
    // A few frames for the remeshed chunks to land.
    let mut img = step(d, r);
    for _ in 0..3 {
        img = step(d, r);
    }
    (d.focus, d.mode, d.orbit) = (focus, mode, orbit);
    img
}
