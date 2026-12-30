//! 200 Skitters across the Mission 2 map (FATE-126): they start in a ring 50
//! to 78 m round the pickup on the generated terrain and chase it, first
//! parked, then driving in a circle. Prints what they add to a tick against
//! the same run without them, and how many reached the parked pickup.
//!
//! ```text
//! cargo run --release -p fate-game --example swarm_bench -- [--grid] [--out swarm.json]
//! ```
//!
//! `--grid` walks them on the flow-field grid instead of the navmesh.

use std::time::Instant;

use fate_core::{App, CurrentInputs, InputFrame, Vec3};
use fate_game::ai::{self, Drone, HollowFile, HollowNoise};
use fate_game::physics::Physics;
use fate_game::scenarios;
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

const TICKS: u32 = 720;
/// Ticks not timed: the terrain around the start loads and settles.
const WARM: u32 = 120;
/// Repeats.
const RUNS: usize = 3;

struct Run {
    /// Time of each tick, ms.
    ms: Vec<f64>,
    /// Drones within 12 m of the pickup at the end.
    near: usize,
    /// Drones on the navmesh at the end.
    walking: usize,
}

fn run(n: u32, grid: bool, drive: bool) -> Run {
    let mut app = App::new();
    let mut s = scenarios::make("m2.running_water").expect("registered");
    s.build(&mut app, 1);
    {
        let mut f = app.world.resource_mut::<HollowFile>();
        f.nav.navmesh = !grid;
        // Everyone hears it, nobody gives up and nobody is rammed: the full
        // swarm for the whole run.
        f.senses.gunfire_m = 1e3;
        f.senses.lose_target_s = 1e3;
        f.ram.min_kmh = f32::MAX;
    }
    let pickup = |app: &App| {
        let v = &app.world.resource::<Vehicles>().0[0];
        let p = app.world.resource::<Physics>();
        p.world.body_state(v.assembly.root).pos
    };
    let mut out = Vec::new();
    for t in 0..WARM + TICKS {
        if t == WARM {
            let at = pickup(&app);
            let kind = app
                .world
                .resource::<HollowFile>()
                .kind_index("hollow.skitter")
                .expect("skitter");
            for i in 0..n {
                let a = i as f32 / n.max(1) as f32 * std::f32::consts::TAU;
                let r = 50.0 + (i % 5) as f32 * 7.0;
                let c = at + Vec3::new(libm::cosf(a), 0.0, libm::sinf(a)) * r;
                ai::spawn_group(&mut app.world, kind, 1, c, 0.5, u64::from(i));
            }
            app.world.resource_mut::<HollowNoise>().0.push(at);
        }
        let go = drive && t > WARM;
        app.world.insert_resource(CurrentInputs(vec![InputFrame {
            throttle: if go { 60 } else { 0 },
            steer: if go { InputFrame::axis(0.6) } else { 0 },
            brake: if go { 0 } else { 255 },
            ..Default::default()
        }]));
        let t0 = Instant::now();
        app.step_ticks(1);
        if t > WARM {
            out.push(t0.elapsed().as_secs_f64() * 1e3);
        }
    }
    let at = pickup(&app);
    let near = app
        .world
        .query::<&Drone>()
        .iter(&app.world)
        .filter(|d| (d.pos - at).length() < 12.0)
        .count();
    let walking = app
        .world
        .resource::<ai::HollowWorld>()
        .swarm
        .as_ref()
        .map_or(0, |s| s.crowd.agents().count());
    Run {
        ms: out,
        near,
        walking,
    }
}

fn keep_fastest(best: &mut Vec<f64>, ms: &[f64]) {
    if best.is_empty() {
        best.extend_from_slice(ms);
    }
    for (b, m) in best.iter_mut().zip(ms) {
        *b = b.min(*m);
    }
}

/// Mean and 99th percentile.
fn stats(mut ms: Vec<f64>) -> (f64, f64) {
    let mean = ms.iter().sum::<f64>() / ms.len() as f64;
    ms.sort_by(f64::total_cmp);
    (mean, ms[ms.len() * 99 / 100])
}

fn main() {
    let grid = std::env::args().any(|a| a == "--grid");
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let mut json = String::from("{");
    for (name, drive) in [("parked", false), ("driving", true)] {
        // Every repeat does the same work on the same tick, so each tick's
        // fastest time is the one without the machine's noise.
        let (mut with, mut without) = (Vec::new(), Vec::new());
        let mut last = None;
        for _ in 0..RUNS {
            keep_fastest(&mut without, &run(0, grid, drive).ms);
            let r = run(200, grid, drive);
            keep_fastest(&mut with, &r.ms);
            last = Some(r);
        }
        let (mean, p99) = stats(with.iter().zip(&without).map(|(a, b)| a - b).collect());
        let r = last.expect("runs");
        json += &format!(
            "\"hollow200_{name}_ms\": {mean:.4}, \"hollow200_{name}_tick_p99_ms\": {p99:.4}, \"{name}_near\": {}, \"{name}_on_mesh\": {}, ",
            r.near, r.walking
        );
    }
    json += &format!(
        "\"platform\": \"{}-{}\"}}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
