//! `--visual-smoke <dir>` (FATE-37 follow-up): one headless frame of each
//! key scene, for the CI visual check. Sim tests and goldens stayed green
//! while every aligned wheel drew a whole vehicle, because nothing in CI
//! looked at a rendered frame; `fate-tools visual-check` compares these
//! frames with the references in `tests/visual/`.
//!
//! The scene runs its scripted inputs for the listed ticks without drawing
//! (a frame is built and dropped), then one frame is rendered and saved as
//! `<dir>/<name>.png`, so a scene costs its sim time plus one render.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::Demo;

/// Capture size: small, so the check is quick even on a software GPU.
pub const SIZE: (u32, u32) = (480, 270);

/// (file name, scene id, ticks before the captured frame).
pub const SCENES: &[(&str, &str, u32)] = &[
    // Mission 1 after the autopilot skips the intro: the pickup at spawn.
    ("m1-start", "m1.first_host", 600),
    // The loaded cargo pickup, where the second truck showed (FATE-37).
    ("cargo-brake", "test.cargo.brake", 120),
    // The camp after Mission 1: every slot build on the pad.
    ("camp", "test.camp", 120),
    // A fleet vehicle with its full art and alignment.
    ("fleet-ambulance", "fleet.ambulance", 120),
    // Generated caves: the pickup at a cave opening (FATE-133).
    ("caves", "test.caves", 120),
    // The river and its ford on the settlement road (FATE-137).
    ("ford", "world.ford", 120),
];

/// Renders every scene in [`SCENES`] into `out`.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    for (name, scene, ticks) in SCENES {
        let t0 = std::time::Instant::now();
        let mut cfg = RenderConfig::new(SIZE.0, SIZE.1);
        cfg.vsync = false;
        let mut r = pollster::block_on(Renderer::headless(cfg))?;
        let mut d = Demo::new(&mut r, scene, 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        for _ in 1..*ticks {
            let _ = d.frame(&mut r, fate_core::DT_F64, "");
        }
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        let img = r.capture(f);
        let path = out.join(format!("{name}.png"));
        crate::save_png(&path, &img)?;
        println!(
            "{name}: {scene} at tick {ticks}, {} ms ({})",
            t0.elapsed().as_millis(),
            r.backend().name()
        );
    }
    Ok(())
}
