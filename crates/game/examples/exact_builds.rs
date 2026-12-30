//! How many LOD 0 chunks `WorldData::sample_exact` builds on demand per tick
//! (FATE-128), in scenes with many vehicles and digging: the most in one
//! tick, the total, and the ticks with any. A build is the fallback when a
//! simulation query lands in a chunk residency has not loaded.
//!
//! ```text
//! cargo run --release -p fate-game --example exact_builds -- [scenario:ticks ...]
//! ```

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios;
use fate_game::terrain::Terrain;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let runs: Vec<(String, u32)> = if args.is_empty() {
        vec![
            ("server.yard30".into(), 3600),
            ("activity.quarry_rush".into(), 0),
            ("test.quarry.rush6".into(), 0),
            ("bench.quarry.rush30".into(), 0),
            ("test.m2.autoplay".into(), 0),
        ]
    } else {
        args.iter()
            .map(|a| {
                let (s, t) = a.split_once(':').unwrap_or((a, "0"));
                (s.to_string(), t.parse().unwrap_or(0))
            })
            .collect()
    };
    for (id, ticks) in runs {
        let Some(mut s) = scenarios::make(&id) else {
            eprintln!("no scenario {id}");
            continue;
        };
        let ticks = if ticks == 0 { s.default_ticks() } else { ticks };
        let mut app = App::new();
        s.build(&mut app, 1);
        let (mut most, mut total, mut busy, mut at) = (0u32, 0u32, 0u32, 0u32);
        if let Some(t) = app.world.get_resource::<Terrain>() {
            t.world.take_exact_builds();
        }
        for tick in 0..ticks {
            app.world
                .insert_resource(CurrentInputs(s.inputs(Tick(tick))));
            app.step_ticks(1);
            let n = app
                .world
                .get_resource::<Terrain>()
                .map_or(0, |t| t.world.take_exact_builds());
            total += n;
            busy += u32::from(n > 0);
            if n > most {
                (most, at) = (n, tick);
            }
        }
        println!(
            "{{\"scenario\":\"{id}\",\"ticks\":{ticks},\"most_in_a_tick\":{most},\"at_tick\":{at},\"total\":{total},\"ticks_with_builds\":{busy}}}"
        );
    }
}
