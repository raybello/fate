//! FATE-25 acceptance: the spec 06b §4 tyre tests on the art pickup.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{
    BRAKE_TICK, KMH_100, MUD_HILL_TOP, PickupProbe, PickupTest, PickupTestKind, Scenario,
};

fn run(kind: PickupTestKind) -> PickupProbe {
    let mut s = PickupTest(kind);
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app.world.resource::<PickupProbe>().clone()
}

/// Skidpad: steady-state lateral acceleration with street tyres on asphalt
/// is 0.8–0.95 g. Lateral acceleration is the frame's acceleration
/// perpendicular to its velocity, averaged over 1 s.
#[test]
fn skidpad() {
    let p = run(PickupTestKind::Skidpad);
    // Acceleration perpendicular to the velocity, from central differences.
    let mut a = vec![0.0f32; p.vel.len()];
    for i in 1..p.vel.len() - 1 {
        let acc = (p.vel[i + 1] - p.vel[i - 1]) * 30.0;
        let v = p.vel[i].normalize_or_zero();
        a[i] = (acc - v * acc.dot(v)).length();
    }
    let mut best = 0.0f32;
    let mut at = 0;
    for i in 60..a.len() {
        let mean = a[i - 60..i].iter().sum::<f32>() / 60.0;
        if mean > best {
            best = mean;
            at = i;
        }
    }
    let g = best / 9.81;
    eprintln!(
        "skidpad: peak {g:.3} g at {:.1} s, {:.1} km/h",
        at as f32 / 60.0,
        p.vel[at].length() * 3.6
    );
    assert!((0.8..=0.95).contains(&g), "lateral {g} g");
    // No breakaway: it stays on the pad, under the governor's 30 m/s.
    let top = p.vel.iter().map(|v| v.length()).fold(0.0, f32::max);
    assert!(top < 31.0, "broke away: {top} m/s");
    assert!(p.pos.iter().all(|q| q.y > -0.5), "left the pad");
}

/// Braking from 100 km/h to rest takes 38–45 m on asphalt.
#[test]
fn braking() {
    let p = run(PickupTestKind::Braking);
    let b = BRAKE_TICK as usize;
    let v0 = p.vel[b].length();
    let start = b + p.vel[b..]
        .iter()
        .position(|v| v.length() <= KMH_100)
        .expect("slowed");
    let stop = start
        + p.vel[start..]
            .iter()
            .position(|v| v.length() < 0.1)
            .expect("stopped");
    let dist = p.pos[start].distance(p.pos[stop]);
    eprintln!(
        "braking: from {:.1} km/h; 100-0 km/h in {dist:.1} m and {:.2} s, max joint error {:.1} mm",
        v0 * 3.6,
        (stop - start) as f32 / 60.0,
        p.max_joint_error() * 1e3
    );
    assert!(v0 >= KMH_100, "only {} km/h before braking", v0 * 3.6);
    assert!((38.0..=45.0).contains(&dist), "stopped in {dist} m");
}

/// Mud tyres climb the 25° mud hill; street tyres do not.
#[test]
fn mud_hill() {
    let top = |p: &PickupProbe| p.pos.iter().map(|q| q.y).fold(f32::MIN, f32::max);
    let mud = top(&run(PickupTestKind::MudHillMud));
    let street = top(&run(PickupTestKind::MudHillStreet));
    eprintln!(
        "mud hill: mud tyres reach {mud:.1} m, street tyres {street:.1} m (top {MUD_HILL_TOP} m)"
    );
    assert!(mud >= MUD_HILL_TOP - 1.0, "mud tyres stalled at {mud} m");
    assert!(
        street < MUD_HILL_TOP * 0.5,
        "street tyres reached {street} m"
    );
}

/// Parked with the brakes on, on a 20° slope, the truck creeps less than
/// 1 cm in 60 s (measured after a 2 s settle).
#[test]
fn parked_on_a_slope() {
    let p = run(PickupTestKind::Parked);
    let creep = p.pos[120].distance(*p.pos.last().unwrap());
    eprintln!("parked: creep {:.2} mm in 60 s", creep * 1e3);
    assert!(creep < 0.01, "crept {creep} m");
}

