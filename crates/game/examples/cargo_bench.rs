//! Cargo step-time overhead (FATE-32, spec 06b §11): `test.cargo.offroad`
//! with its 10 crates against the same drive with an empty bed, median of
//! five runs of the p50 step time while cruising.
//!
//! ```text
//! cargo run --release -p fate-game --example cargo_bench -- [--out cargo.json]
//! ```

use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::cargo::CargoQueue;
use fate_game::scenarios::{CargoTest, CargoTestKind, Scenario};

/// p50 step time from 10 s (cruising) to 50 s, ms.
fn run(empty: bool) -> f64 {
    let mut s = CargoTest(CargoTestKind::Offroad);
    let mut app = App::new();
    s.build(&mut app, 1);
    if empty {
        app.world.resource_mut::<CargoQueue>().0.clear();
    }
    let mut ms = Vec::with_capacity(2400);
    for t in 0..3000 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        let t0 = Instant::now();
        app.step_ticks(1);
        if t >= 600 {
            ms.push(t0.elapsed().as_secs_f64() * 1e3);
        }
    }
    ms.sort_by(f64::total_cmp);
    ms[ms.len() / 2]
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let (mut empty, mut loaded) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        empty.push(run(true));
        loaded.push(run(false));
    }
    empty.sort_by(f64::total_cmp);
    loaded.sort_by(f64::total_cmp);
    let (e, l) = (empty[2], loaded[2]);
    let pct = (l / e - 1.0) * 100.0;
    let json = format!(
        "{{\"cargo_overhead_pct\": {pct:.2}, \"empty_p50_ms\": {e:.4}, \"loaded_p50_ms\": {l:.4}, \"platform\": \"{}-{}\"}}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
