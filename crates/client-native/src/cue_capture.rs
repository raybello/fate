//! `--cue-capture <dir>` (FATE-158): plays Mission 1 and Mission 2's
//! autoplays and the camp headless with the full HUD, and writes, for each
//! objective of the audit, a still without the objective cues
//! (`<name>-before.png`), one with them (`<name>-after.png`) and a GIF
//! (`<name>.gif`, 320 × 180; the park ring and the dig path 426 × 240):
//!
//! - `m1-park.gif` runs from the loading-bay objective's start until the
//!   ring has flashed its confirm colour;
//! - `m2-dig-path.gif` runs over the dig, from above, so the path's
//!   stretches turn to the confirm colour as they are dug;
//! - `cue-cost.txt`: the cues' CPU time per frame and instance count over
//!   Mission 2's dig, and the GPU time with and without them on one frame.
//!
//! Frames between captures are skipped by stepping the sim alone; each
//! capture renders warm-up frames first so the terrain has meshed.

use std::path::Path;

use anyhow::{Context, Result};
use fate_game::mission::MissionRun;
use fate_render::{RenderConfig, Renderer};

use crate::demo::game_ui::GameUi;
use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

pub(crate) fn frame(r: &mut Renderer, ui: &mut GameUi, d: &mut Demo) -> fate_render::Image {
    let dt = fate_core::DT_F64;
    let _ = ui.begin(dt as f32, d.forward_speed());
    let mut f = d.frame(r, dt, "");
    let _ = ui.end(r, &mut f, d);
    r.capture(f)
}

/// A GIF at 1/`div` of the capture size.
pub(crate) struct Gif {
    enc: gif::Encoder<std::io::BufWriter<std::fs::File>>,
    div: u32,
}

impl Gif {
    pub(crate) fn new(path: &Path, div: u32) -> Result<Self> {
        let file =
            std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
        let mut enc = gif::Encoder::new(
            std::io::BufWriter::new(file),
            (W / div) as u16,
            (H / div) as u16,
            &[],
        )?;
        enc.set_repeat(gif::Repeat::Infinite)?;
        Ok(Self { enc, div })
    }

    pub(crate) fn push(&mut self, img: &fate_render::Image, delay: u16) -> Result<()> {
        let (w, h, n) = (W / self.div, H / self.div, self.div);
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let mut acc = [0u32; 4];
                for dy in 0..n {
                    for dx in 0..n {
                        let i = (((y * n + dy) * img.width + x * n + dx) * 4) as usize;
                        for (c, a) in acc.iter_mut().enumerate() {
                            *a += u32::from(img.rgba[i + c]);
                        }
                    }
                }
                let o = ((y * w + x) * 4) as usize;
                for c in 0..4 {
                    px[o + c] = (acc[c] / (n * n)) as u8;
                }
            }
        }
        let mut f = gif::Frame::from_rgba_speed(w as u16, h as u16, &mut px, 10);
        f.delay = delay;
        self.enc.write_frame(&f)?;
        Ok(())
    }
}

/// The current (beat id, objective index), or `None` when complete.
fn at(d: &Demo) -> Option<(String, usize)> {
    let run = d.app.world.get_resource::<MissionRun>()?;
    if run.complete || !run.beat_started || run.cutscene.is_some() {
        return None;
    }
    Some((run.beat_def()?.id.clone(), run.objective))
}

/// Steps the sim alone until `(beat, objective)` is in hand (or `limit`
/// ticks pass), then renders warm-up frames.
fn reach(
    d: &mut Demo,
    r: &mut Renderer,
    ui: &mut GameUi,
    beat: &str,
    objective: usize,
    limit: u32,
) -> Result<()> {
    let mut n = 0;
    while at(d).is_none_or(|(b, o)| b != beat || o != objective) {
        d.app.step_ticks(1);
        n += 1;
        anyhow::ensure!(n < limit, "{beat}/{objective} not reached in {limit} ticks");
    }
    for _ in 0..20 {
        let _ = frame(r, ui, d);
    }
    Ok(())
}

