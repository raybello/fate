//! `--excavator-capture <dir>` (FATE-52): renders `test.excavator` headless
//! and writes the docs media:
//!
//! - `excavator-dig.gif`: a dig cycle from the side (the boom lowers, the
//!   stroke digs, the boom rises, the tracks advance), 480 × 270;
//! - `excavator-0.png`, `excavator-1.png`: 1280 × 720 stills mid-stroke;
//! - `excavator-channel.png`: the channel from above once it is 70 % dug.
//!
//! The scene's autopilot drives; every frame advances one fixed tick, so
//! captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

/// Renders the excavator; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.excavator", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let dt = fate_core::DT_F64;
    let step = |d: &mut Demo, r: &mut Renderer| {
        let f = d.frame(r, dt, "");
        r.capture(f)
    };
    let tick = |d: &Demo| d.app.world.resource::<fate_core::Tick>().0;
    // Possess the excavator and let the models load.
    for _ in 0..150 {
        let _ = step(&mut d, &mut r);
    }
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.32;
    d.orbit.distance = 22.0;
    d.orbit.yaw = 1.25;
    let frames = 110;
    let every = 9;
    let file = std::fs::File::create(out.join("excavator-dig.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for k in 0..frames * every {
        let img = step(&mut d, &mut r);
        if k % every != 0 {
            continue;
        }
        let n = k / every;
        if n == 40 || n == 75 {
            crate::save_png(
                &out.join(format!("excavator-{}.png", usize::from(n == 75))),
                &img,
            )?;
        }
        let mut px = crate::camp_capture::halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = 12;
        enc.write_frame(&frame)?;
    }
    drop(enc);
    // Dig on until the channel is done, then look down on it.
    let done = |d: &Demo| {
        d.app
            .world
            .get_resource::<fate_game::scenarios::ExcavatorProbe>()
            .is_some_and(|p| p.done_tick.is_some())
    };
    while !done(&d) && tick(&d) < 10_800 {
        let _ = step(&mut d, &mut r);
    }
    d.orbit.pitch = 0.95;
    d.orbit.distance = 46.0;
    d.orbit.yaw = 2.6;
    let mut last = step(&mut d, &mut r);
    for _ in 0..30 {
        last = step(&mut d, &mut r);
    }
    crate::save_png(&out.join("excavator-channel.png"), &last)?;
    println!(
        "wrote {} (channel done at tick {})",
        out.join("excavator-dig.gif").display(),
        tick(&d)
    );
    Ok(())
}
