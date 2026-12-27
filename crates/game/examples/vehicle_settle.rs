//! Static spring load per corner of each vehicle, parked on flat ground
//! (FATE-109): the ride preload the data generator puts in the spring links.
//!
//! ```text
//! cargo run --release -p fate-game --example vehicle_settle -- vehicle.sedan ...
//! ```
//!
//! Prints `<id> <corner>=<N> ...` per vehicle: each corner's spring load.

use fate_core::App;
use fate_game::content;
use fate_game::scenarios::{PickupTest, PickupTestKind};
use fate_game::vehicle::Vehicles;

fn main() {
    for id in std::env::args().skip(1) {
        let def = content::vehicle(&id).expect("vehicle");
        let mut s = PickupTest(PickupTestKind::Straight);
        let mut app = App::new();
        s.build_with(&mut app, 1, None, Some(def));
        app.step_ticks(360);
        let v = app.world.resource::<Vehicles>();
        let e = &v.0[0];
        let short = id.trim_start_matches("vehicle.");
        let corners: Vec<String> = e
            .assembly
            .wheels
            .iter()
            .enumerate()
            .map(|(i, w)| {
                let s = &e.assembly.parts[w.part].suffix;
                format!("{s}={:.0}", e.susp[i].spring_n)
            })
            .collect();
        println!("{short} {}", corners.join(" "));
    }
}
