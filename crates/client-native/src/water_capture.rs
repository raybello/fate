//! `--water-capture <dir>` (FATE-137): the river at the ford, headless.
//! Writes `<dir>/water-ford.gif`: a close orbit over the ford and the river
//! beside it, the waves running downstream; 3 s at 10 fps, 480 × 270. Also
//! `water-close.png`, its first frame at 960 × 540, and two stills at
//! 960 × 540 (PR 3): `water-lip.png`, close over the ford's edge, and
//! `water-driver.png`, the river from about a driver's eye height.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::Demo;

const W: u32 = 960;
const H: u32 = 540;
const FPS: u32 = 10;
const SECONDS: u32 = 3;

/// The frame at half size, RGBA.
fn halve(img: &fate_render::Image) -> Vec<u8> {
    let (w, h) = (img.width / 2, img.height / 2);
    let mut out = vec![0u8; (w * h * 4) as usize];
    for y in 0..h {
        for x in 0..w {
            for c in 0..4 {
                let at = |dx: u32, dy: u32| {
                    u32::from(img.rgba[(((2 * y + dy) * img.width + 2 * x + dx) * 4 + c) as usize])
                };
                out[((y * w + x) * 4 + c) as usize] =
                    ((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1)) / 4) as u8;
            }
        }
    }
    out
}

/// Captures the GIF and the still.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "world.ford", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // Let the chunks around the ford stream in and mesh.
    for _ in 0..240 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    d.orbit.distance = 26.0;
    d.orbit.pitch = 0.42;
    let name = "water-ford.gif";
    let file = std::fs::File::create(out.join(name))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    let dt = 1.0 / f64::from(FPS);
    for k in 0..FPS * SECONDS {
        d.orbit.yaw += 0.08 * dt as f32;
        let f = d.frame(&mut r, dt, "");
        let img = r.capture(f);
        if k == 0 {
            crate::save_png(&out.join("water-close.png"), &img)?;
        }
        let mut px = halve(&img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = (100 / FPS) as u16;
        enc.write_frame(&frame)?;
    }
    drop(enc);
    for (name, distance, pitch) in [
        ("water-lip.png", 11.0, 0.55),
        ("water-driver.png", 9.0, 0.1),
    ] {
        d.orbit.distance = distance;
        d.orbit.pitch = pitch;
        // A few frames so the shadows follow the camera.
        for _ in 0..4 {
            let _ = d.frame(&mut r, dt, "");
        }
        let f = d.frame(&mut r, dt, "");
        crate::save_png(&out.join(name), &r.capture(f))?;
    }
    println!("wrote {}", out.join(name).display());
    Ok(())
}
