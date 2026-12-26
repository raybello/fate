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
fn halve(img: &Image) -> Vec<u8> {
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
fn changed(a: &[u8], b: &[u8], w: u32) -> Option<(u32, u32, u32, u32)> {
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