/// Before and after stills, then a GIF of `ticks` frames (every second
/// one kept), for the objective in hand.
fn shoot(
    out: &Path,
    name: &str,
    d: &mut Demo,
    r: &mut Renderer,
    ui: &mut GameUi,
    ticks: u32,
) -> Result<()> {
    d.cues.hidden = true;
    let before = frame(r, ui, d);
    d.cues.hidden = false;
    let after = frame(r, ui, d);
    crate::save_png(&out.join(format!("{name}-before.png")), &before)?;
    crate::save_png(&out.join(format!("{name}-after.png")), &after)?;
    let mut g = Gif::new(&out.join(format!("{name}.gif")), 4)?;
    for k in 0..ticks {
        let img = frame(r, ui, d);
        if k.is_multiple_of(3) {
            g.push(&img, 5)?;
        }
    }
    println!("wrote {name}: {} targets", d.cues.targets.len());
    Ok(())
}

pub(crate) fn new_ui(r: &mut Renderer) -> GameUi {
    let mut ui = GameUi::new(r, None, Box::new(|_| {}), false);
    ui.show_hud = true;
    ui
}

/// One paused frame drawn with and without the cues in 100 interleaved
/// pairs (each drained by its read-back): the median difference in frame
/// time.
fn gpu_ab(d: &mut Demo, r: &mut Renderer, ui: &mut GameUi, scene: &str) -> String {
    d.paused = true;
    let mut diffs = Vec::new();
    let mut inst = 0;
    for _ in 0..100 {
        let mut t = [0.0f64; 2];
        for (i, hidden) in [true, false].into_iter().enumerate() {
            d.cues.hidden = hidden;
            let s = std::time::Instant::now();
            let _ = frame(r, ui, d);
            t[i] = s.elapsed().as_secs_f64() * 1e3;
        }
        inst = d.cues.instances;
        diffs.push(t[1] - t[0]);
    }
    d.cues.hidden = false;
    d.paused = false;
    diffs.sort_by(f64::total_cmp);
    format!(
        "{scene}, one paused frame, 100 interleaved pairs: frame time with cues minus without, median {:.3} ms (p25 {:.3}, p75 {:.3}); {inst} instances\n",
        diffs[50], diffs[25], diffs[75]
    )
}

