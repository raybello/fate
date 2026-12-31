//! `--structures-capture <dir>` (FATE-128): placed structures at range,
//! with and without their far versions, headless at 1280 × 720 on the
//! Medium preset. In the world sandbox the camera stands 30 m over the highest
//! ground within 500 m of the start and looks back over the valley; one of
//! each structure with a far version (`far_models` in
//! `data/model_lods.ron`) stands on the ground in front of it, from 150 m
//! to 950 m away. The capture places them; the scene itself has only its
//! tunnel portals, 1.5 km off.
//!
//! Writes `structures-off.png` and `structures-on.png`, and
//! `structures.json`: GPU and frame-build time, draws and triangles each
//! way. The two ways alternate every frame, so load on a shared machine
//! falls on both alike; the numbers are medians.

use std::path::Path;

use anyhow::{Context, Result};
use fate_core::{PrevTransform, Quat, Transform, Vec3, WorldPos};
use fate_game::structure::StructureModel;
use fate_game::{physics::Physics, vehicle::Vehicles};
use fate_render::{RenderConfig, Renderer};
use fate_sim::{Isometry, PhysicsWorld};
use fate_world::worldgen::Generator;

use crate::demo::{CameraMode, Demo};

/// The camera's height above the hilltop, m.
const EYE_M: f32 = 30.0;

/// Highest a hill may stand above the start, m.
const HILL_MAX_M: f32 = 45.0;

fn median(v: &mut [f64]) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// The node each far model draws: the one named after its folder, else
/// the one with the most triangles (the garage's `bay`, the shelf's
/// `shelf`).
fn root_node(name: &str, path: &str) -> Result<String> {
    let bytes = std::fs::read(path).with_context(|| format!("read {path}"))?;
    let m = fate_render::GlbModel::parse(&bytes).map_err(anyhow::Error::msg)?;
    if m.nodes.contains_key(name) {
        return Ok(name.to_string());
    }
    m.nodes
        .iter()
        .max_by_key(|(_, n)| {
            n.primitives
                .iter()
                .map(|p| p.0.triangle_count())
                .sum::<usize>()
        })
        .map(|(k, _)| k.clone())
        .with_context(|| format!("{path}: no nodes"))
}

/// The world seed `world.sandbox` plays at runner seed 1
/// (`data/world_sandbox.ron`).
fn sandbox_seed() -> Result<u64> {
    let src = std::fs::read_to_string("data/world_sandbox.ron")?;
    src.lines()
        .find_map(|l| l.trim().strip_prefix("seed:"))
        .and_then(|v| v.trim().trim_end_matches(',').parse().ok())
        .context("data/world_sandbox.ron: no seed")
}

