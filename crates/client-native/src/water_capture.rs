//! `--water-capture <dir>` (FATE-137): the river at the ford, headless.
//! `--water-gpu <json>`: what the water costs there (see [`gpu`]).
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

/// Median of `v`.
fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// `--water-gpu <json>` (FATE-137): the ford view at `size` (`--size`; the
/// visual job passes the visual check's 480 × 270, the macOS job 1280 × 720),
/// timed with and without water on the same build, alternating every frame
/// so drift and load on a shared machine fall on both alike. Writes
/// `water_gpu_ms` (the GPU frame time with water minus without, medians of
/// `frames` frames each; `--frames`, 60 by default), both medians, their
/// ratio, the water draws per frame and whether the adapter has timestamp
/// queries. The CI visual job runs it on lavapipe, where a frame takes about
/// 8.5 s, with 10 frames each way (FATE-159: 60 took 17.7 minutes).
pub fn gpu(out: &Path, size: (u32, u32), frames: u32) -> Result<()> {
    use crate::demo::terrain_view::DRAW_WATER;
    use std::sync::atomic::Ordering;
    let (w, h) = size;
    let mut cfg = RenderConfig::new(w, h);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "world.ford", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // As the visual check: long enough for the ford's chunks to mesh.
    for _ in 0..120 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    let (mut on, mut off, mut draws) = (Vec::new(), Vec::new(), Vec::new());
    let frames = frames.max(1);
    for k in 0..4 + 2 * frames {
        let water = k % 2 == 0;
        DRAW_WATER.store(water, Ordering::Relaxed);
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        let _ = r.capture(f);
        if k < 4 {
            continue;
        }
        let gpu = f64::from(r.stats().gpu_total_ms().unwrap_or(0.0));
        if water {
            on.push(gpu);
            draws.push(f64::from(r.stats().water_draws));
        } else {
            off.push(gpu);
        }
    }
    DRAW_WATER.store(true, Ordering::Relaxed);
    let (with, without, draws) = (median(on), median(off), median(draws));
    let json = format!(
        "{{\"water_gpu_ms\": {:.4}, \"water_gpu_ratio\": {:.4}, \"gpu_ms_with_water\": {with:.4}, \"gpu_ms_without_water\": {without:.4}, \"water_draws\": {draws}, \"timing\": {}, \"backend\": \"{}\"}}",
        (with - without).max(0.0),
        if without > 0.0 { with / without } else { 0.0 },
        r.gpu_timing(),
        r.backend().name()
    );
    println!("{json}");
    std::fs::write(out, json + "\n")?;
    Ok(())
}
