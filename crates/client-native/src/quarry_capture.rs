//! `--quarry-capture <dir>` (FATE-63): plays `activity.quarry_rush` with its
//! 12 bots headless with the full HUD and writes:
//!
//! - `quarry-dig-before.png`, `quarry-dig-after.png` and `quarry-dig.gif`:
//!   the first digger at its vein, without and with the objective cues (the
//!   vein's ring and its hint);
//! - `quarry-haul.gif`: the same digger's spot from above, with the cues of
//!   the first hauler (slot 1): the pile the digger tipped, then the
//!   refinery once the hauler has loaded it (three times real time);
//! - `quarry-wave.gif`: the pit from above as the first Hollow wave comes in
//!   and the guards fire (twice real time).
//!
//! Frames between captures are skipped by stepping the sim alone.

use std::path::Path;

use anyhow::{Context, Result};
use fate_game::activity::LocalSlot;
use fate_game::quarry::QuarryRun;
use fate_render::{RenderConfig, Renderer};

use crate::cue_capture::{Gif, frame, new_ui};
use crate::demo::CameraMode;
use crate::demo::Demo;
use crate::demo::game_ui::GameUi;

const W: u32 = 1280;
const H: u32 = 720;

/// Steps the sim alone to `tick`, then renders warm-up frames.
fn skip_to(d: &mut Demo, r: &mut Renderer, ui: &mut GameUi, tick: u32) {
    while d.app.tick().0 < tick {
        d.app.step_ticks(1);
    }
    for _ in 0..30 {
        let _ = frame(r, ui, d);
    }
}

/// A 320 × 180 GIF of `frames` rendered frames, every third one kept, at
/// `speed` times real time (the sim steps `speed − 1` ticks alone between
/// rendered frames).
fn gif(
    out: &Path,
    name: &str,
    d: &mut Demo,
    r: &mut Renderer,
    ui: &mut GameUi,
    frames: u32,
    speed: u32,
) -> Result<()> {
    let mut g = Gif::new(&out.join(format!("{name}.gif")), 4)?;
    for k in 0..frames {
        d.app.step_ticks(speed.saturating_sub(1));
        let img = frame(r, ui, d);
        if k.is_multiple_of(3) {
            g.push(&img, 5)?;
        }
    }
    println!("wrote {name}: {} targets", d.cues.targets.len());
    Ok(())
}

fn overhead(d: &mut Demo, distance: f32) {
    d.mode = CameraMode::Orbit;
    d.orbit.pitch = 0.6;
    d.orbit.distance = distance;
    d.orbit.yaw = 0.6;
}

/// See the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut ui = new_ui(&mut r);
    let mut d = Demo::new(&mut r, "activity.quarry_rush", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;

    // The first digger mining its vein, 30 s into the match.
    skip_to(&mut d, &mut r, &mut ui, 120 + 30 * 60);
    d.cues.hidden = true;
    let before = frame(&mut r, &mut ui, &mut d);
    d.cues.hidden = false;
    let after = frame(&mut r, &mut ui, &mut d);
    crate::save_png(&out.join("quarry-dig-before.png"), &before)?;
    crate::save_png(&out.join("quarry-dig-after.png"), &after)?;
    gif(out, "quarry-dig", &mut d, &mut r, &mut ui, 180, 1)?;

    // The first hauler's cues over the digger's spot, from when the first
    // pile is down.
    d.app.world.insert_resource(LocalSlot(1));
    let mut n = 0;
    while d.app.world.resource::<QuarryRun>().piles.is_empty() && n < 60 * 120 {
        d.app.step_ticks(1);
        n += 1;
    }
    overhead(&mut d, 32.0);
    for _ in 0..20 {
        let _ = frame(&mut r, &mut ui, &mut d);
    }
    gif(out, "quarry-haul", &mut d, &mut r, &mut ui, 300, 3)?;

    // The first wave over the pit (it spawns at 90 s).
    d.app.world.insert_resource(LocalSlot(0));
    skip_to(&mut d, &mut r, &mut ui, 120 + 92 * 60);
    overhead(&mut d, 45.0);
    for _ in 0..10 {
        let _ = frame(&mut r, &mut ui, &mut d);
    }
    gif(out, "quarry-wave", &mut d, &mut r, &mut ui, 240, 2)?;
    let run = d.app.world.resource::<QuarryRun>();
    println!(
        "at tick {}: delivered {:.0} of {:.0}, {} piles, {} waves",
        d.app.tick().0,
        run.delivered,
        run.quota,
        run.piles.len(),
        run.waves
    );
    Ok(())
}
