//! FATE-29 numbers: collider rebuild times and the step-time cost of digging.
//!
//! ```text
//! cargo run --release -p fate-game --example dig_bench -- [--out dig.json]
//! ```
//!
//! Runs `test.dig.drive` twice: once as scripted (digging continuously) and
//! once with every edit suppressed (the same drive, no digging). Reports the
//! collider work per tick on the main thread, the time spent waiting for
//! build jobs (only nonzero because this steps faster than real time), the
//! p99 step time of both runs and the spike, the difference. `fate-tools perf-check --world-json` checks `collider_ms_max`
//! and `dig_spike_p99_ms` against `[world]` in `perf-budgets.toml`.

use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios;
use fate_game::terrain::{EditSource, Terrain};

fn pct(v: &[f64], p: f64) -> f64 {
    let mut s = v.to_vec();
    s.sort_by(f64::total_cmp);
    s[((s.len() - 1) as f64 * p).round() as usize]
}

fn run(dig: bool) -> (Vec<f64>, App) {
    let mut s = scenarios::make("test.dig.drive").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    if !dig {
        app.world.resource_mut::<Terrain>().source = EditSource::Replay;
    }
    let mut step = Vec::new();
    for t in 0..720 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        let t0 = Instant::now();
        app.step_ticks(1);
        step.push(t0.elapsed().as_secs_f64() * 1e3);
    }
    (step, app)
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    // Warm up caches and the job pool once.
    let _ = run(true);
    let (base, _) = run(false);
    let (dig, app) = run(true);
    let t = app.world.resource::<Terrain>();
    let h = &t.colliders.history;
    let rebuild_ms: Vec<f64> = h
        .iter()
        .filter(|x| x.rebuilds > 0)
        .map(|x| f64::from(x.ms))
        .collect();
    let per_tick: Vec<String> = h
        .iter()
        .enumerate()
        .map(|(i, x)| format!("[{i}, {}, {:.4}, {:.4}]", x.rebuilds, x.ms, x.wait_ms))
        .collect();
    let (pb, pd) = (pct(&base, 0.99), pct(&dig, 0.99));
    let json = format!(
        "{{\"ticks\": {}, \"rebuilds\": {}, \"rebuild_ticks\": {}, \"collider_ms_p50\": {:.4}, \"collider_ms_p95\": {:.4}, \"collider_ms_max\": {:.4}, \"collider_wait_ms_max\": {:.4}, \"step_p50_base_ms\": {:.4}, \"step_p99_base_ms\": {:.4}, \"step_p50_dig_ms\": {:.4}, \"step_p99_dig_ms\": {:.4}, \"dig_spike_p99_ms\": {:.4}, \"edits\": {}, \"clumps\": {}, \"platform\": \"{}-{}\", \"per_tick\": [{}]}}",
        h.len(),
        h.iter().map(|x| x.rebuilds).sum::<u32>(),
        rebuild_ms.len(),
        pct(&rebuild_ms, 0.5),
        pct(&rebuild_ms, 0.95),
        rebuild_ms.iter().copied().fold(0.0, f64::max),
        h.iter().map(|x| f64::from(x.wait_ms)).fold(0.0, f64::max),
        pct(&base, 0.5),
        pb,
        pct(&dig, 0.5),
        pd,
        (pd - pb).max(0.0),
        t.stats.edits,
        t.stats.clumps_spawned,
        std::env::consts::OS,
        std::env::consts::ARCH,
        per_tick.join(", ")
    );
    let summary: String = json
        .split(", \"per_tick\"")
        .next()
        .unwrap_or_default()
        .to_string()
        + "}";
    println!("{summary}");
    if let Some(path) = out {
        std::fs::write(path, json + "\n").expect("write --out");
    }
}
