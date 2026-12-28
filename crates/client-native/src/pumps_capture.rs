//! `--pumps-capture <dir>` (FATE-52): renders `test.pumps` headless and
//! writes the docs media:
//!
//! - `pumps-switch.gif`: the alien possesses the first station, throws its
//!   lever on and the wheel starts turning, then the second, 480 × 270;
//! - `pumps-hold.png`: both running mid-hold with Hollow drones closing in.
//!
//! Every frame advances one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

/// Renders the pump hold; see the module docs.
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
    let mut d = Demo::new(&mut r, "test.pumps", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    for _ in 0..90 {
        let _ = step(&mut d, &mut r);
    }
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.35;
    d.orbit.distance = 7.0;
    d.orbit.yaw = 2.5;
    let file = std::fs::File::create(out.join("pumps-switch.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for k in 0..330 {
        let img = step(&mut d, &mut r);
        if k % 3 != 0 {
            continue;
        }
        let mut px = crate::camp_capture::halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = 5;
        enc.write_frame(&frame)?;
    }
    drop(enc);
    // Into the hold: the second wave arrives at 30 s.
    for _ in 0..2100 {
        let _ = step(&mut d, &mut r);
    }
    d.orbit.pitch = 0.55;
    d.orbit.distance = 22.0;
    d.orbit.yaw = 2.0;
    let mut img = step(&mut d, &mut r);
    for _ in 0..10 {
        img = step(&mut d, &mut r);
    }
    crate::save_png(&out.join("pumps-hold.png"), &img)?;
    println!("wrote {}", out.join("pumps-switch.gif").display());
    Ok(())
}
