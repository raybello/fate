//! `--nav-capture <dir>` (FATE-126): renders `test.tunnel.drive` headless
//! with the navmesh overlay and writes the docs media:
//!
//! - `navmesh-dig.gif`: tiles rebuilding as the tunnel is dug, 640 × 360;
//! - `navmesh-tunnel.png`, `navmesh-crater.png`: 1280 × 720 stills.
//!
//! Every frame advances one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::Vec3;
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo, terrain_view};

const W: u32 = 1280;
const H: u32 = 720;

/// Renders the scene; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    use fate_game::scenarios::{BLAST_AT, BLAST_TICK, DRIVE_FROM, HILL_Z};
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    terrain_view::SHOW_NAV.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.tunnel.drive", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let tick = |d: &Demo| d.app.world.resource::<fate_core::Tick>().0;
    let step = |d: &mut Demo, r: &mut Renderer| {
        let f = d.frame(r, fate_core::DT_F64, "");
        r.capture(f)
    };
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = Vec3::new(0.0, 6.0, HILL_Z + 8.0);
    d.orbit.yaw = 0.55;
    d.orbit.pitch = 0.45;
    d.orbit.distance = 34.0;
    let file = std::fs::File::create(out.join("navmesh-dig.gif"))?;
    let (gw, gh) = ((W / 2) as u16, (H / 2) as u16);
    let mut enc = gif::Encoder::new(std::io::BufWriter::new(file), gw, gh, &[])?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    while tick(&d) < DRIVE_FROM - 20 {
        let img = step(&mut d, &mut r);
        if tick(&d) >= 24 && tick(&d).is_multiple_of(6) {
            let mut px = crate::camp_capture::halve(&img);
            let mut frame = gif::Frame::from_rgba_speed(gw, gh, &mut px, 10);
            frame.delay = 9;
            enc.write_frame(&frame)?;
        }
    }
    drop(enc);
    let img = step(&mut d, &mut r);
    crate::save_png(&out.join("navmesh-tunnel.png"), &img)?;
    d.orbit.target = BLAST_AT + Vec3::Y;
    d.orbit.yaw = 2.2;
    d.orbit.pitch = 0.6;
    d.orbit.distance = 30.0;
    let mut img = step(&mut d, &mut r);
    while tick(&d) < BLAST_TICK + 110 {
        img = step(&mut d, &mut r);
    }
    crate::save_png(&out.join("navmesh-crater.png"), &img)?;
    println!("wrote the navmesh media to {}", out.display());
    Ok(())
}
