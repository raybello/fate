//! FATE-109: the semi and its trailer. The coupling follows the tractor
//! through a full-lock turn, holds through a balanced stop in a curve, and
//! breaks in a wall crash, after which the trailer's spring brakes stop it.
//! The classic jackknife (FATE-121): at 70 km/h in a curve, the tractor's
//! handbrake locks its drive axles with the trailer unbraked, and the
//! trailer folds the rig.
//!
//! Release-only, like the fleet tests: `cargo test --release -p fate-game --test rig`.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::physics::Physics;
use fate_game::scenarios::{RIG_BRAKE_AT, RigProbe, RigShow, RigTest, RigTestKind, Scenario};
use fate_game::tow::{self, Couplings};
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

fn run(kind: RigTestKind) -> (App, RigProbe) {
    let mut s = RigTest(kind);
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let p = app.world.resource::<RigProbe>().clone();
    (app, p)
}

/// The largest articulation change after the brake goes on, rad.
fn fold(p: &RigProbe) -> f32 {
    let at = RIG_BRAKE_AT as usize - 1;
    let onset = p.articulation[at];
    p.articulation[at..]
        .iter()
        .map(|a| (a - onset).abs())
        .fold(0.0, f32::max)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_trailer_follows_through_a_full_lock_turn() {
    let mut s = RigShow;
    let mut app = App::new();
    s.build(&mut app, 1);
    let (mut art, mut err, mut gap) = (0.0_f32, 0.0_f32, 0.0_f32);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        let c = app.world.resource::<Couplings>().0[0].clone();
        art = art.max(
            tow::articulation(&app.world, &c)
                .expect("both vehicles")
                .abs(),
        );
        let p = app.world.resource::<Physics>();
        let v = app.world.resource::<Vehicles>();
        assert!(
            p.world.joint_exists(c.joint),
            "the coupling broke at tick {t}"
        );
        for e in &v.0 {
            err = err.max(e.assembly.joint_error(&p.world));
        }
        let (i, local, def) = v.0[0].hitch.clone().expect("hitch");
        let a = p.world.body_state(v.0[0].assembly.parts[i].body);
        let b = p.world.body_state(v.0[1].assembly.root);
        let k = v.0[1].kingpin.expect("kingpin");
        gap = gap.max((a.pos + a.rot * local.pos).distance(b.pos + b.rot * k.pos));
        assert!(
            art <= def.yaw_limit_rad + 0.02,
            "past the hitch limit: {art}"
        );
    }
    eprintln!(
        "rig turn: articulation up to {:.1}°, joint error {:.2} mm, hitch gap {:.2} mm",
        art.to_degrees(),
        err * 1e3,
        gap * 1e3
    );
    assert!(art > 35f32.to_radians(), "the trailer barely swung: {art}");
    assert!(err <= 0.02, "joint error {err}");
    assert!(gap <= 0.02, "hitch gap {gap}");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_wall_crash_breaks_the_coupling() {
    let (_app, p) = run(RigTestKind::Crash);
    let broke = p
        .coupled
        .iter()
        .position(|c| !c)
        .expect("the coupling broke");
    let before = p.speed[..broke].iter().copied().fold(0.0, f32::max) * 3.6;
    // Spring brakes: the trailer stops once loose (the tractor is at the wall).
    eprintln!("rig crash: coupling broke at tick {broke}, from {before:.1} km/h");
    assert!(before > 65.0, "broke before the crash, at {before} km/h");
    assert!(
        p.coupled[broke..].iter().all(|c| !c),
        "the coupling came back"
    );
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_balanced_stop_in_a_curve_stays_straight() {
    let (_app, p) = run(RigTestKind::Brake);
    let f = fold(&p);
    let err = p.joint_error.iter().copied().fold(0.0, f32::max);
    eprintln!(
        "rig balanced stop: articulation moved {:.1}°, joint error {:.2} mm",
        f.to_degrees(),
        err * 1e3
    );
    assert!(p.coupled.iter().all(|c| *c), "the coupling broke");
    assert!(f <= 10f32.to_radians(), "folded {f} rad");
    assert!(err <= 0.02, "joint error {err}");
    assert!(*p.speed.last().expect("ran") < 0.5, "did not stop");
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn an_under_braked_trailer_jackknifes_the_rig() {
    let (_app, p) = run(RigTestKind::Jackknife);
    let f = fold(&p);
    eprintln!("rig jackknife: articulation moved {:.1}°", f.to_degrees());
    // Folded on the coupling: a broken one would read any angle at all.
    assert!(p.coupled.iter().all(|c| *c), "the coupling broke");
    assert!(f > 15f32.to_radians(), "folded only {f} rad");
}
