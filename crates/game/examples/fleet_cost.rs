//! Step time of one vehicle of each kind (FATE-109): p50 over a straight
//! drive, release build, median of three runs.
//!
//! ```text
//! cargo run --release -p fate-game --example fleet_cost -- [--out fleet.json]
//! ```
use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::content;
use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};

const FLEET: &[&str] = &[
    "vehicle.pickup_4x4_art",
    "vehicle.sedan",
    "vehicle.police_sedan",
    "vehicle.panel_van",
    "vehicle.ambulance",
    "vehicle.armoured_van",
    "vehicle.armoured_car",
    "vehicle.cab_truck",
    "vehicle.box_truck",
    "vehicle.city_bus",
    "vehicle.semi_tractor",
];

fn p50(id: &str) -> f64 {
    let def = content::vehicle(id).expect("vehicle");
    let mut s = PickupTest(PickupTestKind::Straight);
    let mut app = App::new();
    s.build_with(&mut app, 1, None, Some(def));
    let mut ms = Vec::new();
    for t in 0..1800 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        let t0 = Instant::now();
        app.step_ticks(1);
        if t >= 300 {
            ms.push(t0.elapsed().as_secs_f64() * 1e3);
        }
    }
    ms.sort_by(f64::total_cmp);
    ms[ms.len() / 2]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let out = args
        .iter()
        .position(|a| a == "--out")
        .and_then(|i| args.get(i + 1));
    let mut json = Vec::new();
    for id in FLEET {
        let mut r = [p50(id), p50(id), p50(id)];
        r.sort_by(f64::total_cmp);
        let def = content::vehicle(id).expect("vehicle");
        let bodies = def.mounts.len() + 1;
        let id = id.trim_start_matches("vehicle.");
        println!("{id} {:.3} ms ({bodies} bodies)", r[1]);
        json.push(format!(
            "{{\"vehicle\": \"{id}\", \"p50_ms\": {:.4}, \"bodies\": {bodies}}}",
            r[1]
        ));
    }
    if let Some(path) = out {
        std::fs::write(path, format!("[{}]\n", json.join(", "))).expect("write --out");
    }
}
