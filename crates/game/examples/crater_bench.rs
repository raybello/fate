//! FATE-133: the worst case for explosion craters, a big crater next to
//! vehicles, against the step-time budgets.
//!
//! Eight art pickups stand in a ring of radius 9 m on flat layered ground.
//! After 120 settling ticks a crater is blasted in the middle of the ring:
//! none, a 6 m crater, and the largest the data allows (12 m). Each run then
//! steps 360 more ticks. The table reports the step time (p50, p99, max)
//! after the blast, the clumps alive at the peak, and the vehicles still
//! upright. The fleet30 budget (`[sim] bench_fleet30_p99_ms`, 8 ms, scaled to
//! the reference runner) and the 16.7 ms frame are the references.
//!
//! `cargo run --release -p fate-game --example crater_bench [--json out.json]`

use std::time::Instant;

use fate_core::{App, CurrentInputs, Vec3};
use fate_game::scenarios::PICKUP;
use fate_game::terrain::{self, Terrain};
use fate_game::vehicle::{self, Vehicles};
use fate_game::{content, physics};
use fate_sim::Isometry;
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, WorldData};

const GROUND: f32 = 4.0;
const SETTLE: u32 = 120;
const AFTER: u32 = 360;

fn scene() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    let world = WorldData::new(
        1,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Grass,
            top_depth: 0.35,
            below: Material::Dirt,
        }),
    );
    let mut tr = Terrain::new(world);
    tr.residency.config.rings = [64.0, 64.0, 64.0];
    terrain::install(&mut app, tr);
    vehicle::install(&mut app);
    let lib = content::library().expect("parts");
    let def = content::vehicle(PICKUP).expect("pickup");
    for i in 0..8 {
        let a = std::f32::consts::TAU * i as f32 / 8.0;
        let pos = Vec3::new(9.0 * libm::cosf(a), GROUND + 0.05, 9.0 * libm::sinf(a));
        vehicle::spawn_vehicle(&mut app, &def, &lib, Isometry::from_pos(pos)).expect("spawn");
    }
    let bodies: Vec<(fate_sim::BodyHandle, Vec<fate_sim::BodyHandle>)> = app
        .world
        .resource::<Vehicles>()
        .0
        .iter()
        .map(|v| {
            (
                v.assembly.root,
                v.assembly.wheels.iter().map(|w| w.body).collect(),
            )
        })
        .collect();
    {
        let mut t = app.world.resource_mut::<Terrain>();
        for (frame, wheels) in bodies {
            t.focus.push((frame, false));
            t.focus.extend(wheels.into_iter().map(|w| (w, true)));
        }
    }
    terrain::prime(&mut app);
    app.world.init_resource::<CurrentInputs>();
    app
}

fn percentile(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() as f64 * p) as usize).min(s.len() - 1)]
}

fn main() {
    let json = std::env::args().skip_while(|a| a != "--json").nth(1);
    let k = fate_world::tuning::EditTuning::builtin()
        .craters
        .radius_per_cbrt_kj;
    println!(
        "| Blast | Crater r (m) | Step p50 ms | Step p99 ms | Step max ms | Clumps alive (peak) | Clumps spawned |"
    );
    println!("| --- | --- | --- | --- | --- | --- | --- |");
    let mut rows = Vec::new();
    for (name, r) in [
        ("none", 0.0f32),
        ("6 m crater", 6.0),
        ("12 m crater (the largest)", 12.0),
    ] {
        let mut app = scene();
        app.step_ticks(SETTLE);
        let mut crater_r = 0.0;
        if r > 0.0 {
            let c = terrain::blast(&mut app.world, Vec3::new(0.0, GROUND, 0.0), (r / k).powi(3))
                .expect("terrain");
            crater_r = c.radius;
            if std::env::args().any(|a| a == "--profile") {
                // Time the parts of the blast tick on a fresh copy of the ground.
                let mut w = WorldData::new(
                    1,
                    Box::new(LayeredFlatSource {
                        height: GROUND,
                        top: Material::Grass,
                        top_depth: 0.35,
                        below: Material::Dirt,
                    }),
                );
                for z in -3..3 {
                    for x in -3..3 {
                        for y in -2..2 {
                            w.load(fate_world::ChunkCoord::new(x, y, z));
                        }
                    }
                }
                let t0 = Instant::now();
                let vols: Vec<_> = c.edits.iter().map(|e| w.removed_volumes(e)).collect();
                let t1 = Instant::now();
                let mut dirty = 0;
                for e in &c.edits {
                    dirty += w.apply(e).len();
                }
                let t2 = Instant::now();
                eprintln!(
                    "{name}: removed_volumes {:.2} ms, apply {:.2} ms ({dirty} chunk events, {} edits), vols {}",
                    (t1 - t0).as_secs_f64() * 1e3,
                    (t2 - t1).as_secs_f64() * 1e3,
                    c.edits.len(),
                    vols.len()
                );
            }
        }
        let mut ms = Vec::new();
        let mut peak = 0usize;
        for _ in 0..AFTER {
            let t0 = Instant::now();
            app.step_ticks(1);
            ms.push(t0.elapsed().as_secs_f64() * 1e3);
            peak = peak.max(app.world.resource::<Terrain>().clumps.len());
        }
        let spawned = app.world.resource::<Terrain>().stats.clumps_spawned;
        let (p50, p99, max) = (
            percentile(&ms, 0.5),
            percentile(&ms, 0.99),
            percentile(&ms, 1.0),
        );
        println!(
            "| {name} | {crater_r:.1} | {p50:.2} | {p99:.2} | {max:.2} | {peak} | {spawned} |"
        );
        rows.push(format!(
            "{{\"blast\":\"{name}\",\"r\":{crater_r:.2},\"p50\":{p50:.3},\"p99\":{p99:.3},\"max\":{max:.3},\"clumps_peak\":{peak},\"clumps_spawned\":{spawned}}}"
        ));
    }
    if let Some(p) = json {
        std::fs::write(p, format!("[{}]", rows.join(","))).expect("write");
    }
}
