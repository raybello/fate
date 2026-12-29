//! Headless runner for scenario `bench.vehicles30` (FATE-13).
//!
//! Stand-in for `fate-sim-run --scenario bench.vehicles30 --report json` until
//! FATE-16 lands; the scene code lives in `fate_sim::bench` and moves over as is.
//!
//! ```text
//! cargo run -p fate-sim --release --example vehicles30 -- \
//!     [--ticks 3600] [--seed 1] [--substeps 4] [--solver-iters 1] [--internal-substeps]
//!     [--multibody] [--hub-inertia 4] [--hash-every 60] [--out report.json] [--label name]
//!     [--check golden.hashes] [--write-hashes out.hashes] [--engine rapier|jolt]
//!     [--jolt-velocity-steps 10] [--jolt-position-steps 2]
//! ```
//!
//! Hash files hold one `tick hex64` line per 60 ticks (spec 06a §6). `--check`
//! exits with status 1 and prints the first diverging tick on a mismatch.
//!
//! ```text
//! ```
//!
//! Runs on one thread (rapier's `parallel` feature is off). Prints a text summary
//! to stderr and writes the JSON report to `--out` (or stdout).

use std::fmt::Write as _;
use std::time::Instant;

use fate_sim::bench::{self, SceneParams, Stability};
use fate_sim::*;

struct Args {
    ticks: u32,
    seed: u64,
    substeps: u32,
    solver_iters: usize,
    pgs_iters: usize,
    stab_iters: usize,
    warmstart: bool,
    internal: bool,
    outer_substeps: u32,
    multibody: bool,
    hub_inertia: f32,
    hash_every: u32,
    out: Option<String>,
    label: String,
    impact: bool,
    heightfield: bool,
    ball_wheels: bool,
    wheel_hull: u32,
    settle_cargo: bool,
    cargo: Option<u32>,
    check: Option<String>,
    write_hashes: Option<String>,
    engine: String,
    jolt_vel: u32,
    jolt_pos: u32,
}

fn parse() -> Args {
    let def = RapierOptions::default();
    let mut a = Args {
        ticks: 3600,
        seed: 1,
        substeps: 4,
        solver_iters: def.solver_iterations,
        pgs_iters: def.pgs_iterations,
        stab_iters: def.stabilization_iterations,
        warmstart: def.warmstart_joints,
        internal: def.internal_substeps,
        outer_substeps: def.outer_substeps,
        multibody: false,
        hub_inertia: 4.0,
        hash_every: 60,
        out: None,
        label: "default".into(),
        impact: true,
        heightfield: false,
        ball_wheels: false,
        wheel_hull: 0,
        settle_cargo: true,
        cargo: None,
        check: None,
        write_hashes: None,
        engine: "rapier".into(),
        jolt_vel: 10,
        jolt_pos: 2,
    };
    let mut it = std::env::args().skip(1);
    while let Some(k) = it.next() {
        let mut v = || it.next().unwrap_or_else(|| panic!("{k} needs a value"));
        match k.as_str() {
            "--ticks" => a.ticks = v().parse().expect("ticks"),
            "--seed" => a.seed = v().parse().expect("seed"),
            "--substeps" => a.substeps = v().parse().expect("substeps"),
            "--solver-iters" => a.solver_iters = v().parse().expect("solver iters"),
            "--pgs-iters" => a.pgs_iters = v().parse().expect("pgs iters"),
            "--stab-iters" => a.stab_iters = v().parse().expect("stab iters"),
            "--no-warmstart" => a.warmstart = false,
            "--internal-substeps" => a.internal = true,
            "--outer-substeps" => a.outer_substeps = v().parse().expect("outer substeps"),
            "--multibody" => a.multibody = true,
            "--hub-inertia" => a.hub_inertia = v().parse().expect("hub inertia"),
            "--hash-every" => a.hash_every = v().parse().expect("hash every"),
            "--out" => a.out = Some(v()),
            "--label" => a.label = v(),
            "--no-impact" => a.impact = false,
            "--check" => a.check = Some(v()),
            "--engine" => a.engine = v(),
            "--jolt-velocity-steps" => a.jolt_vel = v().parse().expect("velocity steps"),
            "--jolt-position-steps" => a.jolt_pos = v().parse().expect("position steps"),
            "--write-hashes" => a.write_hashes = Some(v()),
            "--heightfield" => a.heightfield = true,
            "--ball-wheels" => a.ball_wheels = true,
            "--wheel-hull" => a.wheel_hull = v().parse().expect("wheel hull sides"),
            "--no-settle-cargo" => a.settle_cargo = false,
            "--cargo-per-bed" => a.cargo = Some(v().parse().expect("cargo per bed")),
            "--scenario" => assert_eq!(v(), "bench.vehicles30", "only bench.vehicles30"),
            "--report" => assert_eq!(v(), "json", "only json reports"),
            _ => panic!("unknown argument {k}"),
        }
    }
    a
}

