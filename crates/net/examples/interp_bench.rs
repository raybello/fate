//! Remote vehicle frame cost (FATE-58, spec 07b §5): interpolating and
//! wobbling 29 remote vehicles, each with two loose parts, per frame.
//!
//! `cargo run --release -p fate-net --example interp_bench -- --out interp.json`
//! The CI perf step checks `interp29_ms` against `[net]` in perf-budgets.toml.

use std::time::Instant;

use fate_net::interp::{InterpConfig, RemoteVehicles};
use fate_net::predict::TICK_US;
use fate_net::{NetConfig, NetId, synth};

fn main() {
    let mut out_path = None;
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        if x == "--out" {
            out_path = a.next();
        }
    }
    let cfg = NetConfig::builtin();
    let icfg = InterpConfig::builtin();
    let mut remote = RemoteVehicles::new(&icfg, cfg.snapshot_every_ticks);
    let (mut times, mut drawn) = (Vec::new(), 0usize);
    for frame in 0..4000u32 {
        let tick = frame;
        let now = (f64::from(tick) * TICK_US) as u64 + 60_000;
        if tick.is_multiple_of(cfg.snapshot_every_ticks) {
            let world = synth::world(30, tick, &cfg);
            remote.on_records(tick, &world, Some(NetId(0)), &cfg);
            remote.on_view(tick, &world, now);
            if tick == 60 {
                for i in 1..30 {
                    remote.set_loose(NetId(i), 3, 0.5);
                    remote.set_loose(NetId(i), 7, 0.3);
                }
            }
        }
        let t0 = Instant::now();
        let mut n = 0;
        remote.update(
            now,
            1.0 / 60.0,
            |_, _| None,
            |_, p| {
                n += 1;
                std::hint::black_box(p);
            },
        );
        if frame >= 120 {
            times.push(t0.elapsed().as_secs_f64() * 1000.0);
            drawn = n;
        }
    }
    times.sort_by(f64::total_cmp);
    let json = serde_json::json!({
        "vehicles": drawn,
        "interp29_ms": times[times.len() / 2],
        "interp29_p99_ms": times[(times.len() - 1) * 99 / 100],
    });
    let text = serde_json::to_string_pretty(&json).unwrap();
    println!("{text}");
    if let Some(p) = out_path {
        std::fs::write(p, text).unwrap();
    }
}
