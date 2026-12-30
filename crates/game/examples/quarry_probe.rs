//! Quarry Rush offline (FATE-63): runs a Quarry Rush scene with its bots
//! and prints the ledger every 10 s and the step time, for tuning and the
//! design page's numbers.
//!
//! ```text
//! cargo run --release -p fate-game --example quarry_probe -- [scene] [ticks] [seed]
//! ```

use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::ai::Drone;
use fate_game::physics::Physics;
use fate_game::quarry::{OreLoad, QuarryRun};
use fate_game::vehicle::{DriverInput, Vehicles};
use fate_sim::PhysicsWorld;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let id = args.first().map_or("test.quarry.rush6", String::as_str);
    let mut s = fate_game::scenarios::make(id).expect("a scenario id");
    let ticks: u32 = args
        .get(1)
        .map_or(s.default_ticks(), |t| t.parse().expect("ticks"));
    let seed: u64 = args.get(2).map_or(1, |t| t.parse().expect("seed"));
    let mut app = App::new();
    let t0 = Instant::now();
    s.build(&mut app, seed);
    println!("{id}: built in {:.0} ms", t0.elapsed().as_secs_f64() * 1e3);
    let mut ms: Vec<f64> = Vec::new();
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        let t0 = Instant::now();
        app.step_ticks(1);
        ms.push(t0.elapsed().as_secs_f64() * 1e3);
        if (t + 1) % 600 == 0 || t + 1 == ticks {
            let mut w: Vec<f64> = ms[ms.len().saturating_sub(600)..].to_vec();
            w.sort_by(f64::total_cmp);
            println!(
                "  window ms: mean {:.2} p99 {:.2} max {:.2}",
                w.iter().sum::<f64>() / w.len() as f64,
                w[(w.len() - 1) * 99 / 100],
                w[w.len() - 1]
            );
            report(&mut app, t + 1);
        }
    }
    ms.sort_by(f64::total_cmp);
    let pct = |q: f64| ms[((ms.len() - 1) as f64 * q) as usize];
    println!(
        "step ms: mean {:.2} p50 {:.2} p99 {:.2} max {:.2}",
        ms.iter().sum::<f64>() / ms.len() as f64,
        pct(0.5),
        pct(0.99),
        pct(1.0)
    );
}

fn report(app: &mut App, t: u32) {
    let drones = app.world.query::<&Drone>().iter(&app.world).count();
    let mut rows = Vec::new();
    {
        let mut q = app.world.query::<(&DriverInput, &OreLoad)>();
        let v = app.world.resource::<Vehicles>();
        let p = app.world.resource::<Physics>();
        for e in &v.0 {
            if let Ok((d, l)) = q.get(&app.world, e.entity) {
                let pos = p.world.body_state(e.assembly.root).pos;
                rows.push((d.0, l.0, pos));
            }
        }
    }
    rows.sort_by_key(|r| r.0);
    let run = app.world.resource::<QuarryRun>();
    println!(
        "t {:>6} ({:>4} s): delivered {:>7.0}/{:<6.0} piles {:>2} ({:>5.0} u) waves {} drones {}/{} alive {} respawns {}",
        t,
        t / 60,
        run.delivered,
        run.quota,
        run.piles.len(),
        run.piles.iter().map(|p| p.units).sum::<f32>(),
        run.waves,
        run.drones,
        run.players,
        drones,
        run.respawns
    );
    let n = rows
        .iter()
        .map(|r| r.0 + 1)
        .max()
        .unwrap_or(0)
        .max(run.players);
    let scores = run.contributions(n);
    for (slot, load, pos) in rows {
        let m = run.metrics.get(&slot).copied().unwrap_or_default();
        let (c, role) = scores[slot];
        println!(
            "   {slot:>2} at ({:>6.1} {:>5.1} {:>6.1}) load {:>4.0} dug {:>6.1} m3 mined {:>6.0} deliv {:>6.0} kills {:>3} guard {:>6.0} hp -> {:>5.0} {:?}",
            pos.x,
            pos.y,
            pos.z,
            load,
            m.dug_m3,
            m.mined,
            m.delivered,
            m.kills,
            m.guarded_hp,
            c,
            role
        );
    }
    if std::env::var("QUARRY_TRACE").is_ok()
        && let Some(p) = app
            .world
            .get_resource::<fate_game::scenarios::QuarryPilots>()
    {
        let g = p.0.lock().expect("pilots");
        for (b, f) in g.0.iter().zip(&g.1) {
            println!(
                "   bot {:>2} {} -> thr {} brk {} steer {} btn {:#x}",
                b.slot,
                b.trace(),
                f.throttle,
                f.brake,
                f.steer,
                f.buttons
            );
        }
    }
}