/// Drives the art pickup to 50 km/h on flat asphalt, then holds steer 0.25
/// with the handbrake or the full foot brake for 3 s. Returns the yaw change
/// and the largest body slip (the angle between heading and velocity) while
/// faster than 3 m/s, in degrees, and the loaded front-left tyre's lowest
/// slip ratio above 5 m/s.
fn lock_in_a_turn(handbrake: bool) -> (f32, f32, f32) {
    use fate_core::{InputFrame, Quat, Vec3};
    use fate_game::physics::Physics;
    use fate_game::vehicle::{BUTTON_HANDBRAKE, Vehicles};
    use fate_sim::PhysicsWorld;
    let yaw = |q: Quat| {
        let f = q * Vec3::NEG_Z;
        libm::atan2f(f.x, -f.z).to_degrees()
    };
    let wrap = |mut d: f32| {
        while d > 180.0 {
            d -= 360.0;
        }
        while d < -180.0 {
            d += 360.0;
        }
        d
    };
    let mut s = PickupTest(PickupTestKind::Straight);
    let mut app = App::new();
    s.build(&mut app, 1);
    let state = |app: &App| {
        let v = &app.world.resource::<Vehicles>().0[0];
        app.world
            .resource::<Physics>()
            .world
            .body_state(v.assembly.root)
    };
    let mut t = 0;
    while state(&app).lin_vel.length() < 50.0 / 3.6 {
        app.world.insert_resource(CurrentInputs(vec![InputFrame {
            throttle: InputFrame::axis(1.0),
            ..Default::default()
        }]));
        app.step_ticks(1);
        t += 1;
        assert!(t < 1200, "never reached 50 km/h");
    }
    let yaw0 = yaw(state(&app).rot);
    let (mut min_kappa, mut slip) = (0.0f32, 0.0f32);
    for _ in 0..180 {
        app.world.insert_resource(CurrentInputs(vec![InputFrame {
            steer: InputFrame::axis(0.25),
            brake: if handbrake { 0 } else { 255 },
            buttons: if handbrake { BUTTON_HANDBRAKE } else { 0 },
            ..Default::default()
        }]));
        app.step_ticks(1);
        let st = state(&app);
        let v = st.lin_vel;
        if v.length() > 3.0 {
            let travel = libm::atan2f(v.x, -v.z).to_degrees();
            slip = slip.max(wrap(yaw(st.rot) - travel).abs());
        }
        if v.length() > 5.0 {
            let k = app.world.resource::<Vehicles>().0[0].tires[0]
                .telemetry
                .kappa;
            min_kappa = min_kappa.min(k);
        }
    }
    (wrap(yaw(state(&app).rot) - yaw0).abs(), slip, min_kappa)
}

/// FATE-121: the handbrake locks the rear wheels in a 50 km/h turn; the
/// locked tyres slide (almost no side force), so the back swings out: the
/// body slips more than 30° from its path (a handbrake turn).
#[test]
fn locked_rears_spin_the_pickup_in_a_turn() {
    let (turned, slip, _) = lock_in_a_turn(true);
    eprintln!("handbrake in a 50 km/h turn: turned {turned:.1}°, body slip up to {slip:.1}°");
    assert!(slip > 30.0, "body slip only {slip}°");
}

/// FATE-121: the foot brake works like ABS, so a full pedal in a 50 km/h
/// turn keeps the loaded front wheel rolling above 5 m/s and the pickup on
/// its path (body slip under 10°) while it follows the steering.
#[test]
fn full_foot_brake_in_a_turn_keeps_steering() {
    let (turned, slip, kappa) = lock_in_a_turn(false);
    eprintln!(
        "foot brake in a 50 km/h turn: turned {turned:.1}°, body slip up to {slip:.1}°, loaded front κ ≥ {kappa:.2}"
    );
    assert!(kappa > -0.9, "the loaded front locked (κ {kappa})");
    assert!(slip < 10.0, "body slip {slip}° on the foot brake");
}
