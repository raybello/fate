//! `--workbench-capture <dir>` (FATE-136): the workbench screen headless,
//! a full craft through the solo store. Writes:
//!
//! - `<dir>/workbench-craft.gif`: the screen opening on the Craft tab, the
//!   Uncommon armour sheet's pattern offer chosen, its perk changed, the craft confirmed and made, then the
//!   Parts tab and a tune of the new sheet; 800 × 450 at 8 fps, rendered at
//!   1600 × 900 and halved;
//! - `workbench-offer.png`, `workbench-confirm.png`, `workbench-made.png`
//!   and `workbench-tuned.png`: stills of those moments.
//!
//! The scene is `test.craft.fit` (the pickup at the camp workbench) with a
//! solo store in memory. The account ([`Demo::seed_workbench_account`],
//! shared with the web's `?account=workbench`) comes the way a player's
//! does: a pre-store save with three Uncommon armour sheets and materials
//! is imported once; the three are dismantled through the store, which
//! unlocks the pattern with their perks; and the Water Works is contributed
//! through the store, which gives the Smelter. Every frame advances a fixed
//! step, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};

use crate::demo::Demo;
use crate::demo::game_ui::GameUi;

const W: u32 = 1600;
const H: u32 = 900;
const FPS: u32 = 8;

pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.craft.fit", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // The scene's own script (craft, fit, drive, repair) runs first,
    // before the store is attached; the row is the armour sheet's Uncommon
    // offer.
    let row = d.seed_workbench_account().map_err(anyhow::Error::msg)?;
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = true;

    let name = "workbench-craft.gif";
    let file = std::fs::File::create(out.join(name))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    // The script: (frame, key) presses, released on the next frame.
    let open = FPS * 2;
    let mut presses: Vec<(u32, &str)> = vec![];
    let mut k = open + FPS;
    for _ in 0..row {
        presses.push((k, "ArrowDown"));
        k += 3;
    }
    let offer = k + FPS;
    presses.push((offer, "ArrowRight"));
    let confirm = offer + FPS;
    presses.push((confirm, "Enter"));
    let craft = confirm + FPS + FPS / 2;
    presses.push((craft, "Enter"));
    // The craft's time (8 s) passes at 4 s a frame of sim time.
    let made = craft + FPS * 3;
    let parts = made + FPS * 2;
    presses.push((parts, "Shift"));
    // The new sheet is the last spare part.
    let tune = parts + FPS;
    for j in 0..8 {
        presses.push((tune + j, "ArrowDown"));
    }
    presses.push((tune + 10, "E"));
    presses.push((tune + 10 + FPS, "E"));
    let end = tune + 10 + FPS * 3;
    let shots = [
        (offer + FPS - 1, "workbench-offer.png"),
        (confirm + FPS, "workbench-confirm.png"),
        (made + FPS, "workbench-made.png"),
        (end - 1, "workbench-tuned.png"),
    ];
    let dt = 1.0 / f64::from(FPS);
    let mut prev: Option<Vec<u8>> = None;
    let mut held: Vec<&str> = vec![];
    for f in 0..end {
        if f == open {
            ui.open_screen("workbench").map_err(anyhow::Error::msg)?;
        }
        for key in held.drain(..) {
            ui.key(key, false);
        }
        for (_, key) in presses.iter().filter(|(at, _)| *at == f) {
            ui.key(key, true);
            held.push(key);
        }
        // While crafting, time runs fast so the 8 s craft fits the GIF:
        // four frames of play for each one captured.
        if (craft + 1..made).contains(&f) {
            for _ in 0..3 {
                ui.begin(dt as f32, 0.0);
                let mut fr = d.frame(&mut r, dt, "");
                ui.end(&mut r, &mut fr, &mut d);
            }
        }
        ui.begin(dt as f32, 0.0);
        let mut fr = d.frame(&mut r, dt, "");
        ui.end(&mut r, &mut fr, &mut d);
        let img = r.capture(fr);
        if let Some((_, n)) = shots.iter().find(|(at, _)| *at == f) {
            crate::save_png(&out.join(n), &img)?;
            println!("wrote {}", out.join(n).display());
        }
        let px = crate::garage_capture::halve(&img);
        let w = W / 2;
        let rect = match &prev {
            None => Some((0, 0, w, H / 2)),
            Some(p) => crate::garage_capture::changed(p, &px, w),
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