/// Resident set size in MB, from `ps` (native only).
fn rss_mb() -> Option<f64> {
    if cfg!(target_family = "wasm") {
        return None;
    }
    let out = std::process::Command::new("ps")
        .args(["-o", "rss=", "-p", &std::process::id().to_string()])
        .output()
        .ok()?;
    let kb: f64 = String::from_utf8_lossy(&out.stdout).trim().parse().ok()?;
    Some(kb / 1024.0)
}

fn cpu_name() -> String {
    let run = |cmd: &str, args: &[&str]| {
        std::process::Command::new(cmd)
            .args(args)
            .output()
            .ok()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string())
            .filter(|s| !s.is_empty())
    };
    if cfg!(target_os = "macos") {
        run("sysctl", &["-n", "machdep.cpu.brand_string"])
    } else if cfg!(target_os = "linux") {
        std::fs::read_to_string("/proc/cpuinfo").ok().and_then(|s| {
            s.lines()
                .find(|l| l.starts_with("model name"))
                .and_then(|l| l.split(':').nth(1))
                .map(|s| s.trim().to_string())
        })
    } else {
        None
    }
    .unwrap_or_else(|| "unknown".into())
}

fn pct(sorted: &[f64], p: f64) -> f64 {
    let i = ((sorted.len() as f64 - 1.0) * p).round() as usize;
    sorted[i.min(sorted.len() - 1)]
}

fn stab_json(s: &Stability) -> String {
    format!(
        "{{\"ticks\":{},\"nan_bodies\":{},\"overspeed_bodies\":{},\"max_speed_ms\":{:.3},\"max_joint_drift_m\":{:.5},\"joint_drift_violations\":{},\"wheel_tunnelling\":{},\"pass\":{}}}",
        s.ticks,
        s.nan_bodies,
        s.overspeed_bodies,
        s.max_speed_ms,
        s.max_joint_drift_m,
        s.joint_drift_violations,
        s.wheel_tunnelling,
        s.pass()
    )
}

fn main() {
    let a = parse();
    let cfg = StepConfig {
        substeps: a.substeps,
        ..StepConfig::default()
    };
    let opts = RapierOptions {
        solver_iterations: a.solver_iters,
        internal_substeps: a.internal,
        outer_substeps: a.outer_substeps,
        warmstart_joints: a.warmstart,
        pgs_iterations: a.pgs_iters,
        stabilization_iterations: a.stab_iters,
    };
    let mut params = SceneParams {
        seed: a.seed,
        ..SceneParams::default()
    };
    params.pickup.multibody_suspension = a.multibody;
    params.pickup.hub_inertia_scale = a.hub_inertia;
    params.pickup.ball_wheels = a.ball_wheels;
    params.pickup.wheel_hull_sides = a.wheel_hull;
    params.heightfield_terrain = a.heightfield;
    params.settle_cargo = a.settle_cargo;
    if let Some(c) = a.cargo {
        params.cargo_per_bed = c;
        params.strapped_per_bed = params.strapped_per_bed.min(c);
    }

    match a.engine.as_str() {
        "rapier" => run(a, cfg, params, "rapier3d 0.36", || {
            RapierWorld::with_options(opts)
        }),
        #[cfg(feature = "jolt")]
        "jolt" => {
            let o = JoltOptions {
                velocity_steps: a.jolt_vel,
                position_steps: a.jolt_pos,
            };
            run(
                a,
                cfg,
                params,
                "jolt 5.7 (joltphysics-rs 0.3.3)",
                move || JoltWorld::with_options(o),
            )
        }
        e => panic!("unknown engine {e} (rapier, or jolt with --features jolt)"),
    }
}

