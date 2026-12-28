//! The ability systems' budget (FATE-51, 07a §12: 0.1 ms or less per tick
//! for 30 players): `bench.abilities30` with the systems out of the tick,
//! run and timed alone each tick (casting, the EMP, the dash, Storm Host's
//! strikes among 24 drones, the meters). The p99 over 600 ticks, median of
//! five runs.
//!
//! ```text
//! cargo run --release -p fate-game --example ability_bench -- [--out abilities.json]
//! ```

use std::time::Instant;

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs};
use fate_game::ability_systems::{AbilityLog, cast_abilities, charge_meters};
use fate_game::scenarios::{bench_inputs, build_bench};

/// p99 of the ability systems' time per tick, ms.
fn run() -> f64 {
    let mut app = App::new();
    build_bench(&mut app, 1, false);
    let mut abilities = Schedule::default();
    abilities.add_systems((cast_abilities, charge_meters).chain());
    let mut ms = Vec::with_capacity(600);
    for t in 0..600 {
        app.world.insert_resource(CurrentInputs(bench_inputs(t)));
        let t0 = Instant::now();
        abilities.run(&mut app.world);
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        app.step_ticks(1);
    }
    let log = app.world.resource::<AbilityLog>();
    // Every player cast; Storm Host struck all run long.
    assert!(log.casts.len() >= 30 * 3, "casts {}", log.casts.len());
    assert!(
        log.strikes.len() >= 30 * 15,
        "strikes {}",
        log.strikes.len()
    );
    ms.sort_by(f64::total_cmp);
    ms[ms.len() * 99 / 100]
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let mut runs: Vec<f64> = (0..5).map(|_| run()).collect();
    runs.sort_by(f64::total_cmp);
    let p99 = runs[2];
    let json = format!(
        "{{\"abilities30_p99_ms\": {p99:.4}, \"runs\": [{}], \"platform\": \"{}-{}\"}}",
        runs.iter()
            .map(|r| format!("{r:.4}"))
            .collect::<Vec<_>>()
            .join(", "),
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
