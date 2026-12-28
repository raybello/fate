//! `--pipes-capture <dir>` (FATE-52): renders `test.pipes` and
//! `test.pipes.crash` headless and writes the docs media:
//!
//! - `pipes-haul.gif`: the pickup driving through the depot, collecting the
//!   six pipe sections into the bed, 480 × 270;
//! - `pipes-bed.png`: the six in the bed; `pipes-drop.png`: laid at the
//!   drop-off; `pipes-crash.png`: pipes thrown out off the ramp.
//!
//! Every frame advances one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

/// Renders the pipes; see the module docs.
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

    let mut d = Demo::new(&mut r, "test.pipes", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.55;
    d.orbit.distance = 7.5;
    d.orbit.yaw = 2.2;
    for _ in 0..450 {
        let _ = step(&mut d, &mut r);
    }
    let file = std::fs::File::create(out.join("pipes-haul.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for k in 0..300 {
        let img = step(&mut d, &mut r);
        if k % 4 != 0 {
            continue;
        }
        if k == 240 {
            crate::save_png(&out.join("pipes-bed.png"), &img)?;
        }
        let mut px = crate::camp_capture::halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = 7;
        enc.write_frame(&frame)?;
    }
    drop(enc);
    // On to the drop-off and the unload.
    for _ in 0..450 {
        let _ = step(&mut d, &mut r);
    }
    d.orbit.pitch = 0.75;
    d.orbit.distance = 7.0;
    d.orbit.yaw = 0.9;
    let mut img = step(&mut d, &mut r);
    for _ in 0..20 {
        img = step(&mut d, &mut r);
    }
    crate::save_png(&out.join("pipes-drop.png"), &img)?;

    let mut d = Demo::new(&mut r, "test.pipes.crash", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.3;
    d.orbit.distance = 10.0;
    d.orbit.yaw = 1.6;
    let mut img = step(&mut d, &mut r);
    for _ in 0..905 {
        img = step(&mut d, &mut r);
    }
    crate::save_png(&out.join("pipes-crash.png"), &img)?;
    println!("wrote {}", out.join("pipes-haul.gif").display());
    Ok(())
}
