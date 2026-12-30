//! Scrapyard Brawl offline (FATE-62): runs a Brawl scene with its bots and
//! prints the score every 10 s and the step time.
//!
//! ```text
//! cargo run --release -p fate-game --example brawl_probe -- [scene] [ticks] [seed] [step-times file]
//! ```

use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::activity::MatchClock;
use fate_game::brawl::BrawlRun;

fn count<C: bevy_ecs::prelude::Component>(world: &bevy_ecs::prelude::World) -> usize {
    world.iter_entities().filter(|e| e.contains::<C>()).count()
}

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let id = args.first().map_or("test.brawl.bots12", String::as_str);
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
            let run = app.world.resource::<BrawlRun>();
            let over = app.world.resource::<MatchClock>().over;
            let (k, a, d): (u32, u32, f32) = run.metrics.values().fold((0, 0, 0.0), |x, m| {
                (x.0 + m.kills, x.1 + m.assists, x.2 + m.damage)
            });
            println!(
                "{:.1} ms, {} vehicles, {} pickups, {} debris; t {:>6} ({:>4} s): points {:.2} : {:.2} kills {k} assists {a} damage {d:.0} respawns {} over {over}",
                ms[ms.len().saturating_sub(600)..].iter().sum::<f64>() / ms.len().min(600) as f64,
                app.world.resource::<fate_game::vehicle::Vehicles>().0.len(),
                count::<fate_game::scavenge::Pickup>(&app.world),
                count::<fate_game::damage::Debris>(&app.world),
                t + 1,
                (t + 1) / 60,
                run.points[0],
                run.points[1],
                run.respawns
            );
        }
    }
    let run = app.world.resource::<BrawlRun>();
    for (slot, m) in &run.metrics {
        println!(
            "   {slot:>2} team {} {} kills {:>2} assists {:>2} damage {:>7.0} holds {:>2} deaths {:>2} -> {:>6.0}",
            run.def.team(*slot),
            run.def.bot_role(seed, *slot).name(),
            m.kills,
            m.assists,
            m.damage,
            m.holds,
            m.deaths,
            run.contribution(*slot)
        );
    }
    // The same match again takes the same steps, so several runs' files give
    // each step's time without what else the computer did.
    if let Some(path) = args.get(3) {
        let lines: Vec<String> = ms.iter().map(|m| format!("{m:.3}")).collect();
        std::fs::write(path, lines.join("\n")).expect("write the step times");
    }
    let mut slow: Vec<(f64, usize)> = ms.iter().copied().zip(0..).collect();
    slow.sort_by(|a, b| b.0.total_cmp(&a.0));
    let slow: Vec<String> = slow
        .iter()
        .take(20)
        .map(|(m, t)| format!("{t} {m:.0}"))
        .collect();
    println!("slowest ticks, ms: {}", slow.join(", "));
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
