//! `--garage-capture <dir>` (FATE-111): renders the inventory and garage
//! screen headless and writes the docs media:
//!
//! - `<dir>/garage-swap.gif`: the turntable turning, the Tyres fan opening
//!   with its tooltip and stat deltas, mud tyres fitted (the model, the stat
//!   block and the slot update), and the turntable turning on; 800 × 450 at
//!   8 fps, rendered at 1600 × 900 and halved;
//! - `<dir>/garage-before.png`, `garage-fan.png` and `garage-after.png`:
//!   stills before, during the fan, and after the swap.
//!
//! The scene is `test.craft.fit` with tyres given to the inventory and the
//! field toolkit on. Every frame advances a fixed step, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_game::items::Rarity;
use fate_render::{Image, RenderConfig, Renderer};

use crate::demo::Demo;
use crate::demo::game_ui::GameUi;

const W: u32 = 1600;
const H: u32 = 900;
const FPS: u32 = 8;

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

/// The rectangle `(x, y, w, h)` where `a` and `b` differ, in a `w`-wide
/// RGBA image; `None` if they are the same.
pub(crate) fn changed(a: &[u8], b: &[u8], w: u32) -> Option<(u32, u32, u32, u32)> {
    let (mut x0, mut y0, mut x1, mut y1) = (u32::MAX, u32::MAX, 0, 0);
    for (i, (pa, pb)) in a
        .as_chunks::<4>()
        .0
        .iter()
        .zip(b.as_chunks::<4>().0)
        .enumerate()
    {
        if pa != pb {
            let (x, y) = (i as u32 % w, i as u32 / w);
            x0 = x0.min(x);
            y0 = y0.min(y);
            x1 = x1.max(x);
            y1 = y1.max(y);
        }
    }
    (x0 != u32::MAX).then(|| (x0, y0, x1 - x0 + 1, y1 - y0 + 1))
}

