//! FATE-121: the load the tyre model sees sums to the vehicle's weight in
//! every manoeuvre, and braking moves it forward. Before the fix, a braked wheel's spring carried the
//! brake's jacking moment as phantom load: 1.35 × m·g under the handbrake.
//! One live-axle vehicle (the pickup: drive and brakes react on the arm) and
//! one independent one (the sedan: only the brakes do). The band is ±8 %:
//! the means include pitch and roll transients, and the anti-roll bar's
//! share is an approximation (a turn reads about 0.94 with no braking).
//!
//! Release-only: `cargo test --release -p fate-game --test tyre_load`.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{BRAKE_TICK, PickupTest, PickupTestKind, Scenario};
use fate_game::vehicle::Vehicles;

/// Mean of Σ Fz / (m g) and of the front axle's share of Σ Fz over ticks
/// `from..to` of `kind` for vehicle `id`.
fn load_ratio(id: &str, kind: PickupTestKind, from: u32, to: u32) -> (f32, f32) {
    let mut s = PickupTest(kind);
    let mut app = App::new();
    let def = fate_game::content::vehicle(id).expect("vehicle");
    s.build_with(&mut app, 1, None, Some(def));
    let (mut sum, mut front, mut n) = (0.0f32, 0.0f32, 0u32);
    for t in 0..to {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        if t >= from {
            let v = &app.world.resource::<Vehicles>().0[0];
            let fz: f32 = v.tires.iter().map(|w| w.telemetry.fz).sum();
            let ff: f32 = v
                .tires
                .iter()
                .zip(&v.assembly.wheels)
                .filter(|(_, w)| w.axle == 'f')
                .map(|(t, _)| t.telemetry.fz)
                .sum();
            sum += fz / (v.assembly.attached_mass() * 9.81);
            front += ff / fz.max(1.0);
            n += 1;
        }
    }
    (sum / n.max(1) as f32, front / n.max(1) as f32)
}

fn check(id: &str) {
    let cases = [
        ("cruise", PickupTestKind::Straight, 1800, 2400),
        ("launch", PickupTestKind::Straight, 30, 150),
        (
            "hard braking",
            PickupTestKind::Braking,
            BRAKE_TICK + 10,
            BRAKE_TICK + 150,
        ),
        ("turn", PickupTestKind::Skidpad, 600, 1200),
        ("bump course", PickupTestKind::Bumps60, 300, 2400),
    ];
    let mut share = Vec::new();
    for (name, kind, from, to) in cases {
        let (r, f) = load_ratio(id, kind, from, to);
        eprintln!("tyre load {id} {name}: Σ Fz / m g = {r:.3}, front share {f:.3}");
        assert!((0.92..=1.08).contains(&r), "{id} {name}: {r}");
        share.push(f);
    }
    // Braking moves load forward (m a h / L). Before FATE-121 the brakes'
    // jacking moved it backwards: the pickup's front share fell from 0.63 to
    // 0.50 under hard braking.
    assert!(
        share[2] > share[0] + 0.1,
        "{id}: front share {} braking, {} cruising",
        share[2],
        share[0]
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_pickup_tyre_loads_sum_to_its_weight() {
    check("vehicle.pickup_4x4_art");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_sedan_tyre_loads_sum_to_its_weight() {
    check("vehicle.sedan");
}