/// Renders the captures; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut ui = new_ui(&mut r);

    // Mission 1.
    {
        let mut d = Demo::new(&mut r, "test.m1.autoplay", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        let shots: [(&str, usize, &str, u32); 8] = [
            ("wake", 0, "m1-drive", 90),
            ("find_tires", 0, "m1-scavenge", 90),
            ("craft_tires", 0, "m1-craft", 2),
            ("the_road", 0, "m1-ford", 90),
            ("the_road", 1, "m1-site", 90),
            ("possess", 0, "m1-park", 0),
            ("possess", 1, "m1-possess", 60),
            ("possess", 2, "m1-load", 60),
        ];
        for (beat, o, name, ticks) in shots {
            reach(&mut d, &mut r, &mut ui, beat, o, 40_000)?;
            if name == "m1-drive" {
                // Past the spark fall's impact flash.
                for _ in 0..240 {
                    let _ = frame(&mut r, &mut ui, &mut d);
                }
            }
            if name == "m1-park" {
                // The park ring from the objective's start until it has
                // flashed its confirm colour.
                d.cues.hidden = true;
                let before = frame(&mut r, &mut ui, &mut d);
                d.cues.hidden = false;
                let after = frame(&mut r, &mut ui, &mut d);
                crate::save_png(&out.join("m1-park-before.png"), &before)?;
                crate::save_png(&out.join("m1-park-after.png"), &after)?;
                let mut g = Gif::new(&out.join("m1-park.gif"), 3)?;
                let mut k = 0u32;
                let mut done_at = None;
                loop {
                    let img = frame(&mut r, &mut ui, &mut d);
                    if k.is_multiple_of(5) {
                        g.push(&img, 8)?;
                    }
                    if done_at.is_none() && at(&d).is_none_or(|(b, o)| b != "possess" || o != 0) {
                        done_at = Some(k);
                        crate::save_png(&out.join("m1-park-confirm.png"), &img)?;
                    }
                    k += 1;
                    if done_at.is_some_and(|t| k > t + 90) || k > 2400 {
                        break;
                    }
                }
                println!("wrote m1-park ({k} frames)");
                continue;
            }
            shoot(out, name, &mut d, &mut r, &mut ui, ticks)?;
        }
        reach(&mut d, &mut r, &mut ui, "deliver", 0, 40_000)?;
        shoot(out, "m1-deliver", &mut d, &mut r, &mut ui, 90)?;
    }

    // The camp: its stations.
    {
        let mut d = Demo::new(&mut r, "test.camp", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        d.set_chase_focus();
        for _ in 0..60 {
            let _ = frame(&mut r, &mut ui, &mut d);
        }
        shoot(out, "camp-stations", &mut d, &mut r, &mut ui, 60)?;
    }

    // Mission 2.
    let mut cost = String::new();
    {
        let mut d = Demo::new(&mut r, "test.m2.autoplay", 1).map_err(anyhow::Error::msg)?;
        d.show_overlay = false;
        reach(&mut d, &mut r, &mut ui, "dig", 0, 40_000)?;
        shoot(out, "m2-possess", &mut d, &mut r, &mut ui, 60)?;
        reach(&mut d, &mut r, &mut ui, "dig", 1, 40_000)?;
        // The dig path from above, the stretches turning as they are dug.
        d.mode = CameraMode::Orbit;
        d.orbit.pitch = 0.75;
        d.orbit.distance = 30.0;
        d.orbit.yaw = 0.9;
        for _ in 0..10 {
            let _ = frame(&mut r, &mut ui, &mut d);
        }
        d.cues.hidden = true;
        let before = frame(&mut r, &mut ui, &mut d);
        d.cues.hidden = false;
        let after = frame(&mut r, &mut ui, &mut d);
        crate::save_png(&out.join("m2-dig-path-before.png"), &before)?;
        crate::save_png(&out.join("m2-dig-path-after.png"), &after)?;
        let mut g = Gif::new(&out.join("m2-dig-path.gif"), 3)?;
        let (mut ms, mut inst) = (Vec::new(), Vec::new());
        let mut k = 0u32;
        while at(&d).is_some_and(|(b, _)| b == "dig") && k < 12_000 {
            let img = frame(&mut r, &mut ui, &mut d);
            ms.push(d.cues.last_ms);
            inst.push(d.cues.instances);
            if k.is_multiple_of(240) {
                g.push(&img, 10)?;
            }
            if k == 1800 {
                crate::save_png(&out.join("m2-dig-path-progress.png"), &img)?;
                cost.push_str(&gpu_ab(&mut d, &mut r, &mut ui, "Mission 2 dig"));
            }
            k += 1;
        }
        drop(g);
        println!("wrote m2-dig-path ({k} frames)");
        ms.sort_by(f64::total_cmp);
        let q = |v: &[f64], p: f64| v[((v.len() - 1) as f64 * p) as usize];
        let max_inst = inst.iter().copied().max().unwrap_or(0);
        cost.push_str(&format!(
            "Mission 2 dig, {} frames: cue CPU per frame median {:.3} ms, p95 {:.3} ms, max {:.3} ms; up to {max_inst} instances\n",
            ms.len(),
            q(&ms, 0.5),
            q(&ms, 0.95),
            ms.last().copied().unwrap_or(0.0)
        ));
        reach(&mut d, &mut r, &mut ui, "pipes", 0, 40_000)?;
        shoot(out, "m2-haul-depot", &mut d, &mut r, &mut ui, 90)?;
        // With a pipe in the bed the ring moves to the pump yard.
        let mut n = 0;
        while fate_game::objective_cues::mission_targets(&d.app.world)
            .first()
            .is_none_or(|t| t.label != "Pump yard")
        {
            d.app.step_ticks(1);
            n += 1;
            anyhow::ensure!(n < 20_000, "no pump yard ring");
        }
        for _ in 0..20 {
            let _ = frame(&mut r, &mut ui, &mut d);
        }
        shoot(out, "m2-haul-yard", &mut d, &mut r, &mut ui, 90)?;
        reach(&mut d, &mut r, &mut ui, "pumps", 0, 40_000)?;
        d.mode = CameraMode::Orbit;
        d.orbit.pitch = 0.6;
        d.orbit.distance = 34.0;
        d.orbit.yaw = 2.2;
        for _ in 0..10 {
            let _ = frame(&mut r, &mut ui, &mut d);
        }
        shoot(out, "m2-hold", &mut d, &mut r, &mut ui, 90)?;
        cost.push_str(&gpu_ab(&mut d, &mut r, &mut ui, "Mission 2 hold"));
    }
    std::fs::write(out.join("cue-cost.txt"), &cost)?;
    print!("{cost}");
    Ok(())
}
