//! `--vfx-capture <id>` (FATE-105): renders one ported effect headless
//! through a whole lifecycle and writes the catalogue media:
//!
//! - `<out>/<id>.gif`: the looping animation (start, loop, stop, end),
//!   480 × 270 at 20 fps;
//! - `<out>/<id>.png`: a 960 × 540 still at the middle of the loop;
//! - `<out>/<id>.json`: GPU cost per instance at 1920 × 1080, measured with
//!   timestamp queries as the effect's frames minus an empty scene's.
//!
//! Every frame advances a fixed step, so captures are reproducible.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::Demo;

const GIF_W: u32 = 480;
const GIF_H: u32 = 270;
const GIF_FPS: u32 = 20;

fn renderer(w: u32, h: u32) -> Result<Renderer> {
    let mut cfg = RenderConfig::new(w, h);
    cfg.vsync = false;
    Ok(pollster::block_on(Renderer::headless(cfg))?)
}

fn scene(r: &mut Renderer, id: &str) -> Result<Demo> {
    let mut d = Demo::new(r, &format!("vfx.{id}"), 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    Ok(d)
}

/// Median and 95th percentile.
fn stats(mut v: Vec<f32>) -> (f32, f32) {
    v.sort_by(f32::total_cmp);
    if v.is_empty() {
        return (0.0, 0.0);
    }
    (v[v.len() / 2], v[(v.len() - 1) * 95 / 100])
}

/// Captures `id` into `out`.
pub fn run(id: &str, out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;

    // The GIF: one full cycle.
    let mut r = renderer(GIF_W, GIF_H)?;
    let mut d = scene(&mut r, id)?;
    let cycle = d.vfx_view.as_ref().map_or(3.0, |v| v.cycle_len());
    let frames = (cycle * GIF_FPS as f32).ceil() as u32;
    let dt = 1.0 / f64::from(GIF_FPS);
    let file = std::fs::File::create(out.join(format!("{id}.gif")))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        GIF_W as u16,
        GIF_H as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for _ in 0..frames {
        let f = d.frame(&mut r, dt, "");
        let mut img = r.capture(f);
        let mut frame = gif::Frame::from_rgba_speed(GIF_W as u16, GIF_H as u16, &mut img.rgba, 10);
        frame.delay = (100 / GIF_FPS) as u16;
        enc.write_frame(&frame)?;
    }
    drop(enc);

    // The still: the middle of the loop (or the burst's peak).
    let mut r = renderer(960, 540)?;
    let mut d = scene(&mut r, id)?;
    let p = fate_render::vfx::preset(id).context("unknown preset")?;
    let at = p.start + (cycle - p.end - p.start).max(0.0) * 0.5;
    let steps = (at * 60.0).round() as u32;
    for _ in 0..steps {
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        r.end_frame(f);
    }
    let f = d.frame(&mut r, fate_core::DT_F64, "");
    let img = r.capture(f);
    crate::save_png(&out.join(format!("{id}.png")), &img)?;

    // GPU cost at 1080p: the scene with the effect minus without, sampled
    // across the cycle.
    let mut r = renderer(1920, 1080)?;
    let timing = r.gpu_timing();
    let mut d = scene(&mut r, id)?;
    let mut with = Vec::new();
    let mut empty = Vec::new();
    let n = (cycle * 30.0) as u32;
    for i in 0..n {
        let f = d.frame(&mut r, 1.0 / 30.0, "");
        let _ = r.capture(f);
        if i > 2 {
            with.push(r.stats().gpu_total_ms().unwrap_or(0.0));
        }
    }
    let mut base = scene(&mut r, id)?;
    if let Some(v) = base.vfx_view.as_mut() {
        v.clear();
    }
    for i in 0..n.min(60) {
        let f = base.frame(&mut r, 1.0 / 30.0, "");
        let _ = r.capture(f);
        if i > 2 {
            empty.push(r.stats().gpu_total_ms().unwrap_or(0.0));
        }
    }
    let (wm, wp) = stats(with);
    let (em, _) = stats(empty);
    let json = format!(
        "{{\n  \"id\": \"{id}\",\n  \"gpu_timing\": {timing},\n  \"gpu_ms_median\": {:.3},\n  \"gpu_ms_p95\": {:.3},\n  \"gif_frames\": {frames},\n  \"gif_fps\": {GIF_FPS},\n  \"cycle_s\": {cycle:.2}\n}}\n",
        (wm - em).max(0.0),
        (wp - em).max(0.0)
    );
    std::fs::write(out.join(format!("{id}.json")), json)?;
    println!(
        "vfx-capture {id}: {frames} frames, gpu {:.3} ms median per instance",
        (wm - em).max(0.0)
    );
    Ok(())
}