/// Captures both ways, timing `frames` frames each.
pub fn run(out: &Path, frames: u32) -> Result<()> {
    std::fs::create_dir_all(out).with_context(|| format!("create {}", out.display()))?;
    let mut cfg = RenderConfig::new(1280, 720);
    cfg.vsync = false;
    let mut r = pollster::block_on(Renderer::headless(cfg))?;
    let mut d = Demo::new(&mut r, "world.sandbox", 1).map_err(anyhow::Error::msg)?;
    d.show_overlay = false;
    let g = Generator::open_world(sandbox_seed()?);
    let wo = *d.app.world.resource::<fate_core::WorldOrigin>();
    let start = {
        let w = &d.app.world;
        let v = &w.resource::<Vehicles>().0[0];
        let p = wo.to_world(
            w.resource::<Physics>()
                .world
                .body_state(v.assembly.root)
                .pos,
        );
        p.chunk.as_vec3() * fate_core::CHUNK_SIZE + p.local
    };
    let ground = |x: f32, z: f32| g.column(x, z).height;
    // The highest ground within 500 m of the start that is a hill, not a
    // mesa: at most `HILL_MAX_M` above the start.
    let mut hill = start;
    for i in -20..=20 {
        for j in -20..=20 {
            let (x, z) = (start.x + i as f32 * 25.0, start.z + j as f32 * 25.0);
            if Vec3::new(x - start.x, 0.0, z - start.z).length() > 500.0 {
                continue;
            }
            let h = ground(x, z);
            if h > hill.y && h < start.y + HILL_MAX_M {
                hill = Vec3::new(x, h, z);
            }
        }
    }
    let toward = Vec3::new(start.x - hill.x, 0.0, start.z - hill.z).normalize_or(Vec3::NEG_Z);
    let side = Vec3::new(-toward.z, 0.0, toward.x);
    // One of each far structure, facing the hill, on the ground.
    let lods = fate_core::lods::ModelLods::builtin();
    let n = lods.far_models.len().max(2);
    let mut placed = Vec::new();
    let mut sites = Vec::new();
    for (k, name) in lods.far_models.iter().enumerate() {
        let path = format!("assets/props/{name}/{name}.glb");
        let node = root_node(name, &path)?;
        let along = 150.0 + 800.0 * k as f32 / (n - 1) as f32;
        let across = if k % 2 == 0 { 1.0 } else { -1.0 } * (25.0 + 0.06 * along);
        let p = hill + toward * along + side * across;
        let at = Vec3::new(p.x, ground(p.x, p.z), p.z);
        let yaw = (hill.x - at.x).atan2(hill.z - at.z);
        let t = Transform {
            pos: at,
            rot: Quat::from_rotation_y(yaw),
        };
        let e = d
            .app
            .world
            .spawn((
                t,
                PrevTransform(t),
                StructureModel {
                    model: path,
                    node,
                    local: Isometry::IDENTITY,
                },
            ))
            .id();
        sites.push((e, at, t.rot));
        placed.push((name.clone(), along));
    }
    // The camera on the hill, looking down the valley past the middle of
    // the row.
    let look = hill + toward * 450.0;
    let look = Vec3::new(look.x, ground(look.x, look.z), look.z);
    let eye = hill + Vec3::Y * EYE_M;
    d.focus = None;
    d.mode = CameraMode::Orbit;
    let back = eye - look;
    let flat = Vec3::new(back.x, 0.0, back.z);
    d.orbit.yaw = flat.x.atan2(flat.z);
    d.orbit.pitch = back.y.atan2(flat.length());
    d.orbit.distance = back.length();
    // The pickup drives on and the floating origin follows it: every frame
    // the structures and the camera are placed again from world metres.
    let anchor = |d: &mut Demo| {
        let wo = *d.app.world.resource::<fate_core::WorldOrigin>();
        let local = |p: Vec3| wo.to_local(WorldPos::new(Default::default(), p));
        d.orbit.target = local(look);
        for (e, at, rot) in &sites {
            let t = Transform {
                pos: local(*at),
                rot: *rot,
            };
            d.app.world.entity_mut(*e).insert((t, PrevTransform(t)));
        }
    };
    // Models load (on the job pool) and the far chunks mesh.
    for _ in 0..600 {
        anchor(&mut d);
        let _ = d.frame(&mut r, fate_core::DT_F64, "");
    }
    // [off, on]: GPU ms, frame-build ms, draws, triangles.
    let mut got: [[Vec<f64>; 4]; 2] = Default::default();
    for k in 0..6 + 2 * frames.max(1) {
        let on = k % 2 == 1;
        r.set_far_structures(on);
        anchor(&mut d);
        let t0 = std::time::Instant::now();
        let f = d.frame(&mut r, fate_core::DT_F64, "");
        let cpu = t0.elapsed().as_secs_f64() * 1e3;
        let img = r.capture(f);
        if k == 4 || k == 5 {
            let way = if on { "on" } else { "off" };
            crate::save_png(&out.join(format!("structures-{way}.png")), &img)?;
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
    r.set_far_structures(true);
    let [off, on] = got.map(|w| w.map(|mut v| median(&mut v)));
    let way = |w: [f64; 4]| {
        format!(
            "{{\"gpu_ms\": {:.3}, \"frame_build_ms\": {:.3}, \"draws\": {}, \"triangles\": {}}}",
            w[0], w[1], w[2], w[3]
        )
    };
    let rows: Vec<String> = placed
        .iter()
        .map(|(n, a)| format!("[\"{n}\", {a:.0}]"))
        .collect();
    let json = format!(
        "{{\n  \"off\": {},\n  \"on\": {},\n  \"hill_m\": {:.1},\n  \"placed_m\": [{}],\n  \"backend\": \"{}\"\n}}\n",
        way(off),
        way(on),
        hill.y,
        rows.join(", "),
        r.backend().name()
    );
    print!("{json}");
    std::fs::write(out.join("structures.json"), json)?;
    Ok(())
}
