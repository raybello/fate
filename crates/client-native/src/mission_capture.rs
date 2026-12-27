//! `--mission-capture <dir>` (FATE-37): renders Mission 1 headless from the
//! autoplay and writes the docs media, with the HUD and the cutscene layer:
//!
//! - `first-host-intro.gif`: the 25 s opening cutscene, 6 fps, 320 × 180;
//! - `first-host-playthrough.gif`: the whole mission after the intro, one
//!   frame every 1.2 s of play (7.5× speed);
//! - `first-host-crane.gif`: the crane loading the crate (FATE-125), from
//!   possessing it to jumping back to the truck, a frame every 0.2 s of
//!   play (1.25× speed);
//! - `first-host-<beat>.png`: a 960 × 540 still two seconds into most
//!   beats, and `first-host-spark-impact.png` at the impact flash.
//!
//! Every frame advances exactly one fixed tick, so captures are
//! reproducible.

use std::path::Path;

use anyhow::{Context, Result};
use fate_game::mission::MissionRun;
use fate_render::{RenderConfig, Renderer};

use crate::demo::game_ui::GameUi;
use crate::demo::{CameraMode, Demo};

const GIF_W: u32 = 320;
const GIF_H: u32 = 180;

/// Stills (and the frames the GIFs are scaled from), px.
const STILL_W: u32 = 960;
const STILL_H: u32 = 540;

/// Ticks to the last capture: the mission completes at 12,180, and the
/// camp shows for a few seconds after.
const END_TICK: u32 = 13_200;

/// The crane GIF's camera: turned off the crane's tail (towards its right),
/// rad, pitched down, rad, and this far back, m.
const CRANE_CAM_YAW: f32 = 0.25;
const CRANE_CAM_PITCH: f32 = 0.32;
const CRANE_CAM_DISTANCE: f32 = 17.0;

fn renderer(w: u32, h: u32) -> Result<Renderer> {
    let mut cfg = RenderConfig::new(w, h);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    r.lighting = fate_render::Lighting::preset("dusk").unwrap_or_default();
    Ok(r)
}

struct Gif {
    enc: gif::Encoder<std::io::BufWriter<std::fs::File>>,
    frames: u32,
}

impl Gif {
    fn new(path: &Path) -> Result<Self> {
        let file =
            std::fs::File::create(path).with_context(|| format!("create {}", path.display()))?;
        let mut enc = gif::Encoder::new(
            std::io::BufWriter::new(file),
            GIF_W as u16,
            GIF_H as u16,
            &[],
        )?;
        enc.set_repeat(gif::Repeat::Infinite)?;
        Ok(Self { enc, frames: 0 })
    }

    fn push(&mut self, rgba: &mut [u8]) -> Result<()> {
        let mut f = gif::Frame::from_rgba_speed(GIF_W as u16, GIF_H as u16, rgba, 10);
        f.delay = 16;
        self.enc.write_frame(&f)?;
        self.frames += 1;
        Ok(())
    }
}

