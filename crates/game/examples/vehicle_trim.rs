//! Calibrates each vehicle's steering trim (FATE-109): the offset that makes
//! `test.pickup.straight` drift least over 500 m, by the secant method from
//! the drift at trim 0 and at a small trial trim.
//!
//! ```text
//! cargo run --release -p fate-game --example vehicle_trim -- vehicle.sedan ...
//! ```
//!
//! Prints `<id> <trim rad> <drift m> <drift at trim 0, m>`.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::content;
use fate_game::scenarios::{PickupProbe, PickupTest, PickupTestKind, Scenario};

fn drift(id: &str, trim: f32) -> f32 {
    let mut def = content::vehicle(id).expect("vehicle");
    def.controller
        .as_mut()
        .expect("controller")
        .steering
        .trim_rad = trim;
    let mut s = PickupTest(PickupTestKind::Straight);
    let mut app = App::new();
    s.build_with(&mut app, 1, None, Some(def));
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let p = app.world.resource::<PickupProbe>();
    let s0 = p.pos[0];
    p.pos
        .iter()
        .position(|q| s0.z - q.z >= 500.0)
        .map_or(f32::NAN, |i| p.pos[i].x - s0.x)
}

fn main() {
    for id in std::env::args().skip(1) {
        let base = content::vehicle(&id).expect("vehicle");
        let t0 = base
            .controller
            .as_ref()
            .map_or(0.0, |c| c.steering.trim_rad);
        let (mut a, mut da) = (t0, drift(&id, t0));
        let (mut b, mut db) = (t0 + 0.002, drift(&id, t0 + 0.002));
        let mut best = if da.abs() <= db.abs() {
            (a, da)
        } else {
            (b, db)
        };
        for _ in 0..5 {
            if best.1.abs() < 0.2 || !(da.is_finite() && db.is_finite()) || (db - da).abs() < 1e-4 {
                break;
            }
            let c = (b - db * (b - a) / (db - da)).clamp(t0 - 0.03, t0 + 0.03);
            (a, da) = (b, db);
            (b, db) = (c, drift(&id, c));
            if db.abs() < best.1.abs() {
                best = (b, db);
            }
        }
        let (t, d) = best;
        let d0 = drift(&id, 0.0);
        println!(
            "{} {t:.5} {d:.3} {d0:.3}",
            id.trim_start_matches("vehicle.")
        );
    }
}
