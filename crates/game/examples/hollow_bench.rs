//! Hollow drone budgets (FATE-50): the step-time cost of 24 drones chasing a
//! pickup (`bench.hollow24` against the same drive with the drones
//! removed), mean over 18 s, median of five runs; and the median time to
//! build one nav-grid tile (a terrain chunk) on the same ground.
//!
//! ```text
//! cargo run --release -p fate-game --example hollow_bench -- [--out hollow.json]
//! ```

use std::time::Instant;

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, Tick};
use fate_game::ai::{Drone, HollowFile, nav::NavGrid};
use fate_game::physics::Physics;
use fate_game::scenarios::{HollowTest, HollowTestKind, Scenario};
use fate_sim::PhysicsWorld;

/// Mean step time from 2 s to 20 s, ms.
fn run(drones: bool) -> f64 {
    let mut s = HollowTest(HollowTestKind::Bench24);
    let mut app = App::new();
    s.build(&mut app, 1);
    if !drones {
        let all: Vec<(Entity, fate_sim::BodyHandle)> = app
            .world
            .query::<(Entity, &Drone)>()
            .iter(&app.world)
            .map(|(e, d)| (e, d.body))
            .collect();
        for (e, b) in all {
            app.world.resource_mut::<Physics>().world.remove_body(b);
            app.world.despawn(e);
        }
    }
    let mut total = 0.0;
    let mut n = 0;
    for t in 0..1200 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        let t0 = Instant::now();
        app.step_ticks(1);
        if t >= 120 {
            total += t0.elapsed().as_secs_f64() * 1e3;
            n += 1;
        }
    }
    if drones {
        let engaged = app
            .world
            .query::<&Drone>()
            .iter(&app.world)
            .filter(|d| {
                matches!(
                    d.brain,
                    fate_game::ai::HollowBrain::Chase | fate_game::ai::HollowBrain::Attack
                )
            })
            .count();
        assert_eq!(engaged, 24, "the whole pack is chasing");
    }
    total / n as f64
}

/// Median time to build one nav tile, ms.
fn nav_tile() -> f64 {
    let mut s = HollowTest(HollowTestKind::Bench24);
    let mut app = App::new();
    s.build(&mut app, 1);
    // Ray queries see colliders after the first step.
    app.world.insert_resource(CurrentInputs(s.inputs(Tick(0))));
    app.step_ticks(1);
    let def = app.world.resource::<HollowFile>().nav;
    let p = app.world.resource::<Physics>();
    let mut ms = Vec::new();
    for k in 0..64 {
        let mut g = NavGrid::new(&def);
        let t0 = Instant::now();
        g.build_tile(&p.world, (k % 8 - 4, k / 8 - 4), 200.0);
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        let t = g.tiles.values().next().expect("built");
        assert!(t.walk.iter().all(|w| *w), "flat ground is walkable");
    }
    ms.sort_by(f64::total_cmp);
    ms[ms.len() / 2]
}

fn main() {
    let out = std::env::args().skip_while(|a| a != "--out").nth(1);
    let (mut with, mut without) = (Vec::new(), Vec::new());
    for _ in 0..5 {
        without.push(run(false));
        with.push(run(true));
    }
    with.sort_by(f64::total_cmp);
    without.sort_by(f64::total_cmp);
    let (w, wo) = (with[2], without[2]);
    let cost = (w - wo).max(0.0);
    let tile = nav_tile();
    let json = format!(
        "{{\"hollow24_tick_ms\": {cost:.4}, \"with_ms\": {w:.4}, \"without_ms\": {wo:.4}, \"nav_tile_ms\": {tile:.4}, \"platform\": \"{}-{}\"}}",
        std::env::consts::OS,
        std::env::consts::ARCH
    );
    println!("{json}");
    if let Some(p) = out {
        std::fs::write(p, json + "\n").expect("write --out");
    }
}