/// Captures the garage screen into `out`.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.craft.fit", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    d.give("tire.mud", Rarity::Rare, 4);
    d.give("tire.all_terrain", Rarity::Uncommon, 4);
    d.give("panel.armour_sheet", Rarity::Common, 2);
    d.set_field_toolkit(true);
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = false;
    ui.open_screen("garage").map_err(anyhow::Error::msg)?;

    let file = std::fs::File::create(out.join("garage-swap.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    let dt = 1.0 / f64::from(FPS);
    // The scene steps a third of real time per frame: the pickup only sits
    // there, and `test.craft.fit`'s own tyre swap at tick 520 stays out of
    // the capture.
    let sim_dt = dt / 3.0;
    // Beats, in frames.
    let (fan_at, swap_at, end) = (FPS * 5 / 2, FPS * 5, FPS * 8);
    let mut prev: Option<Vec<u8>> = None;
    for k in 0..end {
        ui.begin(dt as f32, 0.0);
        if k < fan_at || k > swap_at + FPS {
            d.turn(0.35 * dt as f32, 0.0);
        }
        if k == fan_at {
            // Focus Tyres and its first option (mud tyres).
            ui.garage_focus = Some(("tire".into(), Some(0), false));
        }
        if k == swap_at {
            let view = d.garage_view(None).context("garage view")?;
            let tyres = view
                .slots
                .iter()
                .find(|s| s.key == "tire")
                .context("tyre slot")?;
            let mud = tyres
                .options
                .iter()
                .find(|c| c.archetype == "tire.mud")
                .context("mud tyres")?
                .clone();
            let msg = d.equip(&mut r, "tire", &mud).map_err(anyhow::Error::msg)?;
            println!("{msg}");
            ui.garage_focus = Some(("tire".into(), None, false));
        }
        let mut f = d.frame(&mut r, sim_dt, "");
        ui.end(&mut r, &mut f, &mut d);
        let img = r.capture(f);
        if k == fan_at - 1 {
            crate::save_png(&out.join("garage-before.png"), &img)?;
        }
        if k == fan_at + FPS {
            crate::save_png(&out.join("garage-fan.png"), &img)?;
        }
        if k == end - 1 {
            crate::save_png(&out.join("garage-after.png"), &img)?;
        }
        // Only the rectangle that changed since the last frame: the screen's
        // panels are still while the turntable turns, which keeps the GIF
        // small.
        let px = halve(&img);
        let w = W / 2;
        let rect = match &prev {
            None => Some((0, 0, w, H / 2)),
            Some(p) => changed(p, &px, w),
        };
        let (x, y, rw, rh) = rect.unwrap_or((0, 0, 1, 1));
        let mut crop = Vec::with_capacity((rw * rh * 4) as usize);
        for row in y..y + rh {
            let s = ((row * w + x) * 4) as usize;
            crop.extend_from_slice(&px[s..s + (rw * 4) as usize]);
        }
        let mut frame = gif::Frame::from_rgba_speed(rw as u16, rh as u16, &mut crop, 10);
        frame.left = x as u16;
        frame.top = y as u16;
        frame.dispose = gif::DisposalMethod::Keep;
        frame.delay = (100 / FPS) as u16;
        enc.write_frame(&frame)?;
        prev = Some(px);
    }
    drop(enc);
    println!("wrote {}", out.join("garage-swap.gif").display());
    Ok(())
}

/// `--roster-capture <dir>` (FATE-98): the garage roster in `test.garage`,
/// headless. Writes `<dir>/garage-roster.gif`: the roster turning on the
/// pickup, the focus moving to the sedan (the pad swaps it in) and to the
/// wrecked van (it stays put), back to the pickup, then the pick before a
/// run taking it; 800 × 450 at 8 fps. Also the stills `garage-roster.png`,
/// `garage-roster-sedan.png` and `garage-pick.png`.
pub fn run_roster(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.garage", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = false;
    ui.open_screen("roster").map_err(anyhow::Error::msg)?;

    let name = "garage-roster.gif";
    let file = std::fs::File::create(out.join(name))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    let dt = 1.0 / f64::from(FPS);
    let sim_dt = dt / 3.0;
    // Beats, in frames: (frame, key) presses; the pick screen opens at
    // `pick_at`.
    let presses: [(u32, &str); 5] = [
        (FPS * 2, "ArrowDown"),
        (FPS * 5, "ArrowDown"),
        (FPS * 7, "ArrowUp"),
        (FPS * 7 + 4, "ArrowUp"),
        (FPS * 11, "Enter"),
    ];
    let pick_at = FPS * 9;
    let end = FPS * 13;
    let mut prev: Option<Vec<u8>> = None;
    let mut held: Option<&str> = None;
    for k in 0..end {
        if let Some(key) = held.take() {
            ui.key(key, false);
        }
        if let Some((_, key)) = presses.iter().find(|(f, _)| *f == k) {
            ui.key(key, true);
            held = Some(key);
        }
        if k == pick_at {
            ui.open_roster(fate_ui::roster::RosterMode::Pick {
                activity: "Running Water".into(),
            });
        }
        ui.begin(dt as f32, 0.0);
        d.turn(0.3 * dt as f32, 0.0);
        let mut f = d.frame(&mut r, sim_dt, "");
        ui.end(&mut r, &mut f, &mut d);
        let img = r.capture(f);
        if k == FPS * 2 - 1 {
            crate::save_png(&out.join("garage-roster.png"), &img)?;
        }
        if k == FPS * 4 {
            crate::save_png(&out.join("garage-roster-sedan.png"), &img)?;
        }
        if k == FPS * 11 - 1 {
            crate::save_png(&out.join("garage-pick.png"), &img)?;
        }
        let px = halve(&img);
        let w = W / 2;
        let rect = match &prev {
            None => Some((0, 0, w, H / 2)),
            Some(p) => changed(p, &px, w),
        };
        let (x, y, rw, rh) = rect.unwrap_or((0, 0, 1, 1));
        let mut crop = Vec::with_capacity((rw * rh * 4) as usize);
        for row in y..y + rh {
            let s = ((row * w + x) * 4) as usize;
            crop.extend_from_slice(&px[s..s + (rw * 4) as usize]);
        }
        let mut frame = gif::Frame::from_rgba_speed(rw as u16, rh as u16, &mut crop, 10);
        frame.left = x as u16;
        frame.top = y as u16;
        frame.dispose = gif::DisposalMethod::Keep;
        frame.delay = (100 / FPS) as u16;
        enc.write_frame(&frame)?;
        prev = Some(px);
    }
    drop(enc);
    println!("wrote {}", out.join(name).display());
    Ok(())
}

/// `--repair-capture <dir>` (FATE-98): Repair on the roster in
/// `test.garage`, headless. The pickup's tyres are worn to 45% and the
/// inventory holds the bill. Writes `<dir>/garage-repair.png` (the card:
/// Repair on, the engine not repairable), `garage-repair-confirm.png` (R
/// once: the parts and the bill) and `garage-repaired.png` (R again).
pub fn run_repair(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.garage", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    {
        let w = &mut d.app.world;
        let parts: Vec<bevy_ecs::entity::Entity> = {
            let e = &w.resource::<fate_game::vehicle::Vehicles>().0[0];
            e.assembly
                .parts
                .iter()
                .zip(&e.parts)
                .filter(|(p, _)| p.part_id.starts_with("tire.") || p.part_id.starts_with("engine."))
                .map(|(_, pe)| *pe)
                .collect()
        };
        for pe in parts {
            if let Some(mut h) = w.get_mut::<fate_game::vehicle::PartHealth>(pe) {
                h.current = h.max * 0.45;
            }
        }
        // Enough of every material for the bill.
        let mut inv = w.resource_mut::<fate_game::items::Inventory>();
        for m in &fate_game::items::MaterialDefs::builtin().materials {
            *inv.materials.entry(m.id.clone()).or_default() += 20_000;
        }
    }
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = false;
    ui.open_screen("roster").map_err(anyhow::Error::msg)?;
    let dt = 1.0 / f64::from(FPS);
    let shots: [(u32, &str); 3] = [
        (FPS * 2, "garage-repair.png"),
        (FPS * 3, "garage-repair-confirm.png"),
        (FPS * 5, "garage-repaired.png"),
    ];
    let presses = [FPS * 2 + 1, FPS * 3 + 1];
    let mut held = false;
    for k in 0..=FPS * 5 {
        if held {
            ui.key("R", false);
            held = false;
        }
        if presses.contains(&k) {
            ui.key("R", true);
            held = true;
        }
        ui.begin(dt as f32, 0.0);
        d.turn(0.3 * dt as f32, 0.0);
        let mut f = d.frame(&mut r, dt / 3.0, "");
        ui.end(&mut r, &mut f, &mut d);
        let img = r.capture(f);
        if let Some((_, name)) = shots.iter().find(|(at, _)| *at == k) {
            crate::save_png(&out.join(name), &img)?;
            println!("wrote {}", out.join(name).display());
        }
    }
    Ok(())
}

