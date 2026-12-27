//! FATE-109: the cab truck carrying the box body on a fixed, breakable
//! coupling. It stays on through a stop in a curve and comes off in a wall
//! crash. Release-only: `cargo test --release -p fate-game --test box_rig`.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{BoxRigTest, RigProbe, RigTestKind, Scenario};

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_box_body_rides_the_cab_truck_through_a_stop() {
    let (_app, p) = run_box(RigTestKind::Brake);
    let err = p.joint_error.iter().copied().fold(0.0, f32::max);
    let gap = p.hitch_gap.iter().copied().fold(0.0, f32::max);
    eprintln!(
        "box body stop: joint error {:.2} mm, body gap {:.2} mm",
        err * 1e3,
        gap * 1e3
    );
    assert!(p.coupled.iter().all(|c| *c), "the body came off");
    assert!(err <= 0.02 && gap <= 0.02, "joint error {err}, gap {gap}");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_wall_crash_throws_the_box_body_off() {
    let (_app, p) = run_box(RigTestKind::Crash);
    let broke = p
        .coupled
        .iter()
        .position(|c| !c)
        .expect("the body came off");
    let before = p.speed[..broke].iter().copied().fold(0.0, f32::max) * 3.6;
    eprintln!("box body crash: came off at tick {broke}, from {before:.1} km/h");
    assert!(before > 65.0, "came off before the crash, at {before} km/h");
}

fn run_box(kind: RigTestKind) -> (App, RigProbe) {
    let mut s = BoxRigTest(kind);
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let p = app.world.resource::<RigProbe>().clone();
    (app, p)
}
