//! Playtest finding 10: the pickup's automatic gearbox shifts up on a flat
//! road at any throttle, does not hunt, and normal driving keeps the engine
//! heat out of the red.
//!
//! Release-only: `cargo test --release -p fate-game --test auto_shift`.

use fate_core::{App, CurrentInputs, InputFrame};
use fate_game::physics::Physics;
use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

/// One sample a second: (s, km/h, gear, rpm, heat share).
type Trace = Vec<(f32, f32, i8, f32, f32)>;

/// Drives the art pickup on the 3 km flat road at `throttle` for `secs`.
fn drive(throttle: f32, secs: u32) -> (Trace, u32) {
    let mut s = PickupTest(PickupTestKind::Accel);
    let mut app = App::new();
    s.build(&mut app, 1);
    let mut trace = Vec::new();
    let mut shifts = 0;
    let mut last = 1;
    for t in 0..secs * 60 {
        let f = InputFrame {
            throttle: if t >= 30 {
                InputFrame::axis(throttle)
            } else {
                0
            },
            ..Default::default()
        };
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
        let v = &app.world.resource::<Vehicles>().0[0];
        let d = v.drive_telemetry;
        if d.gear != last {
            shifts += 1;
            last = d.gear;
        }
        if t % 60 == 59 {
            let b = app
                .world
                .resource::<Physics>()
                .world
                .body_state(v.assembly.root);
            trace.push((
                (t + 1) as f32 / 60.0,
                b.lin_vel.length() * 3.6,
                d.gear,
                d.rpm,
                d.heat_frac,
            ));
        }
    }
    (trace, shifts)
}

fn print(name: &str, trace: &Trace, shifts: u32) {
    for (s, kmh, g, rpm, h) in trace.iter().step_by(5) {
        eprintln!(
            "auto shift {name}: {s:.0} s, {kmh:.1} km/h, gear {g}, {rpm:.0} rpm, heat {h:.2}"
        );
    }
    eprintln!("auto shift {name}: {shifts} gear changes");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_gearbox_shifts_up_at_any_throttle_and_heat_stays_out_of_the_red() {
    // Full throttle for 70 s (the road is 3 km), part and light throttle
    // for two minutes: normal driving.
    for (thr, secs) in [(1.0, 70), (0.4, 120), (0.2, 120)] {
        let (t, n) = drive(thr, secs);
        let name = format!("throttle {thr}");
        print(&name, &t, n);
        // Out of first by 40 km/h (it held first to 50 km/h at 5,200 rpm),
        // or by 60 km/h flat out, which shifts near the redline.
        let by = if thr < 1.0 { 40.0 } else { 60.0 };
        for x in t.iter().filter(|x| x.1 >= by) {
            assert!(x.2 >= 2, "{name}: gear {} at {:.1} km/h", x.2, x.1);
        }
        // Part and light throttle settle in a gear well below the redline.
        if thr < 1.0 {
            let (_, kmh, g, rpm, _) = *t.last().unwrap();
            assert!(
                rpm < 0.6 * 6500.0,
                "{name}: {rpm} rpm in gear {g} at {kmh} km/h"
            );
        }
        // No hunting: at most two changes more than there are gears.
        assert!(n <= 7, "{name}: {n} gear changes");
        let heat = t.iter().map(|x| x.4).fold(0.0, f32::max);
        if thr < 1.0 {
            // The HUD bar turns red above 0.8.
            assert!(heat < 0.8, "{name}: heat {heat}");
        }
    }
}
