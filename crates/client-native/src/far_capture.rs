//! `--far-capture <dir>` (FATE-128): Mission 2 with and without the ground
//! past LOD 0 (`far_terrain` in `data/graphics.ron`), headless at 1280 × 720.
//! Writes `far-<view>-off.png` and `far-<view>-on.png` for each view, and
//! `far.json`: GPU and frame-build time, draws and triangles each way.
//!
//! The two ways alternate every frame, so load on a shared machine falls on
//! both alike; the numbers are medians.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::Vec3;
use fate_game::{mission::MissionRun, physics::Physics, terrain::Terrain, vehicle::Vehicles};
use fate_render::{RenderConfig, Renderer};
use fate_sim::PhysicsWorld;

use crate::demo::{CameraMode, Demo};

/// (name, yaw, pitch, distance) of an orbit round the pickup: a driver's view
/// of the horizon, and one from a height.
const VIEWS: [(&str, f32, f32, f32); 2] = [("ground", 0.7, 0.06, 14.0), ("high", 0.7, 0.32, 150.0)];

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// Captures every view, timing `frames` frames each way.
pub fn run(out: &Path, frames: u32) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(1280, 720);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "m2.running_water", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    // The intro cutscene starts on the first ticks and owns the camera until
    // it ends; the far chunks load and mesh meanwhile.
    for _ in 0..60 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    while d.app.world.resource::<MissionRun>().cutscene.is_some() {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    let at = {
        let w = &d.app.world;
        let v = &w.resource::<Vehicles>().0[0];
        let p = w.resource::<Physics>();
        p.world.body_state(v.assembly.root).pos
    };
    d.focus = None;
    d.mode = CameraMode::Orbit;
    d.orbit.target = at + Vec3::Y * 1.5;
    for _ in 0..240 {
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    let mut rows = Vec::new();
    for (name, yaw, pitch, distance) in VIEWS {
        d.orbit.yaw = yaw;
        d.orbit.pitch = pitch;
        d.orbit.distance = distance;
        // [off, on]: GPU ms, frame-build ms, draws, triangles.
        let mut got: [[Vec<f64>; 4]; 2] = Default::default();
        for k in 0..6 + 2 * frames.max(1) {
            let on = k % 2 == 1;
            d.game_terrain.as_mut().context("no terrain")?.far = on;
            let t0 = std::time::Instant::now();
            let f = d.frame(&mut r, fate_core::DT_F64, "");
            let cpu = t0.elapsed().as_secs_f64() * 1e3;
            let img = r.capture(f);
            // The first frames let the shadows follow the camera.
            if k == 4 || k == 5 {
                let way = if on { "on" } else { "off" };
                crate::save_png(&out.join(format!("far-{name}-{way}.png")), &img)?;
            }
            if k < 6 {
                continue;
            }
            let st = r.stats();
            let row = [
                f64::from(st.gpu_total_ms().unwrap_or(0.0)),
                cpu,
                f64::from(st.draw_calls),
                st.triangles as f64,
            ];
            for (v, x) in got[usize::from(on)].iter_mut().zip(row) {
                v.push(x);
            }
        }
        let [off, on] = got.map(|w| w.map(|mut v| median(&mut v)));
        let way = |w: [f64; 4]| {
            format!(
                "{{\"gpu_ms\": {:.3}, \"frame_build_ms\": {:.3}, \"draws\": {}, \"triangles\": {}}}",
                w[0], w[1], w[2], w[3]
            )
        };
        rows.push(format!(
            "  \"{name}\": {{\"off\": {}, \"on\": {}}}",
            way(off),
            way(on)
        ));
    }
    let t = d.app.world.resource::<Terrain>();
    let mut chunks = [0u32; fate_world::voxel::MAX_LOD as usize + 1];
    let mut reach = 0.0f32;
    let o = d.app.world.resource::<fate_core::WorldOrigin>();
    let near = o.to_world(at).chunk;
    for c in t.residency.wanted() {
        chunks[usize::from(c.lod)] += 1;
        let m = (c.min_lod0() - near).as_vec3() * fate_core::CHUNK_SIZE;
        reach = reach.max(Vec3::new(m.x, 0.0, m.z).length());
    }
    rows.push(format!(
        "  \"chunks_by_lod\": {chunks:?},\n  \"farthest_chunk_m\": {reach:.0},\n  \"backend\": \"{}\"",
        r.backend().name()
    ));
    let json = format!("{{\n{}\n}}\n", rows.join(",\n"));
    print!("{json}");
    std::fs::write(out.join("far.json"), json)?;
    Ok(())
}
