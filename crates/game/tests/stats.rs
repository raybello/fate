//! FATE-33 acceptance (spec 06b §12): the analytic top speed and 0–100 km/h
//! time match a simulated full-throttle run (`test.pickup.accel`) within ±8 %,
//! and the stats follow the vehicle as parts change.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{KMH_100, PickupProbe, PickupTest, PickupTestKind, Scenario};
use fate_game::stats::{self, StatsOf};
use fate_game::vehicle::{PartHealth, Vehicles};

#[test]
fn analytic_top_speed_and_0_100_match_the_simulation_within_8_percent() {
    let mut s = PickupTest(PickupTestKind::Accel);
    let mut app = App::new();
    s.build(&mut app, 1);
    stats::install(&mut app);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let p = app.world.resource::<PickupProbe>().clone();
    // Throttle opens at tick 30.
    let sim_t100 = p
        .first_tick_at_speed(KMH_100)
        .map(|t| (t as f32 - 30.0) / 60.0)
        .expect("100 km/h");
    let sim_top = p.vel.iter().map(|v| v.length()).fold(0.0, f32::max) * 3.6;
    let def = fate_game::content::vehicle(fate_game::scenarios::PICKUP).expect("pickup");
    let a = stats::preview(&def, fate_game::garage::library()).expect("stats");
    let (top, t100) = (a.top_speed.raw, a.detail.zero_to_100_s);
    eprintln!(
        "simulated: 0-100 {sim_t100:.2} s, top {sim_top:.1} km/h; analytic: 0-100 {t100:.2} s, top {top:.1} km/h"
    );
    assert!(
        (top / sim_top - 1.0).abs() <= 0.08,
        "top speed {top} vs {sim_top}"
    );
    assert!(
        (t100 / sim_t100 - 1.0).abs() <= 0.08,
        "0-100 {t100} vs {sim_t100}"
    );
    // The live vehicle carries the same stats.
    let e = app.world.resource::<Vehicles>().0[0].entity;
    let live = app
        .world
        .get::<StatsOf>(e)
        .expect("stats on the vehicle")
        .stats;
    assert_eq!(live.top_speed, a.top_speed);
}

#[test]
fn stats_recompute_when_a_part_is_damaged() {
    let mut s = PickupTest(PickupTestKind::Parked);
    let mut app = App::new();
    s.build(&mut app, 1);
    stats::install(&mut app);
    let step = |app: &mut App, s: &mut PickupTest, from: u32, n: u32| {
        for t in from..from + n {
            app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
            app.step_ticks(1);
        }
    };
    step(&mut app, &mut s, 0, 2);
    let (e, frame) = {
        let v = &app.world.resource::<Vehicles>().0[0];
        (v.entity, v.parts[0])
    };
    let before = app.world.get::<StatsOf>(e).expect("stats").stats;
    app.world
        .get_mut::<PartHealth>(frame)
        .expect("frame health")
        .current -= 1500.0;
    step(&mut app, &mut s, 2, 1);
    let after = app.world.get::<StatsOf>(e).expect("stats").stats;
    assert!(
        (before.durability.raw - after.durability.raw - 1500.0).abs() < 1e-2,
        "{before:?} {after:?}"
    );
    assert_eq!(before.top_speed, after.top_speed);
}

#[test]
fn compute_fits_in_a_tenth_of_a_millisecond() {
    let def = fate_game::content::vehicle(fate_game::scenarios::PICKUP).expect("pickup");
    let lib = fate_game::garage::library();
    let mut w = fate_sim::RapierWorld::new();
    let a = fate_sim::vehicle::assemble(&mut w, &def, lib, fate_sim::Isometry::IDENTITY)
        .expect("assemble");
    let _ = stats::compute(&def, &a, lib);
    let n = 200;
    let t0 = std::time::Instant::now();
    for _ in 0..n {
        std::hint::black_box(stats::compute(&def, &a, lib));
    }
    let ms = t0.elapsed().as_secs_f64() * 1e3 / f64::from(n);
    eprintln!("stats::compute: {ms:.4} ms");
    if !cfg!(debug_assertions) {
        assert!(ms <= 0.1, "{ms} ms");
    }
}

/// Grip judges each tyre's load against its own nominal load: a bus or box
/// truck on tyres sized for it grips at its tyres' own μ, like a car on car
/// tyres (the FATE-33 version used the car tyre's 3,700 N for everything:
/// bus μ 0.29). Since FATE-109 each class has its own tyre μ.
#[test]
fn heavy_vehicles_grip_on_their_own_tyres() {
    let lib = fate_game::garage::library();
    for id in [
        "vehicle.city_bus",
        "vehicle.box_truck",
        "vehicle.semi_tractor",
        "vehicle.sedan",
    ] {
        let def = fate_game::content::vehicle(id).expect(id);
        let s = stats::preview(&def, lib).expect("stats");
        // The tyres' own asphalt μ, averaged over the mounted tyres.
        let mus: Vec<f32> = def
            .mounts
            .iter()
            .filter_map(|m| match lib.part(&m.part).map(|p| &p.stats) {
                Some(fate_sim::vehicle::PartStats::Tire(t)) => t
                    .surfaces
                    .get(&fate_sim::vehicle::Surface::Asphalt)
                    .map(|g| g.mu_peak),
                _ => None,
            })
            .collect();
        let mu = mus.iter().sum::<f32>() / mus.len() as f32;
        assert!(
            (s.grip.raw - mu).abs() <= 0.05 * mu,
            "{id}: grip μ {} against its tyres' {mu}",
            s.grip.raw
        );
    }
}
