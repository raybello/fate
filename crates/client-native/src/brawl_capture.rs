//! `--brawl-capture <dir>` (FATE-62): plays `activity.scrapyard_brawl` with
//! its 12 bots headless and writes:
//!
//! - `brawl-yard-top.png` and
//!   `brawl-yard-top.gif`: the whole yard from straight above, the match at
//!   six times real time, without the times the first player is a spark;
//! - `brawl-yard-drive.png` and `brawl-yard-drive.gif`: from behind the first
//!   player's truck, from the spawn to the zone (twice real time);
//! - `brawl-yard-container-shade.png` and `brawl-yard-container-sun.png`: a
//!   shipping container from its shaded and its sunlit side;
//! - `brawl-yard-zone.png`: the hold zone from the west lane.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::Vec3;
use fate_render::{RenderConfig, Renderer};

use crate::cue_capture::{Gif, frame, new_ui};
use crate::demo::{CameraMode, Demo};

/// Puts the orbit camera at `distance` from `target`.
fn look(d: &mut Demo, target: Vec3, yaw: f32, pitch: f32, distance: f32) {
    d.mode = CameraMode::Orbit;
    d.orbit_free = true;
    d.orbit.target = target;
    d.orbit.yaw = yaw;
    d.orbit.pitch = pitch;
    d.orbit.distance = distance;
}

/// See the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(1280, 720);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut ui = new_ui(&mut r);
    let mut d = Demo::new(&mut r, "activity.scrapyard_brawl", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let start = fate_game::scenarios::BRAWL_START;
    d.app.step_ticks(start - 30);
    for _ in 0..30 {
        let _ = frame(&mut r, &mut ui, &mut d);
    }

    // A container up close, to judge its paint in the yard's light.
    let (x, z) = (-42.0, 46.0);
    let ground = {
        let run = d.app.world.resource::<fate_game::brawl::BrawlRun>();
        run.def.map.height(x, z)
    };
    let (mode, free) = (d.mode, d.orbit_free);
    for (side, yaw) in [("shade", 0.6), ("sun", 3.7)] {
        look(&mut d, Vec3::new(x, ground + 1.3, z), yaw, 0.2, 13.0);
        for _ in 0..20 {
            let _ = frame(&mut r, &mut ui, &mut d);
        }
        let img = frame(&mut r, &mut ui, &mut d);
        crate::save_png(&out.join(format!("brawl-yard-container-{side}.png")), &img)?;
    }
    (d.mode, d.orbit_free) = (mode, free);
    for _ in 0..30 {
        let _ = frame(&mut r, &mut ui, &mut d);
    }

    // The way in, from behind the first truck.
    let mut g = Gif::new(&out.join("brawl-yard-drive.gif"), 3)?;
    for k in 0..720 {
        d.app.step_ticks(1);
        let img = frame(&mut r, &mut ui, &mut d);
        if k % 4 == 0 {
            g.push(&img, 7)?;
        }
        if k == 420 {
            crate::save_png(&out.join("brawl-yard-drive.png"), &img)?;
        }
    }

    look(&mut d, Vec3::new(0.0, 3.0, 0.0), 0.9, 0.12, 60.0);
    for _ in 0..20 {
        let _ = frame(&mut r, &mut ui, &mut d);
    }
    let img = frame(&mut r, &mut ui, &mut d);
    crate::save_png(&out.join("brawl-yard-zone.png"), &img)?;

    // The yard from above, without the haze between.
    r.lighting.fog_density = 0.0;
    r.lighting.height_fog.0 = 0.0;
    d.cues.hidden = true;
    look(&mut d, Vec3::ZERO, 0.0, 1.48, 245.0);
    for _ in 0..30 {
        let _ = frame(&mut r, &mut ui, &mut d);
    }
    let img = frame(&mut r, &mut ui, &mut d);
    crate::save_png(&out.join("brawl-yard-top.png"), &img)?;
    // The haze at the picture's edge. While the first player is wrecked the
    // whole view is the spark's, black and white: those frames are left out.
    let edge = |i: &fate_render::Image| {
        let at = ((i.height / 2 * i.width + 4) * 4) as usize;
        [i.rgba[at], i.rgba[at + 1], i.rgba[at + 2]]
    };
    let haze = edge(&img);
    let mut g = Gif::new(&out.join("brawl-yard-top.gif"), 2)?;
    for k in 0..360 {
        d.app.step_ticks(5);
        let img = frame(&mut r, &mut ui, &mut d);
        let same = edge(&img).iter().zip(haze).all(|(a, b)| a.abs_diff(b) < 6);
        if k % 4 == 0 && same {
            g.push(&img, 8)?;
        }
    }
    Ok(())
}