/// Captures Mission 1 into `out`.
pub fn run(out: &Path, seed: u64) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut r = renderer(STILL_W, STILL_H)?;
    let mut d = Demo::new(&mut r, "m1.first_host", seed).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let mut ui = GameUi::new(&mut r, None, Box::new(|_| {}), false);
    ui.show_hud = true;
    // Frames render at 960 × 540: stills keep that size, GIF frames are
    // halved.
    let mut intro = Gif::new(&out.join("first-host-intro.gif"))?;
    let mut play = Gif::new(&out.join("first-host-playthrough.gif"))?;
    let mut crane = Gif::new(&out.join("first-host-crane.gif"))?;
    let mut stills: Vec<(u32, String)> = vec![(9 * 60 + 12, "spark-impact".into())];
    let mut last_beat = String::new();
    let mut beat_still_at: Option<(u32, String)> = None;
    let dt = fate_core::DT_F64;
    for tick in 0..END_TICK {
        // In the crane, a wider camera from behind shows the boom, the
        // swinging load and the truck's bed on its left together.
        let crane_yaw = {
            let w = &d.app.world;
            w.get_resource::<fate_game::possess::Possession>()
                .filter(|p| fate_game::crane::is_crane(w, p.host))
                .and_then(|_| fate_game::crane::rigs(w).first().copied())
                .map(|rig| {
                    use fate_sim::PhysicsWorld as _;
                    let rot = w
                        .resource::<fate_game::physics::Physics>()
                        .world
                        .body_state(rig.frame)
                        .rot;
                    let fwd = rot * fate_core::Vec3::NEG_Z;
                    fwd.x.atan2(fwd.z) + std::f32::consts::PI + CRANE_CAM_YAW
                })
        };
        match crane_yaw {
            Some(yaw) => {
                d.mode = CameraMode::Orbit;
                d.orbit.yaw = yaw;
                d.orbit.pitch = CRANE_CAM_PITCH;
                d.orbit.distance = CRANE_CAM_DISTANCE;
            }
            None => d.mode = CameraMode::Chase,
        }
        let _ = ui.begin(dt as f32, d.forward_speed());
        let mut f = d.frame(&mut r, dt, "");
        let _ = ui.end(&mut r, &mut f, &mut d);
        let (beat, in_cut) = {
            let run = d.app.world.resource::<MissionRun>();
            (
                run.beat_def()
                    .map_or("complete".to_string(), |b| b.id.clone()),
                run.cutscene.is_some(),
            )
        };
        // A still two seconds into every beat after the intro.
        if beat != last_beat {
            last_beat.clone_from(&beat);
            if !matches!(
                beat.as_str(),
                "spark_fall" | "fit_tires" | "camp" | "complete"
            ) {
                beat_still_at = Some((tick + 120, beat.clone()));
            }
        }
        let want_still = stills.first().is_some_and(|(t, _)| *t == tick)
            || beat_still_at.as_ref().is_some_and(|(t, _)| *t == tick);
        let in_intro = tick < 25 * 60 + 30;
        let gif_frame = (in_intro && tick % 10 == 0) || (!in_intro && tick % 72 == 0);
        let in_crane = d
            .app
            .world
            .get_resource::<fate_game::possess::Possession>()
            .is_some_and(|p| fate_game::crane::is_crane(&d.app.world, p.host));
        let crane_frame = in_crane && tick % 12 == 0;
        if gif_frame || want_still || crane_frame {
            let img = r.capture(f);
            if crane_frame {
                let mut half = shrink(&img.rgba, img.width, img.height, GIF_W, GIF_H);
                crane.push(&mut half)?;
            }
            if gif_frame {
                let mut half = shrink(&img.rgba, img.width, img.height, GIF_W, GIF_H);
                if in_intro {
                    intro.push(&mut half)?;
                } else {
                    play.push(&mut half)?;
                }
            }
            if want_still {
                let name = if stills.first().is_some_and(|(t, _)| *t == tick) {
                    stills.remove(0).1
                } else {
                    beat_still_at.take().map_or_else(String::new, |(_, b)| b)
                };
                crate::save_png(&out.join(format!("first-host-{name}.png")), &img)?;
            }
        } else {
            r.end_frame(f);
        }
        if tick % 1200 == 0 {
            println!(
                "mission-capture: tick {tick} beat {beat}{}",
                if in_cut { " (cutscene)" } else { "" }
            );
        }
    }
    drop(intro.enc);
    drop(play.enc);
    drop(crane.enc);
    println!(
        "mission-capture: {} intro frames, {} playthrough frames, {} crane frames into {}",
        intro.frames,
        play.frames,
        crane.frames,
        out.display()
    );
    Ok(())
}

/// A box-filtered copy of an RGBA image at `ow` × `oh`.
fn shrink(rgba: &[u8], w: u32, h: u32, ow: u32, oh: u32) -> Vec<u8> {
    let (w, h, ow, oh) = (w as usize, h as usize, ow as usize, oh as usize);
    let mut out = vec![0u8; ow * oh * 4];
    for y in 0..oh {
        let (y0, y1) = (y * h / oh, ((y + 1) * h / oh).max(y * h / oh + 1));
        for x in 0..ow {
            let (x0, x1) = (x * w / ow, ((x + 1) * w / ow).max(x * w / ow + 1));
            let n = ((y1 - y0) * (x1 - x0)) as u32;
            for c in 0..4 {
                let mut sum = 0u32;
                for yy in y0..y1 {
                    for xx in x0..x1 {
                        sum += u32::from(rgba[(yy * w + xx) * 4 + c]);
                    }
                }
                out[(y * ow + x) * 4 + c] = ((sum + n / 2) / n) as u8;
            }
        }
    }
    out
}
