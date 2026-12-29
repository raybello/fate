//! Lag compensation costs (FATE-59): recording the 200 ms hit-box history
//! for 30 vehicles each tick (budget 0.2 ms), and a rewound hit test, the
//! extra time a tick takes when its rounds are judged against the history
//! (budget 20 µs per round).
//!
//! `cargo run --release -p fate-server-activity --example lagcomp_bench -- --out lagcomp.json`

use std::time::Instant;

use fate_core::InputFrame;
use fate_game::lag_comp::{LagHistory, LagRewind};
use fate_game::sim_host::SimHost;
use fate_game::vehicle::{BUTTON_HANDBRAKE, Vehicles};
use fate_game::weapons::{Armaments, BUTTON_FIRE};

fn median(mut v: Vec<f64>) -> f64 {
    v.sort_by(f64::total_cmp);
    v[v.len() / 2]
}

/// The strafe scene, firing straight ahead from tick 60; returns the step
/// times of the firing ticks and the rounds fired.
fn strafe(rewind: bool) -> (Vec<f64>, u32) {
    let mut host = SimHost::new("test.lagcomp.strafe", 1).expect("scenario");
    let shooter = host.app.world.resource::<Vehicles>().0[0].entity;
    let mut times = Vec::new();
    for t in 0..600u32 {
        let mut inputs = host.scripted_inputs();
        if t >= 60 {
            inputs[0] = InputFrame {
                brake: 255,
                buttons: BUTTON_HANDBRAKE | BUTTON_FIRE,
                ..Default::default()
            };
        }
        if rewind && t >= 20 {
            host.app
                .world
                .insert_resource(LagRewind([(shooter, t - 12)].into()));
        }
        let t0 = Instant::now();
        host.step(inputs);
        let dt = t0.elapsed().as_secs_f64() * 1e6;
        LagHistory::record(&mut host.app.world, t + 1);
        if t >= 60 {
            times.push(dt);
        }
    }
    let fired = host
        .app
        .world
        .resource::<Armaments>()
        .0
        .get(&shooter)
        .map_or(0, |a| a.mounts.iter().map(|m| m.fired).sum());
    (times, fired)
}

fn main() {
    let mut out = None;
    let mut a = std::env::args().skip(1);
    while let Some(x) = a.next() {
        if x == "--out" {
            out = a.next();
        }
    }
    // History: the 30-player yard.
    let mut host = SimHost::new("server.yard30", 1).expect("server.yard30");
    let mut rec = Vec::new();
    for t in 0..300u32 {
        let inputs = host.scripted_inputs();
        host.step(inputs);
        let t0 = Instant::now();
        LagHistory::record(&mut host.app.world, t + 1);
        if t >= 30 {
            rec.push(t0.elapsed().as_secs_f64() * 1000.0);
        }
    }
    let vehicles = host.app.world.resource::<Vehicles>().0.len();
    // Rewound rounds: the strafe scene's step with and without the rewind,
    // per round fired.
    let (with, fired) = strafe(true);
    let (without, _) = strafe(false);
    let extra_us =
        (with.iter().sum::<f64>() - without.iter().sum::<f64>()).max(0.0) / f64::from(fired.max(1));
    let json = serde_json::json!({
        "vehicles": vehicles,
        "history_record_ms": median(rec),
        "rounds": fired,
        "rewound_hit_us": extra_us,
        "step_with_rewind_us": median(with),
        "step_without_rewind_us": median(without),
    });
    let text = serde_json::to_string_pretty(&json).unwrap();
    println!("{text}");
    if let Some(p) = out {
        std::fs::write(p, text).unwrap();
    }
}
