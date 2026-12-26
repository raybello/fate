//! FATE-19: bench.vehicles30 on rapier3d (f32) and rapier3d-f64, at the origin and
//! with the whole scene moved 20 km out, in separate processes for memory.
//!
//! `cargo run --release --manifest-path crates/bench-f64/Cargo.toml --example compare -- <f32|f64> <offset_km>`
//! prints one JSON line.

use std::time::Instant;

use fate_bench_f64::RapierF64World;
use fate_sim::bench::{self, SceneParams, Stability};
use fate_sim::{PhysicsWorld, RapierWorld, StepConfig};

fn rss_mb() -> f64 {
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .expect("ps");
    String::from_utf8_lossy(&out.stdout)
        .trim()
        .parse::<f64>()
        .unwrap_or(0.0)
        / 1024.0
}

fn run<W: PhysicsWorld>(mut w: W, offset_km: f32, label: &str) {
    let mut scene = bench::vehicles30(&mut w, &SceneParams::default());
    // Move the world so the scene sits `offset_km` out along −Z (whole chunks).
    if offset_km != 0.0 {
        let chunks = (offset_km * 1000.0 / 16.0).round();
        w.shift_origin(glam::Vec3::new(0.0, 0.0, chunks * 16.0));
    }
    let cfg = StepConfig::default();
    let mut ev = Vec::new();
    let mut st = Stability::default();
    let mut ms = Vec::with_capacity(3600);
    let mut peak = rss_mb();
    for t in 0..3600u32 {
        scene.drive(&mut w, t);
        ev.clear();
        let t0 = Instant::now();
        w.step(&cfg, &mut ev);
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        scene.probe(&w, &mut st);
        if t % 600 == 599 {
            peak = peak.max(rss_mb());
        }
    }
    ms.sort_by(f64::total_cmp);
    let p = |q: f64| ms[((ms.len() - 1) as f64 * q).round() as usize];
    println!(
        "{{\"engine\":\"{label}\",\"offset_km\":{offset_km},\"p50\":{:.3},\"p95\":{:.3},\"p99\":{:.3},\"rss_mb\":{peak:.1},\"nan\":{},\"overspeed\":{},\"max_drift_mm\":{:.2},\"drift_violations\":{},\"tunnelling\":{},\"max_speed\":{:.2}}}",
        p(0.5),
        p(0.95),
        p(0.99),
        st.nan_bodies,
        st.overspeed_bodies,
        st.max_joint_drift_m * 1000.0,
        st.joint_drift_violations,
        st.wheel_tunnelling,
        st.max_speed_ms
    );
}

fn main() {
    let mut args = std::env::args().skip(1);
    let engine = args.next().unwrap_or_else(|| "f32".into());
    let offset: f32 = args.next().map_or(0.0, |s| s.parse().expect("offset km"));
    match engine.as_str() {
        "f32" => run(RapierWorld::new(), offset, "rapier3d f32"),
        "f64" => run(RapierF64World::new(), offset, "rapier3d-f64"),
        e => panic!("unknown engine {e}"),
    }
}
