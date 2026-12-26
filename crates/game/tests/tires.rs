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