/// `--pad-capture <dir>` (FATE-98): `test.garage.drive` headless. Writes
/// `<dir>/garage-pad.gif`: the pickup drives up to the garage bay, the
/// up-and-over door swings open about its hinge, and the pickup stops on
/// the pad; 800 × 450 at 8 fps, 14 s. Also `garage-bay-shut.png`,
/// `garage-bay-open.png` (the door at 0 and 90 degrees) and
/// `garage-pad-prompt.png` (the HUD's Garage prompt on the pad).
pub fn run_pad(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.garage.drive", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    d.mode = crate::demo::CameraMode::Orbit;
    d.orbit = fate_render::OrbitCamera {
        target: fate_core::Vec3::new(0.0, 1.5, -13.5),
        yaw: 0.45,
        pitch: 0.2,
        distance: 15.0,
    };
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = false;

    let name = "garage-pad.gif";
    let file = std::fs::File::create(out.join(name))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    let dt = 1.0 / f64::from(FPS);
    // The demo runs at most a few ticks a frame, so the drive (ticks 30 to
    // 360) and the stop take about 14 s of capture.
    let end = FPS * 14;
    let mut prev: Option<Vec<u8>> = None;
    for k in 0..end {
        if k == end - FPS {
            // The last second with the HUD: the Garage prompt on the pad.
            ui.show_hud = true;
        }
        ui.begin(dt as f32, 0.0);
        let mut f = d.frame(&mut r, dt, "");
        ui.end(&mut r, &mut f, &mut d);
        let img = r.capture(f);
        if k == FPS {
            crate::save_png(&out.join("garage-bay-shut.png"), &img)?;
        }
        if k == end - FPS - 1 {
            crate::save_png(&out.join("garage-bay-open.png"), &img)?;
        }
        if k == end - 1 {
            crate::save_png(&out.join("garage-pad-prompt.png"), &img)?;
        }
        let px = halve(&img);
        let w = W / 2;
        let rect = match &prev {
            None => Some((0, 0, w, H / 2)),
            Some(p) => changed(p, &px, w),
        };
        let (x, y, rw, rh) = rect.unwrap_or((0, 0, 1, 1));
        let mut crop = Vec::with_capacity((rw * rh * 4) as usize);
        for row in y..y + rh {
            let s = ((row * w + x) * 4) as usize;
            crop.extend_from_slice(&px[s..s + (rw * 4) as usize]);
        }
        let mut frame = gif::Frame::from_rgba_speed(rw as u16, rh as u16, &mut crop, 10);
        frame.left = x as u16;
        frame.top = y as u16;
        frame.dispose = gif::DisposalMethod::Keep;
        frame.delay = (100 / FPS) as u16;
        enc.write_frame(&frame)?;
        prev = Some(px);
    }
    drop(enc);
    println!("wrote {}", out.join(name).display());
    Ok(())
}

