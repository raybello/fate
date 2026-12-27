//! Playtest finding 11: W while rolling backwards brakes the truck to a
//! stop and then engages first. Before the fix the gearbox kept reverse and
//! the throttle sped the truck up backwards, to about 50 km/h.
//!
//! Release-only: `cargo test --release -p fate-game --test direction_change`.

use fate_core::{App, CurrentInputs, InputFrame};
use fate_game::physics::Physics;
use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

/// Reverse for this many ticks (3 s), then full W.
const REVERSE: u32 = 210;

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn w_while_rolling_backwards_brakes_then_drives_forward() {
    let mut s = PickupTest(PickupTestKind::Straight);
    let mut app = App::new();
    s.build(&mut app, 1);
    // (tick, forward speed m/s, gear)
    let mut trace = Vec::new();
    for t in 0..REVERSE + 420 {
        let throttle = match t {
            0..30 => 0.0,
            30..REVERSE => -1.0,
            _ => 1.0,
        };
        let f = InputFrame {
            throttle: InputFrame::axis(throttle),
            ..Default::default()
        };
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
        let v = &app.world.resource::<Vehicles>().0[0];
        let b = app
            .world
            .resource::<Physics>()
            .world
            .body_state(v.assembly.root);
        let fwd = b.lin_vel.dot(b.rot * fate_core::Vec3::NEG_Z);
        trace.push((t, fwd, v.drive_telemetry.gear));
    }
    for (t, v, g) in trace.iter().step_by(15) {
        eprintln!(
            "direction: t {:.2} s, forward {v:.2} m/s, gear {g}",
            *t as f32 / 60.0
        );
    }
    let at_w = trace[REVERSE as usize - 1].1;
    assert!(at_w < -2.0, "reversing at {at_w} m/s when W is pressed");
    let after = &trace[REVERSE as usize..];
    // Braking: never faster backwards than when W was pressed, give or take
    // the tick the press lands in (the brake acts from the next step).
    let worst = after.iter().map(|x| x.1).fold(f32::MAX, f32::min);
    assert!(worst >= at_w - 0.2, "sped up backwards to {worst} m/s");
    // Stopped within 2 s, then in first and driving forward.
    let stop = after
        .iter()
        .position(|x| x.1 > -0.2)
        .expect("never stopped");
    assert!(stop < 120, "took {} s to stop", stop as f32 / 60.0);
    let (_, end, gear) = *trace.last().unwrap();
    assert!(gear >= 1, "gear {gear} after W");
    assert!(end > 5.0, "only {end} m/s forward after W");
}
