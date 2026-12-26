//! FATE-29 numbers: collider rebuild times and the step-time cost of digging.
//!
//! ```text
//! cargo run --release -p fate-game --example dig_bench -- [--out dig.json] [--realtime]
//! ```
//!
//! Runs `test.dig.drive` twice: once as scripted (digging continuously) and
//! once with every edit suppressed (the same drive, no digging). Reports the
//! collider work per tick on the main thread, the time spent waiting for
//! build jobs (only nonzero because this steps faster than real time), the
//! p99 step time of both runs and the spike, the difference.
//!
//! `--realtime` adds a third run paced like the game: each tick sleeps until
//! 16.7 ms have passed since it started. It reports the largest job wait in
//! that run (`collider_wait_realtime_ms_max`), which should stay near 0: at
//! real time, the meshes and BVHs started on one tick are built long before
//! the next. `fate-tools perf-check --dig-json` checks `collider_ms_max`,
//! `dig_spike_p99_ms` and the real-time wait against `[world]` in
//! `perf-budgets.toml`.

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
    run_paced(dig, false)
}

fn run_paced(dig: bool, realtime: bool) -> (Vec<f64>, App) {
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
        if realtime {
            let tick = std::time::Duration::from_secs_f64(fate_core::DT_F64);
            if let Some(rest) = tick.checked_sub(t0.elapsed()) {
                std::thread::sleep(rest);
            }
        }
    }
    (step, app)
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let realtime = std::env::args().any(|a| a == "--realtime");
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
    // The real-time run: the game's pacing, where job waits should vanish.
    let realtime_field = if realtime {
        let (_, rt) = run_paced(true, true);
        let rh = &rt.world.resource::<Terrain>().colliders.history;
        let wait = rh.iter().map(|x| f64::from(x.wait_ms)).fold(0.0, f64::max);
        let mut waits: Vec<f64> = rh
            .iter()
            .filter(|x| x.rebuilds > 0)
            .map(|x| f64::from(x.wait_ms))
            .collect();
        waits.sort_by(f64::total_cmp);
        let p99 = waits
            .get(waits.len().saturating_sub(1) * 99 / 100)
            .copied()
            .unwrap_or(0.0);
        format!(
            "\"collider_wait_realtime_ms_max\": {wait:.4}, \"collider_wait_realtime_ms_p99\": {p99:.4}, "
        )
    } else {
        String::new()
    };
    let json = format!(
        "{{\"ticks\": {}, \"rebuilds\": {}, \"rebuild_ticks\": {}, \"collider_ms_p50\": {:.4}, \"collider_ms_p95\": {:.4}, \"collider_ms_max\": {:.4}, \"collider_wait_ms_max\": {:.4}, {}\"step_p50_base_ms\": {:.4}, \"step_p99_base_ms\": {:.4}, \"step_p50_dig_ms\": {:.4}, \"step_p99_dig_ms\": {:.4}, \"dig_spike_p99_ms\": {:.4}, \"edits\": {}, \"clumps\": {}, \"platform\": \"{}-{}\", \"per_tick\": [{}]}}",
        h.len(),
        h.iter().map(|x| x.rebuilds).sum::<u32>(),
        rebuild_ms.len(),
        pct(&rebuild_ms, 0.5),
        pct(&rebuild_ms, 0.95),
        rebuild_ms.iter().copied().fold(0.0, f64::max),
        h.iter().map(|x| f64::from(x.wait_ms)).fold(0.0, f64::max),
        realtime_field,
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