/// `--weapons-capture <dir>` (FATE-49): `test.weapons.mg` headless, from the
/// side. Writes `<dir>/mg-fire.gif`: the hood gun opening fire on the parked
/// pickup, with the muzzle flash, tracers (plasma-bolt, one round in three),
/// sparks and impact frames on the hits, and the HUD weapon block's rounds
/// and heat; 800 × 450 at 12 fps, 7 s. Also `mg-fire.png` mid-burst and
/// `mg-hud.png`, the HUD at the end.
pub fn run_weapons(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let fps = 12u32;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.weapons.mg", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    d.mode = crate::demo::CameraMode::Orbit;
    d.orbit = fate_render::OrbitCamera {
        target: fate_core::Vec3::new(0.0, 1.0, -12.5),
        yaw: 1.2,
        pitch: 0.16,
        distance: 19.0,
    };
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = true;
    let name = "mg-fire.gif";
    let file = std::fs::File::create(out.join(name))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    // A fixed 1/60 s step per sim tick, three ticks a frame: 20 ticks/s of
    // GIF time shows each round's flight, which lasts a couple of ticks.
    let end = fps * 7;
    let mut prev: Option<Vec<u8>> = None;
    for k in 0..end {
        ui.begin(1.0 / fps as f32, 0.0);
        let mut f = d.frame(&mut r, 3.0 * fate_core::DT_F64, "");
        ui.end(&mut r, &mut f, &mut d);
        let img = r.capture(f);
        if k == fps * 3 {
            crate::save_png(&out.join("mg-fire.png"), &img)?;
        }
        if k == end - 1 {
            crate::save_png(&out.join("mg-hud.png"), &img)?;
        }
        let px = halve(&img);
        let w = W / 2;
        let rect = match &prev {
            None => Some((0, 0, w, H / 2)),
            Some(p) => changed(p, &px, w),
        };
        let (x, y, rw, rh) = rect.unwrap_or((0, 0, 1, 1));
        let mut crop = Vec::with_capacity((rw * rh * 4) as usize);
        for row in y..y + rh {
            let s = ((row * w + x) * 4) as usize;
            crop.extend_from_slice(&px[s..s + (rw * 4) as usize]);
        }
        let mut frame = gif::Frame::from_rgba_speed(rw as u16, rh as u16, &mut crop, 10);
        frame.left = x as u16;
        frame.top = y as u16;
        frame.dispose = gif::DisposalMethod::Keep;
        frame.delay = (100 / fps) as u16;
        enc.write_frame(&frame)?;
        prev = Some(px);
    }
    drop(enc);
    println!("wrote {}", out.join(name).display());
    Ok(())
}
