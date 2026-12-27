//! `--camp-capture <dir>` (FATE-52): renders the settlement camp headless
//! after Mission 1 with water, so every camp prop shows, and writes the
//! docs media:
//!
//! - `camp-orbit.gif`: the camera circling the camp, 480 × 270;
//! - `camp-<n>.png`: four 1280 × 720 stills from around it.
//!
//! The scene is `test.camp`: Mission 1's map resumed after Mission 1 with
//! the camp unlocked and given water. Every frame advances one fixed tick,
//! so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{Image, RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

/// Halves an RGBA image with a 2 × 2 box filter.
pub(crate) fn halve(img: &Image) -> Vec<u8> {
    let (w, h) = (img.width / 2, img.height / 2);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let at = |dx: u32, dy: u32| {
                    u32::from(img.rgba[(((y * 2 + dy) * img.width + x * 2 + dx) * 4 + c) as usize])
                };
                out[((y * w + x) * 4 + c) as usize] =
                    ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8;
            }
        }
    }
    out
}

/// Renders the camp; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.camp", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // Settle, and let every model load.
    let dt = fate_core::DT_F64;
    for _ in 0..120 {
        let f = d.frame(&mut r, dt, "");
        let _ = r.capture(f);
    }
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.42;
    d.orbit.distance = 30.0;
    let frames = 48;
    let file = std::fs::File::create(out.join("camp-orbit.gif"))?;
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
            crate::save_png(&out.join(format!("camp-{}.png", k / (frames / 4))), &img)?;
        }
        let mut px = halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = 12;
        enc.write_frame(&frame)?;
    }
    drop(enc);
    println!("wrote {}", out.join("camp-orbit.gif").display());
    Ok(())
}
