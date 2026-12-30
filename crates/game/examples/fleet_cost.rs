//! Step time of one vehicle of each kind (FATE-109): p50 over a straight
//! drive, release build, median of three runs. Also the time to load every
//! part and to assemble the primitive pickup, medians of 21, for the perf
//! budgets.
//!
//! ```text
//! cargo run --release -p fate-game --example fleet_cost -- \
//!   [--out fleet.json] [--assembly-out assembly.json]
//! ```
use std::path::Path;
use std::time::Instant;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::content;
use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};
use fate_sim::vehicle::{PartLibrary, assemble};
use fate_sim::{Isometry, RapierWorld};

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

/// The median time of 21 calls, ms.
fn median_ms(mut f: impl FnMut()) -> f64 {
    let mut ms: Vec<f64> = (0..21)
        .map(|_| {
            let t0 = Instant::now();
            f();
            t0.elapsed().as_secs_f64() * 1e3
        })
        .collect();
    ms.sort_by(f64::total_cmp);
    ms[10]
}

/// Loading and assembly times as JSON.
fn assembly() -> String {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let load = || PartLibrary::load_dir(&root).expect("data/parts");
    let load_ms = median_ms(|| drop(std::hint::black_box(load())));
    let lib = load();
    let def = content::vehicle("vehicle.pickup_4x4").expect("vehicle");
    let assemble_ms = median_ms(|| {
        let mut w = RapierWorld::new();
        let v = assemble(&mut w, &def, &lib, Isometry::IDENTITY).expect("assembles");
        std::hint::black_box((w, v));
    });
    println!("load {} parts {load_ms:.3} ms", lib.parts.len());
    println!("assemble pickup_4x4 {assemble_ms:.3} ms");
    format!("{{\"load_parts_ms\": {load_ms:.4}, \"assemble_pickup_ms\": {assemble_ms:.4}}}\n")
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let path = |flag: &str| {
        let i = args.iter().position(|a| a == flag)?;
        args.get(i + 1)
    };
    let out = path("--out");
    if let Some(path) = path("--assembly-out") {
        std::fs::write(path, assembly()).expect("write --assembly-out");
    }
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
