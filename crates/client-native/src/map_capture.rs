//! `--map-capture <dir>` (FATE-146): plays `m2.running_water` headless and
//! writes the map screen's docs media:
//!
//! - `map.gif`: the HUD with the sites on the radar, M opening the map on
//!   the pickup at the camp, a drag bringing the pipe depot to the middle,
//!   the wheel zooming in on it, the ford and the pump stations, zooming out
//!   over the whole chart, C centring on the pickup, zooming in on the camp
//!   and Esc closing it; 800 × 450 at 10 fps, rendered at 1600 × 900 and
//!   halved (the docs copy is re-encoded smaller with ffmpeg, see
//!   `docs/design/ui-hud.md`);
//! - `map-open.png`, `map-camp.png`, `map-depot.png`, `map-world.png` and
//!   `map-radar.png`: 1600 × 900 stills of those beats.
//!
//! Every input goes through `GameUi` as a player's would: keys, the wheel
//! and a pointer drag. Each frame is 0.1 s of play, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_render::{RenderConfig, Renderer};
use fate_ui::map::MarkerKind;
use fate_ui::settings::Wheel;

use crate::demo::Demo;
use crate::demo::game_ui::GameUi;

const W: u32 = 1600;
const H: u32 = 900;
const FPS: u32 = 10;

/// One frame of play: input, the sim and the UI. Returns the image.
fn step(ui: &mut GameUi, d: &mut Demo, r: &mut Renderer) -> fate_render::Image {
    let dt = 1.0 / f64::from(FPS);
    if let (Some(f), true) = (ui.begin(dt as f32, d.forward_speed()), d.playing()) {
        d.set_live_input(f);
    }
    let mut f = d.frame(r, dt, "");
    ui.end(r, &mut f, d);
    r.capture(f)
}

/// Captures the map screen; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::with_mode(&mut r, "m2.running_water", 1, true).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = true;
    // Hold E to skip the intro, then wait for the terrain chart.
    for k in 0..400 {
        if k == 3 {
            ui.key("E", true);
        }
        if k == 15 {
            ui.key("E", false);
        }
        let _ = step(&mut ui, &mut d, &mut r);
        if k > 30 && ui.map_charted() {
            break;
        }
    }
    anyhow::ensure!(ui.map_charted(), "the terrain chart did not finish");

    let file = std::fs::File::create(out.join("map.gif"))?;
    let mut enc = gif::Encoder::new(
        std::io::BufWriter::new(file),
        (W / 2) as u16,
        (H / 2) as u16,
        &[],
    )?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    let ppp = ui.pixels_per_point;
    let mut prev: Option<Vec<u8>> = None;
    let mut held: Vec<&str> = Vec::new();
    let mut drag: Option<((f32, f32), (f32, f32))> = None;
    let end = FPS * 15;
    // The map frame's centre, where the drag ends and C centres.
    let centre = {
        let c = ui.map_frame_rect().center();
        (c.x, c.y)
    };
    for k in 0..end {
        for key in held.drain(..) {
            ui.key(key, false);
        }
        let press = |ui: &mut GameUi, held: &mut Vec<&'static str>, key: &'static str| {
            ui.key(key, true);
            held.push(key);
        };
        match k {
            // 0-1.5 s: the HUD, the sites on the radar.
            15 => press(&mut ui, &mut held, "M"),
            // 3 s: drag the pipe depot to the middle.
            30 => {
                let view = d.map_view();
                let depot = view
                    .markers
                    .iter()
                    .find(|m| m.kind == MarkerKind::PipeDepot)
                    .context("a depot marker")?;
                let from = map_screen_pos(&ui, depot.x, depot.z);
                drag = Some((from, centre));
                ui.pointer_moved(from.0 * ppp, from.1 * ppp);
                ui.pointer_button(0, true);
            }
            31..=50 => {
                if let Some((a, b)) = drag {
                    let s = (k - 30) as f32 / 20.0;
                    let s = s * s * (3.0 - 2.0 * s);
                    let p = (a.0 + (b.0 - a.0) * s, a.1 + (b.1 - a.1) * s);
                    ui.pointer_moved(p.0 * ppp, p.1 * ppp);
                }
                if k == 50 {
                    ui.pointer_button(0, false);
                }
            }
            // 5.5 s: the wheel zooms in on the depot, the ford and the pumps.
            55 | 58 | 61 | 64 => ui.input.wheel(Wheel::Up),
            // 8 s: zoom out over the whole chart.
            80 | 82 | 84 | 86 | 88 | 90 | 92 => ui.input.wheel(Wheel::Down),
            // 10.5 s: C centres on the pickup at the camp; zoom in on it.
            105 => press(&mut ui, &mut held, "C"),
            110 | 113 | 116 | 119 => {
                ui.pointer_moved(centre.0 * ppp, centre.1 * ppp);
                ui.input.wheel(Wheel::Up);
            }
            // 13.5 s: Esc closes the map.
            135 => press(&mut ui, &mut held, "Escape"),
            _ => {}
        }
        let img = step(&mut ui, &mut d, &mut r);
        let still = match k {
            12 => Some("map-radar.png"),
            25 => Some("map-open.png"),
            75 => Some("map-depot.png"),
            100 => Some("map-world.png"),
            130 => Some("map-camp.png"),
            _ => None,
        };
        if let Some(name) = still {
            crate::save_png(&out.join(name), &img)?;
        }
        let px = crate::camp_capture::halve(&img);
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
    anyhow::ensure!(ui.map.is_none(), "Esc did not close the map");
    println!("wrote {}", out.join("map.gif").display());
    Ok(())
}

/// Where world `(x, z)` is on the open map, in screen points.
fn map_screen_pos(ui: &GameUi, x: f32, z: f32) -> (f32, f32) {
    let m = ui.map.as_ref().expect("the map is open");
    let q = m.to_screen(ui.map_frame_rect(), &ui.theme, x, z);
    (q.x, q.y)
}
