//! `--hollow-capture <dir>` (FATE-50 part 2): renders the Hollow drones
//! headless with their glb models and moving parts, and writes the docs
//! media:
//!
//! - `hollow-orbit.gif`: the camera circling the pickup while 16 Skitters and
//!   8 Wasps chase it (`bench.hollow24`), 640 × 360;
//! - `hollow-<n>.png`: four 1280 × 720 stills from it.
//!
//! Every frame advances one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

/// Renders the chase; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "bench.hollow24", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // Let the pack close in, and every model load.
    let dt = fate_core::DT_F64;
    for _ in 0..420 {
        let f = d.frame(&mut r, dt, "");
        let _ = r.capture(f);
    }
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.38;
    d.orbit.distance = 14.0;
    let frames = 96;
    let file = std::fs::File::create(out.join("hollow-orbit.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for k in 0..frames {
        d.orbit.yaw = k as f32 / frames as f32 * std::f32::consts::TAU;
        let f = d.frame(&mut r, dt, "");
        let img = r.capture(f);
        if k % (frames / 4) == 0 {
            crate::save_png(&out.join(format!("hollow-{}.png", k / (frames / 4))), &img)?;
        }
        let mut px = crate::camp_capture::halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = 4;
        enc.write_frame(&frame)?;
    }
    drop(enc);
    println!("wrote {}", out.join("hollow-orbit.gif").display());
    Ok(())
}
