//! FATE-23 acceptance: the spec 06b §2 headless tests on the art pickup.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::physics;
use fate_game::scenarios::{KMH_100, PickupProbe, PickupTest, PickupTestKind, Scenario};
use fate_game::vehicle::Vehicles;
use fate_sim::vehicle::PartKind;

fn run(kind: PickupTestKind) -> (App, PickupProbe, Vec<u64>) {
    let mut s = PickupTest(kind);
    let mut app = App::new();
    s.build(&mut app, 1);
    let mut hashes = Vec::new();
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        if (t + 1) % 60 == 0 {
            hashes.push(physics::state_hash(&app));
        }
    }
    let probe = app.world.resource::<PickupProbe>().clone();
    (app, probe, hashes)
}

fn detached(app: &App, kind: PartKind) -> usize {
    let v = app.world.resource::<Vehicles>();
    v.0[0]
        .assembly
        .parts
        .iter()
        .filter(|p| p.kind == kind && !p.attached)
        .count()
}

/// Straight: 100 km/h is reached, and the truck drifts less than 0.5 m
/// sideways over 500 m with the wheel straight.
#[test]
fn straight() {
    let (_app, p, _) = run(PickupTestKind::Straight);
    let t100 = p
        .first_tick_at_speed(KMH_100)
        .map(|t| (t as f32 - 30.0) / 60.0);
    let start = p.pos[0];
    let i500 = p
        .pos
        .iter()
        .position(|q| start.z - q.z >= 500.0)
        .expect("drove 500 m");
    let drift = (p.pos[i500].x - start.x).abs();
    eprintln!(
        "straight: 0-100 km/h {t100:?} s, 500 m at {:.1} s, drift {drift:.3} m, max joint error {:.2} mm, top speed {:.1} km/h",
        i500 as f32 / 60.0,
        p.max_joint_error() * 1e3,
        p.vel.iter().map(|v| v.length()).fold(0.0, f32::max) * 3.6
    );
    assert!(t100.is_some(), "never reached 100 km/h");
    assert!(drift < 0.5, "drifted {drift} m over 500 m");
    assert!(p.max_joint_error() < 0.02);
}

/// Slalom: no part comes off and no joint opens more than 2 cm.
#[test]
fn slalom() {
    let (app, p, h1) = run(PickupTestKind::Slalom);
    let xs: Vec<f32> = p.pos.iter().map(|q| q.x).collect();
    let (lo, hi) = xs
        .iter()
        .fold((0.0f32, 0.0f32), |(a, b), x| (a.min(*x), b.max(*x)));
    eprintln!(
        "slalom: max joint error {:.2} mm, lateral swing {lo:.1}..{hi:.1} m, distance {:.0} m, attached {}",
        p.max_joint_error() * 1e3,
        -p.pos.last().unwrap().z,
        p.attached.last().unwrap()
    );
    assert!(p.attached.iter().all(|&n| n == 25), "a part came off");
    assert!(
        p.max_joint_error() < 0.02,
        "joint error {}",
        p.max_joint_error()
    );
    assert!(hi - lo > 2.0, "the truck did not weave");
    let v = app.world.resource::<Vehicles>();
    let up = {
        let ph = app.world.resource::<fate_game::physics::Physics>();
        fate_sim::PhysicsWorld::body_state(&ph.world, v.0[0].assembly.root).rot * fate_core::Vec3::Y
    };
    assert!(up.y > 0.9, "rolled: {up:?}");
    let (_, _, h2) = run(PickupTestKind::Slalom);
    assert_eq!(h1, h2, "slalom is not deterministic");
}

/// Jump: dropped from 2 m, the truck settles within 1.5 s of landing.
#[test]
fn jump() {
    let (_app, p, _) = run(PickupTestKind::Jump);
    // Landing: the first tick the frame stops falling fast.
    let falling = p.vel.iter().position(|v| v.y < -3.0).expect("fell");
    let land = falling
        + p.vel[falling..]
            .iter()
            .position(|v| v.y > -0.5)
            .expect("landed");
    let rest_y = p.pos.last().unwrap().y;
    let settled = (land..p.pos.len())
        .find(|&i| {
            (i..p.pos.len()).all(|j| (p.pos[j].y - rest_y).abs() < 0.02 && p.vel[j].y.abs() < 0.1)
        })
        .expect("settled");
    let secs = (settled - land) as f32 / 60.0;
    eprintln!(
        "jump: landed at {:.2} s, settled {secs:.2} s later, max joint error {:.2} mm, attached {}",
        land as f32 / 60.0,
        p.max_joint_error() * 1e3,
        p.attached.last().unwrap()
    );
    assert!(secs <= 1.5, "took {secs} s to settle");
    assert!(p.max_joint_error() < 0.02);
    assert!(p.attached.iter().all(|&n| n == 25));
}

/// Crash: 80 km/h into a wall breaks panels off but never the frame's
/// suspension or internals.
#[test]
fn crash() {
    let (app, p, _) = run(PickupTestKind::Crash);
    let impact = p.vel.iter().map(|v| v.length()).fold(0.0, f32::max);
    let panels = detached(&app, PartKind::Panel);
    let suspension = detached(&app, PartKind::Suspension);
    let wheels = detached(&app, PartKind::Tire);
    eprintln!(
        "crash: impact {:.1} km/h, {panels} panels off, suspension off {suspension}, wheels off {wheels}, engine off {}, max joint error {:.2} mm, final speed {:.1} m/s",
        impact * 3.6,
        detached(&app, PartKind::Engine),
        p.max_joint_error() * 1e3,
        p.vel.last().unwrap().length()
    );
    assert!(
        impact * 3.6 >= 78.0,
        "hit the wall at only {} km/h",
        impact * 3.6
    );
    assert!(panels >= 1, "no panel broke off");
    assert_eq!(suspension + wheels, 0, "running gear came off");
    assert_eq!(detached(&app, PartKind::Engine), 0, "the engine came off");
    assert!(
        p.max_joint_error() < 0.02,
        "joint error {}",
        p.max_joint_error()
    );
}

/// Accel (FATE-24): the stock inline-4 and five-speed reach 100 km/h in
/// 10–12 s and top out at 150–165 km/h.
#[test]
fn accel() {
    let (_app, p, _) = run(PickupTestKind::Accel);
    let t100 = p
        .first_tick_at_speed(KMH_100)
        .map(|t| (t as f32 - 30.0) / 60.0);
    let top = p.vel.iter().map(|v| v.length()).fold(0.0, f32::max) * 3.6;
    eprintln!("accel: 0-100 km/h {t100:?} s, top speed {top:.1} km/h");
    let t100 = t100.expect("never reached 100 km/h");
    assert!((10.0..=12.0).contains(&t100), "0-100 in {t100} s");
    assert!((150.0..=165.0).contains(&top), "top speed {top} km/h");
}