fn run<W: PhysicsWorld>(
    a: Args,
    cfg: StepConfig,
    params: SceneParams,
    engine: &str,
    make: impl Fn() -> W,
) {
    let mut w = make();
    let t_build = Instant::now();
    let mut scene = bench::vehicles30(&mut w, &params);
    let build_ms = t_build.elapsed().as_secs_f64() * 1e3;

    let mut step_ms = Vec::with_capacity(a.ticks as usize);
    let mut hashes = Vec::new();
    let mut stab = Stability::default();
    let mut events = Vec::new();
    let mut broken = 0u32;
    let mut peak_rss = rss_mb().unwrap_or(0.0);
    let mut trace = Vec::new(); // (tick, vehicle 0 frame x, z) every 30 ticks for the top-down plot
    for tick in 0..a.ticks {
        scene.drive(&mut w, tick);
        events.clear();
        let t0 = Instant::now();
        w.step(&cfg, &mut events);
        step_ms.push(t0.elapsed().as_secs_f64() * 1e3);
        broken += events
            .iter()
            .filter(|e| matches!(e, PhysicsEvent::JointBroken { .. }))
            .count() as u32;
        scene.probe(&w, &mut stab);
        if a.hash_every > 0 && (tick + 1) % a.hash_every == 0 {
            // Same record as `fate-sim-run` (fate_game::sim_host::tick_hash): xxh3 over
            // the completed tick count and the world's state hash.
            let mut h = fate_core::hash::StateHasher::new();
            h.u32(tick + 1).u64(w.state_hash());
            hashes.push((tick + 1, h.finish()));
        }
        if tick.is_multiple_of(30) {
            for (i, v) in scene.vehicles.iter().enumerate() {
                let p = w.body_state(v.frame).pos;
                trace.push((tick, i, p.x, p.z));
            }
        }
        if tick % 600 == 599 {
            peak_rss = peak_rss.max(rss_mb().unwrap_or(0.0));
        }
    }
    peak_rss = peak_rss.max(rss_mb().unwrap_or(0.0));

    let mut sorted = step_ms.clone();
    sorted.sort_by(f64::total_cmp);
    let (p50, p95, p99) = (pct(&sorted, 0.5), pct(&sorted, 0.95), pct(&sorted, 0.99));
    let max = *sorted.last().unwrap_or(&0.0);
    let mean = step_ms.iter().sum::<f64>() / step_ms.len().max(1) as f64;

    let impact = a.impact.then(|| {
        let mut w2 = make();
        bench::high_speed_impact(&mut w2, &cfg, &params.pickup)
    });

    let platform = format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH);
    let mut j = String::new();
    write!(j, "{{\"scenario\":\"bench.vehicles30\",\"engine\":\"{}\",\"label\":\"{}\",\"platform\":\"{}\",\"cpu\":\"{}\",", engine, a.label, platform, cpu_name()).unwrap();
    write!(j, "\"seed\":{},\"ticks\":{},\"dt\":{},\"substeps\":{},\"solver_iterations\":{},\"internal_substeps\":{},\"multibody_suspension\":{},\"hub_inertia_scale\":{},\"heightfield_terrain\":{},\"ball_wheels\":{},\"jolt_velocity_steps\":{},\"jolt_position_steps\":{},", a.seed, a.ticks, cfg.dt, a.substeps, a.solver_iters, a.internal, a.multibody, a.hub_inertia, a.heightfield, a.ball_wheels, a.jolt_vel, a.jolt_pos).unwrap();
    write!(j, "\"bodies\":{},\"joints\":{},\"colliders\":{},\"vehicles\":{},\"cargo\":{},\"build_ms\":{:.1},", scene.bodies, scene.joints, scene.colliders, scene.vehicles.len(), scene.cargo.len(), build_ms).unwrap();
    write!(j, "\"step_ms\":{{\"p50\":{p50:.4},\"p95\":{p95:.4},\"p99\":{p99:.4},\"max\":{max:.4},\"mean\":{mean:.4}}},\"budget_ms\":8.0,\"budget_pass\":{},", p99 < 8.0).unwrap();
    write!(
        j,
        "\"peak_rss_mb\":{peak_rss:.1},\"joints_broken\":{broken},\"stability\":{},",
        stab_json(&stab)
    )
    .unwrap();
    match impact {
        Some(im) => write!(j, "\"impact_160kmh\":{{\"speed_before_ms\":{:.2},\"joints_broken\":{},\"stability\":{},\"pass\":{}}},", im.speed_before_ms, im.joints_broken, stab_json(&im.stability), im.pass()).unwrap(),
        None => j.push_str("\"impact_160kmh\":null,"),
    }
    j.push_str("\"hashes\":[");
    for (i, (t, h)) in hashes.iter().enumerate() {
        if i > 0 {
            j.push(',');
        }
        write!(j, "[{t},\"{h:016x}\"]").unwrap();
    }
    j.push_str("],\"step_ms_series\":[");
    for (i, s) in step_ms.iter().enumerate() {
        if i > 0 {
            j.push(',');
        }
        write!(j, "{s:.4}").unwrap();
    }
    j.push_str("],\"trace\":[");
    for (i, (t, v, x, z)) in trace.iter().enumerate() {
        if i > 0 {
            j.push(',');
        }
        write!(j, "[{t},{v},{x:.2},{z:.2}]").unwrap();
    }
    j.push_str("]}\n");

    eprintln!(
        "bench.vehicles30 [{}] {engine} {platform}: {} bodies, {} joints, {} colliders\n  step ms p50 {p50:.3} p95 {p95:.3} p99 {p99:.3} max {max:.3} mean {mean:.3} -> {}\n  peak RSS {peak_rss:.0} MB, joints broken {broken}, stability {}\n  final hash {:016x}",
        a.label,
        scene.bodies,
        scene.joints,
        scene.colliders,
        if p99 < 8.0 {
            "PASS (< 8 ms)"
        } else {
            "FAIL (>= 8 ms)"
        },
        stab_json(&stab),
        w.state_hash(),
    );
    if let Some(im) = impact {
        eprintln!(
            "  impact 160 km/h: before {:.1} m/s, joints broken {}, {}",
            im.speed_before_ms,
            im.joints_broken,
            if im.pass() { "PASS" } else { "FAIL" }
        );
    }
    match a.out {
        Some(path) => std::fs::write(&path, j).expect("write report"),
        None => print!("{j}"),
    }
    let lines: String = hashes
        .iter()
        .map(|(t, h)| format!("{t} {h:016x}\n"))
        .collect();
    if let Some(path) = a.write_hashes {
        std::fs::write(&path, &lines).expect("write hashes");
    }
    if let Some(path) = a.check {
        let golden = std::fs::read_to_string(&path).expect("read golden hashes");
        let mismatch = golden
            .lines()
            .zip(lines.lines())
            .find(|(g, h)| g.trim() != h.trim());
        if let Some((g, h)) = mismatch {
            eprintln!("determinism check FAILED against {path}: expected `{g}`, got `{h}`");
            std::process::exit(1);
        }
        if golden.lines().count() != lines.lines().count() {
            eprintln!("determinism check FAILED: {path} has a different number of checkpoints");
            std::process::exit(1);
        }
        eprintln!(
            "determinism check passed: {} checkpoints match {path}",
            lines.lines().count()
        );
    }
}
