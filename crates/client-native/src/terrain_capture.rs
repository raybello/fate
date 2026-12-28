//! `--terrain-capture <dir>` (FATE-133): renders `test.tunnel.drive`
//! headless and writes the docs media, 640 × 360 GIFs:
//!
//! - `tunnel-dig.gif`: the tunnel dug through the hill, segment by segment,
//!   seen from beside the entrance;
//! - `tunnel-drive.gif`: the pickup driving through it, chase camera;
//! - `crater.gif`: the blast beside the exit and its crater;
//! - `tunnel.png`, `crater.png`: 1280 × 720 stills.
//!
//! Every frame advances one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::Vec3;
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo};

const W: u32 = 1280;
const H: u32 = 720;

/// A GIF writer at half size.
struct Gif(gif::Encoder<std::io::BufWriter<std::fs::File>>);

impl Gif {
    fn new(path: &Path) -> Result<Self> {
        let file = std::fs::File::create(path)?;
        let mut enc = gif::Encoder::new(
            std::io::BufWriter::new(file),
            (W / 2) as u16,
            (H / 2) as u16,
            &[],
        )?;
        enc.set_repeat(gif::Repeat::Infinite)?;
        Ok(Self(enc))
    }

    fn push(&mut self, img: &fate_render::Image, delay: u16) -> Result<()> {
        let mut px = crate::camp_capture::halve(img);
        let mut frame = gif::Frame::from_rgba_speed((W / 2) as u16, (H / 2) as u16, &mut px, 10);
        frame.delay = delay;
        self.0.write_frame(&frame)?;
        Ok(())
    }
}

/// Renders the tunnel scene; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    use fate_game::scenarios::{BLAST_AT, BLAST_TICK, DRIVE_FROM, HILL_Z};
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.tunnel.drive", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let dt = fate_core::DT_F64;
    let step = |d: &mut Demo, r: &mut Renderer| {
        let f = d.frame(r, dt, "");
        r.capture(f)
    };
    let tick = |d: &Demo| d.app.world.resource::<fate_core::Tick>().0;

    // The dig, from beside and in front of the entrance: a free orbit.
    let follow = d.focus.take();
    d.mode = CameraMode::Orbit;
    d.orbit.target = Vec3::new(0.0, 6.0, HILL_Z + 8.0);
    d.orbit.yaw = 0.55;
    d.orbit.pitch = 0.18;
    d.orbit.distance = 30.0;
    let mut dig = Gif::new(&out.join("tunnel-dig.gif"))?;
    while tick(&d) < DRIVE_FROM - 20 {
        let img = step(&mut d, &mut r);
        if tick(&d) >= 24 && tick(&d).is_multiple_of(4) {
            dig.push(&img, 6)?;
        }
    }
    drop(dig);
    // Inside, looking down the tunnel.
    d.orbit.target = Vec3::new(0.0, 5.6, HILL_Z);
    d.orbit.yaw = 0.0;
    d.orbit.pitch = 0.04;
    d.orbit.distance = 14.0;
    let mut still = step(&mut d, &mut r);
    for _ in 0..4 {
        still = step(&mut d, &mut r);
    }
    crate::save_png(&out.join("tunnel.png"), &still)?;

    // The drive through, behind the pickup.
    d.focus = follow;
    d.mode = CameraMode::Chase;
    let mut drive = Gif::new(&out.join("tunnel-drive.gif"))?;
    while tick(&d) < BLAST_TICK - 50 {
        let img = step(&mut d, &mut r);
        if tick(&d) >= DRIVE_FROM + 60 && tick(&d).is_multiple_of(10) {
            drive.push(&img, 12)?;
        }
    }
    drop(drive);

    // The blast by the exit, from across the road.
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = BLAST_AT + Vec3::new(0.0, 1.0, 0.0);
    d.orbit.yaw = 2.2;
    d.orbit.pitch = 0.35;
    d.orbit.distance = 26.0;
    let mut crater = Gif::new(&out.join("crater.gif"))?;
    let mut last = step(&mut d, &mut r);
    while tick(&d) < BLAST_TICK + 110 {
        last = step(&mut d, &mut r);
        if tick(&d) >= BLAST_TICK - 10 && tick(&d).is_multiple_of(3) {
            crater.push(&last, 6)?;
        }
    }
    drop(crater);
    crate::save_png(&out.join("crater.png"), &last)?;
    println!(
        "wrote the tunnel and crater GIFs to {} (tick {})",
        out.display(),
        tick(&d)
    );
    Ok(())
}
