//! `--nav-capture <dir>` (FATE-126): renders `test.tunnel.drive` headless
//! with the navmesh overlay and writes the docs media:
//!
//! - `navmesh-dig.gif`: tiles rebuilding as the tunnel is dug, 640 × 360;
//! - `navmesh-tunnel.png`, `navmesh-crater.png`: 1280 × 720 stills;
//! - `navmesh-swarm.gif`, `navmesh-swarm.png`: 60 Skitters walking the
//!   navmesh to the parked pickup on the Mission 2 map.
//!
//! Every frame advances one fixed tick, so captures repeat.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::Vec3;
use fate_render::{RenderConfig, Renderer};

use crate::demo::{CameraMode, Demo, terrain_view};

const W: u32 = 1280;
const H: u32 = 720;

/// Renders the scene; see the module docs.
pub fn run(out: &Path) -> Result<()> {
    use fate_game::scenarios::{BLAST_AT, BLAST_TICK, DRIVE_FROM, HILL_Z};
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    terrain_view::SHOW_NAV.store(true, std::sync::atomic::Ordering::Relaxed);
    let mut cfg = RenderConfig::new(W, H);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "test.tunnel.drive", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let tick = |d: &Demo| d.app.world.resource::<fate_core::Tick>().0;
    let step = |d: &mut Demo, r: &mut Renderer| {
        let f = d.frame(r, fate_core::DT_F64, "");
        r.capture(f)
    };
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = Vec3::new(0.0, 6.0, HILL_Z + 8.0);
    d.orbit.yaw = 0.55;
    d.orbit.pitch = 0.45;
    d.orbit.distance = 34.0;
    let file = std::fs::File::create(out.join("navmesh-dig.gif"))?;
    let (gw, gh) = ((W / 2) as u16, (H / 2) as u16);
    let mut enc = gif::Encoder::new(std::io::BufWriter::new(file), gw, gh, &[])?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    while tick(&d) < DRIVE_FROM - 20 {
        let img = step(&mut d, &mut r);
        if tick(&d) >= 24 && tick(&d).is_multiple_of(6) {
            let mut px = crate::camp_capture::halve(&img);
            let mut frame = gif::Frame::from_rgba_speed(gw, gh, &mut px, 10);
            frame.delay = 9;
            enc.write_frame(&frame)?;
        }
    }
    drop(enc);
    let img = step(&mut d, &mut r);
    crate::save_png(&out.join("navmesh-tunnel.png"), &img)?;
    d.orbit.target = BLAST_AT + Vec3::Y;
    d.orbit.yaw = 2.2;
    d.orbit.pitch = 0.6;
    d.orbit.distance = 30.0;
    let mut img = step(&mut d, &mut r);
    while tick(&d) < BLAST_TICK + 110 {
        img = step(&mut d, &mut r);
    }
    crate::save_png(&out.join("navmesh-crater.png"), &img)?;
    swarm(out, &mut r)?;
    println!("wrote the navmesh media to {}", out.display());
    Ok(())
}

/// The swarm on the Mission 2 map, with `nav.navmesh` on.
fn swarm(out: &Path, r: &mut Renderer) -> Result<()> {
    use fate_game::ai::{HollowFile, HollowNoise, spawn_group};
    use fate_game::{physics::Physics, vehicle::Vehicles};
    use fate_sim::PhysicsWorld;
    let mut d = Demo::new(r, "m2.running_water", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let mut step = |d: &mut Demo| {
        let f = d.frame(r, fate_core::DT_F64, "");
        r.capture(f)
    };
    // The intro cutscene starts on the first ticks and owns the camera until it
    // ends.
    for _ in 0..60 {
        let _ = step(&mut d);
    }
    while d
        .app
        .world
        .resource::<fate_game::mission::MissionRun>()
        .cutscene
        .is_some()
    {
        let _ = step(&mut d);
    }
    let at = {
        let w = &d.app.world;
        let v = &w.resource::<Vehicles>().0[0];
        w.resource::<Physics>()
            .world
            .body_state(v.assembly.root)
            .pos
    };
    let kind = {
        let mut f = d.app.world.resource_mut::<HollowFile>();
        f.nav.navmesh = true;
        f.senses.gunfire_m = 1e3;
        f.senses.lose_target_s = 1e3;
        f.kind_index("hollow.skitter").context("no Skitter")?
    };
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = at;
    d.orbit.yaw = 0.7;
    d.orbit.pitch = 0.62;
    d.orbit.distance = 46.0;
    // Pits in their way.
    {
        let o = *d.app.world.resource::<fate_core::WorldOrigin>();
        let mut t = d.app.world.resource_mut::<fate_game::terrain::Terrain>();
        for (x, z) in [
            (16.0, 8.0),
            (9.0, 17.0),
            (-13.0, 12.0),
            (-4.0, -19.0),
            (13.0, -12.0),
        ] {
            for k in -2..=2 {
                let p = at + Vec3::new(x - z * 0.1 * k as f32, -0.8, z + x * 0.1 * k as f32);
                let (op, m) = (fate_world::EditOp::Remove, fate_world::Material::Air);
                t.pending
                    .push(fate_world::Edit::sphere(o.to_world(p), 2.4, op, m));
            }
        }
    }
    // The first tiles and the models stream in.
    for _ in 0..60 {
        let _ = step(&mut d);
    }
    for (k, a) in [0.4f32, 2.3, 4.4].into_iter().enumerate() {
        let c = at + Vec3::new(a.cos(), 0.0, a.sin()) * 48.0;
        spawn_group(&mut d.app.world, kind, 20, c, 7.0, k as u64);
    }
    for _ in 0..90 {
        let _ = step(&mut d);
    }
    d.app.world.resource_mut::<HollowNoise>().0.push(at);
    let file = std::fs::File::create(out.join("navmesh-swarm.gif"))?;
    let (gw, gh) = ((W / 2) as u16, (H / 2) as u16);
    let mut enc = gif::Encoder::new(std::io::BufWriter::new(file), gw, gh, &[])?;
    enc.set_repeat(gif::Repeat::Infinite)?;
    for t in 0..480 {
        let img = step(&mut d);
        if t == 240 {
            crate::save_png(&out.join("navmesh-swarm.png"), &img)?;
        }
        if t >= 80 && t % 6 == 0 {
            let mut px = crate::camp_capture::halve(&img);
            let mut frame = gif::Frame::from_rgba_speed(gw, gh, &mut px, 10);
            frame.delay = 10;
            enc.write_frame(&frame)?;
        }
    }
    Ok(())
}
