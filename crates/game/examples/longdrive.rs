//! Precision report for `test.longdrive` (FATE-19): runs the 20 km drive with and
//! without the floating origin and times origin shifts.
//!
//! `cargo run -p fate-game --release --example longdrive -- [--ticks N] [--out report.json]`
#![allow(missing_docs)]

use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::origin::LastShift;
use fate_game::physics;
use fate_game::scenarios::{LongDrive, LongDriveProbe, Scenario};
use fate_sim::PhysicsWorld;

fn run(floating: bool, ticks: u32) -> (LongDriveProbe, Vec<u64>, u32, f64) {
    let mut app = App::new();
    let mut s = LongDrive {
        floating_origin: floating,
    };
    s.build(&mut app, 1);
    let mut probe = LongDriveProbe::default();
    let mut hashes = Vec::new();
    let t0 = Instant::now();
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        probe.sample(&app, 20_000.0);
        if (t + 1) % 600 == 0 {
            hashes.push(physics::state_hash(&app));
        }
    }
    let shifts = app.world.get_resource::<LastShift>().map_or(0, |l| l.count);
    (probe, hashes, shifts, t0.elapsed().as_secs_f64())
}

fn main() {
    let mut ticks = LongDrive::default().default_ticks();
    let mut out = None;
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        match k.as_str() {
            "--ticks" => ticks = it.next().expect("ticks").parse().expect("ticks"),
            "--out" => out = it.next(),
            _ => panic!("unknown argument {k}"),
        }
    }
    let (fo, h1, shifts, wall) = run(true, ticks);
    let (_, h2, _, _) = run(true, ticks);
    let (nofo, _, _, wall_nofo) = run(false, ticks);
    eprintln!(
        "floating origin: shifts {shifts}, wall {wall:.1} s, deterministic {}",
        h1 == h2
    );

    // Shift cost: the bench scene has 1,051 bodies (1,024 terrain chunks on one body).
    let mut w = fate_sim::RapierWorld::new();
    let _ = fate_sim::bench::vehicles30(&mut w, &fate_sim::bench::SceneParams::default());
    let mut times = Vec::new();
    for i in 0..101 {
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        let t = Instant::now();
        w.shift_origin(glam::Vec3::new(0.0, 0.0, sign * 1024.0));
        times.push(t.elapsed().as_secs_f64() * 1e3);
    }
    times.sort_by(f64::total_cmp);
    let (med, max) = (times[50], times[100]);
    // The first step after a shift pays for the broad phase to refit every moved
    // collider. Compare it with ordinary steps.
    let cfg = fate_sim::StepConfig::default();
    let mut ev = Vec::new();
    let mut step = |w: &mut fate_sim::RapierWorld| {
        let t = Instant::now();
        w.step(&cfg, &mut ev);
        t.elapsed().as_secs_f64() * 1e3
    };
    for _ in 0..30 {
        step(&mut w);
    }
    let mut normal = Vec::new();
    let mut after = Vec::new();
    for i in 0..20 {
        for _ in 0..5 {
            normal.push(step(&mut w));
        }
        let sign = if i % 2 == 0 { 1.0 } else { -1.0 };
        w.shift_origin(glam::Vec3::new(0.0, 0.0, sign * 1024.0));
        after.push(step(&mut w));
    }
    normal.sort_by(f64::total_cmp);
    after.sort_by(f64::total_cmp);
    let (step_med, after_med, after_max) = (
        normal[normal.len() / 2],
        after[after.len() / 2],
        after[after.len() - 1],
    );
    eprintln!(
        "bench step median {step_med:.3} ms; first step after a shift median {after_med:.3} ms, max {after_max:.3} ms"
    );
    // And the cost of the first step after a shift (broad-phase refit).
    eprintln!("shift_origin, 1,051 bodies: median {med:.4} ms, max {max:.4} ms");
    if let Some(path) = out {
        let j = format!(
            "{{\"ticks\":{ticks},\"floating\":{{\"distance_m\":{:.1},\"shifts\":{shifts},\"max_local_m\":{:.1},\"max_wheel_jitter_mm\":{:.4},\"rms_wheel_jitter_mm\":{:.4},\"max_wheel_jitter_last_km_mm\":{:.4},\"max_joint_error_mm\":{:.3},\"max_joint_error_last_km_mm\":{:.3},\"max_joint_error_first_km_mm\":{:.3},\"max_lateral_m\":{:.2},\"cruise_ticks\":{},\"deterministic\":{},\"wall_s\":{wall:.2}}},\"fixed_origin\":{{\"distance_m\":{:.1},\"max_local_m\":{:.1},\"max_wheel_jitter_mm\":{:.4},\"rms_wheel_jitter_mm\":{:.4},\"max_wheel_jitter_last_km_mm\":{:.4},\"max_joint_error_mm\":{:.3},\"max_joint_error_last_km_mm\":{:.3},\"max_joint_error_first_km_mm\":{:.3},\"max_lateral_m\":{:.2},\"wall_s\":{wall_nofo:.2}}},\"shift_ms\":{{\"bodies\":1051,\"median\":{med:.4},\"max\":{max:.4},\"bench_step_median\":{step_med:.3},\"step_after_shift_median\":{after_med:.3},\"step_after_shift_max\":{after_max:.3}}}}}\n",
            fo.distance_m,
            fo.max_local_distance_m,
            fo.max_wheel_jitter_m * 1e3,
            fo.rms_wheel_jitter_m * 1e3,
            fo.max_wheel_jitter_last_km_m * 1e3,
            fo.max_joint_error_m * 1e3,
            fo.max_joint_error_last_km_m * 1e3,
            fo.max_joint_error_first_km_m * 1e3,
            fo.max_lateral_m,
            fo.cruise_ticks,
            h1 == h2,
            nofo.distance_m,
            nofo.max_local_distance_m,
            nofo.max_wheel_jitter_m * 1e3,
            nofo.rms_wheel_jitter_m * 1e3,
            nofo.max_wheel_jitter_last_km_m * 1e3,
            nofo.max_joint_error_m * 1e3,
            nofo.max_joint_error_last_km_m * 1e3,
            nofo.max_joint_error_first_km_m * 1e3,
            nofo.max_lateral_m,
        );
        std::fs::write(path, j).expect("write report");
    }
}
