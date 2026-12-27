//! FATE-109 acceptance: every drivable pack vehicle through the pickup's
//! tests (straight drift, slalom, acceleration and top speed in its class
//! band, crash joint error, and the FATE-107 bump course).
//!
//! These run hundreds of thousands of ticks, so they are release-only: CI runs
//! `cargo test --release -p fate-game --test fleet`; in a debug build they are
//! ignored.

use fate_core::{App, CurrentInputs, Tick, Vec3};
use fate_game::content;
use fate_game::scenarios::{
    COURSE_END, HUMP_AT, KERB, PickupProbe, PickupTest, PickupTestKind, Scenario, WASHBOARD,
};
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

fn run(id: &str, kind: PickupTestKind) -> (App, PickupProbe) {
    run_for(id, kind, None)
}

/// [`run`] for `ticks` instead of the scene's default.
fn run_for(id: &str, kind: PickupTestKind, ticks: Option<u32>) -> (App, PickupProbe) {
    let def = content::vehicle(id).expect("vehicle");
    let mut s = PickupTest(kind);
    let mut app = App::new();
    s.build_with(&mut app, 1, None, Some(def));
    for t in 0..ticks.unwrap_or(s.default_ticks()) {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let p = app.world.resource::<PickupProbe>().clone();
    (app, p)
}

fn up(app: &App) -> Vec3 {
    let v = app.world.resource::<Vehicles>();
    let p = app.world.resource::<fate_game::physics::Physics>();
    p.world.body_state(v.0[0].assembly.root).rot * Vec3::Y
}

fn straight(id: &str) {
    let (_app, p) = run(id, PickupTestKind::Straight);
    let s = p.pos[0];
    let i = p
        .pos
        .iter()
        .position(|q| s.z - q.z >= 500.0)
        .expect("drove 500 m");
    let drift = (p.pos[i].x - s.x).abs();
    eprintln!(
        "{id} straight: drift {drift:.3} m, joint error {:.2} mm",
        p.max_joint_error() * 1e3
    );
    assert!(drift <= 0.5, "{id} drifted {drift} m over 500 m");
    assert!(p.max_joint_error() <= 0.02);
}

fn slalom(id: &str) {
    let (app, p) = run(id, PickupTestKind::Slalom);
    let n = p.attached[0];
    let lo = p.pos.iter().map(|q| q.x).fold(f32::MAX, f32::min);
    let hi = p.pos.iter().map(|q| q.x).fold(f32::MIN, f32::max);
    let u = up(&app);
    eprintln!(
        "{id} slalom: weave {:.1} m, joint error {:.2} mm, up {:.2}",
        hi - lo,
        p.max_joint_error() * 1e3,
        u.y
    );
    assert!(p.attached.iter().all(|&a| a == n), "{id}: a part came off");
    assert!(hi - lo > 2.0, "{id} did not weave");
    assert!(u.y > 0.9, "{id} rolled: {u:?}");
    assert!(p.max_joint_error() <= 0.02);
}

fn accel(id: &str) {
    let def = content::vehicle(id).expect("vehicle");
    let t = def.targets.clone().expect("targets");
    let (_app, p) = run(id, PickupTestKind::Accel);
    let to = t.accel_to_kmh / 3.6;
    let time = p
        .vel
        .iter()
        .position(|v| v.length() >= to)
        .map(|i| (i as f32 - 30.0) / 60.0)
        .expect("reached the accel speed");
    // Top speed while still on the road: 3.1 km long, 200 m wide.
    let top = p
        .pos
        .iter()
        .zip(&p.vel)
        .filter(|(q, _)| q.z > -3050.0 && q.x.abs() < 95.0 && q.y > 0.0)
        .map(|(_, v)| v.length())
        .fold(0.0, f32::max)
        * 3.6;
    eprintln!(
        "{id} accel: 0-{} km/h {time:.2} s, top {top:.1} km/h",
        t.accel_to_kmh
    );
    assert!(
        (t.accel_s.0..=t.accel_s.1).contains(&time),
        "{id}: 0-{} in {time} s",
        t.accel_to_kmh
    );
    assert!(
        (t.top_kmh.0..=t.top_kmh.1).contains(&top),
        "{id}: top speed {top} km/h"
    );
}

fn crash(id: &str) {
    let (_app, p) = run(id, PickupTestKind::Crash);
    let peak = p.vel.iter().map(|v| v.length()).fold(0.0, f32::max) * 3.6;
    eprintln!(
        "{id} crash: impact {peak:.1} km/h, joint error {:.2} mm",
        p.max_joint_error() * 1e3
    );
    assert!(peak > 65.0, "{id} hit the wall at only {peak} km/h");
    assert!(p.max_joint_error() <= 0.02, "{id}: joint error");
}

fn dist(p: &PickupProbe, t: usize) -> f32 {
    p.pos[0].z - p.pos[t].z
}

fn bumps(id: &str, kind: PickupTestKind, kmh: u32) {
    bumps_for(id, kind, kmh, None);
}

/// [`bumps`] for `ticks` instead of the scene's default.
fn bumps_for(id: &str, kind: PickupTestKind, kmh: u32, ticks: Option<u32>) {
    let (app, p) = run_for(id, kind, ticks);
    let wheelbase = app.world.resource::<Vehicles>().0[0].steer_geometry.0;
    let on: Vec<usize> = (0..p.pos.len())
        .filter(|&t| (HUMP_AT - 10.0..COURSE_END + 10.0).contains(&dist(&p, t)))
        .collect();
    assert!(
        dist(&p, p.pos.len() - 1) > COURSE_END + 10.0,
        "{id} {kmh}: did not finish the course"
    );
    let n = p.wheels[0].len();
    let contact: Vec<f32> = (0..n)
        .map(|k| on.iter().filter(|&&t| p.wheels[t][k].contact).count() as f32 / on.len() as f32)
        .collect();
    let mut hard = 0;
    for w in &p.wheels {
        for s in w {
            if s.susp.arm_angle.abs() >= 0.345 && !(s.susp.bump_stop || s.susp.droop_stop) {
                hard += 1;
            }
        }
    }
    // Settling after the kerb (the hardest single input): pitch and roll
    // rates over 0.1 s under 3°/s within 1 s of the rear axle clearing it.
    let exit = KERB.1 + wheelbase + 1.0;
    let t1 = (0..p.pos.len())
        .find(|&t| dist(&p, t) >= exit)
        .expect("passed the kerb");
    let end = (t1..p.pos.len() - 6)
        .find(|&t| dist(&p, t) >= WASHBOARD.0 - 3.0 || t >= t1 + 120)
        .unwrap_or(p.pos.len() - 6);
    let mut last_bad = t1;
    for t in t1..end {
        let rate = |v: &[f32]| ((v[t + 6] - v[t]) * 10.0).abs().to_degrees();
        if rate(&p.roll) > 3.0 || rate(&p.pitch) > 3.0 {
            last_bad = t + 1;
        }
    }
    let settle = (last_bad - t1) as f32 / 60.0;
    let err = p.max_joint_error();
    eprintln!(
        "{id} bumps {kmh}: contact {} %, joint error {:.2} mm, hard-limit ticks {hard}, kerb settle {settle:.2} s",
        contact
            .iter()
            .map(|c| format!("{:.1}", c * 100.0))
            .collect::<Vec<_>>()
            .join("/"),
        err * 1e3
    );
    // 95% on every wheel, the kerb-side ones on the 90 km/h kerb strike
    // too, now the tyres have their own spring (FATE-113; 93% before).
    for (k, c) in contact.iter().enumerate() {
        assert!(
            *c >= 0.95,
            "{id} {kmh}: wheel {k} in contact {c}, below 0.95"
        );
    }
    assert!(err <= 0.02, "{id} {kmh}: joint error {err}");
    assert_eq!(hard, 0, "{id} {kmh}: bottomed without an end stop");
    assert!(settle <= 1.0, "{id} {kmh}: settled in {settle} s");
}

macro_rules! fleet {
    ($($m:ident => $id:literal),* $(,)?) => {
        $(
            mod $m {
                #[test]
                #[cfg_attr(debug_assertions, ignore = "release only")]
                fn straight() { super::straight($id) }
                #[test]
                #[cfg_attr(debug_assertions, ignore = "release only")]
                fn slalom() { super::slalom($id) }
                #[test]
                #[cfg_attr(debug_assertions, ignore = "release only")]
                fn accel() { super::accel($id) }
                #[test]
                #[cfg_attr(debug_assertions, ignore = "release only")]
                fn crash() { super::crash($id) }
                #[test]
                #[cfg_attr(debug_assertions, ignore = "release only")]
                fn bumps_30() { super::bumps($id, super::PickupTestKind::Bumps30, 30) }
                #[test]
                #[cfg_attr(debug_assertions, ignore = "release only")]
                fn bumps_60() { super::bumps($id, super::PickupTestKind::Bumps60, 60) }
                #[test]
                #[cfg_attr(debug_assertions, ignore = "release only")]
                fn bumps_90() { super::bumps($id, super::PickupTestKind::Bumps90, 90) }
            }
        )*
    };
}

fleet! {
    sedan => "vehicle.sedan",
    police_sedan => "vehicle.police_sedan",
    panel_van => "vehicle.panel_van",
    ambulance => "vehicle.ambulance",
    armoured_van => "vehicle.armoured_van",
    armoured_car => "vehicle.armoured_car",
    cab_truck => "vehicle.cab_truck",
    box_truck => "vehicle.box_truck",
    city_bus => "vehicle.city_bus",
    semi_tractor => "vehicle.semi_tractor",
}

/// The K-51 crane (FATE-125) on its tyre springs: the 95% bump-course
/// contact bar, flat out. Its top speed is about 112 km/h, but from the
/// course's standing start it reaches only about 69 km/h at the hump and
/// 85 km/h at the potholes, so it gets 1,000 more ticks to finish.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn crane_bumps_flat_out() {
    let (_, p) = run_for("vehicle.crane_k51", PickupTestKind::Bumps90, Some(3600));
    let at = |d: f32| {
        let t = (0..p.pos.len())
            .find(|&t| p.pos[0].z - p.pos[t].z >= d)
            .expect("reached");
        p.vel[t].length() * 3.6
    };
    eprintln!(
        "vehicle.crane_k51 flat out: {:.0} km/h at the hump, {:.0} at the kerb, {:.0} at the last pothole",
        at(HUMP_AT),
        at(KERB.0),
        at(COURSE_END - 80.0)
    );
    bumps_for("vehicle.crane_k51", PickupTestKind::Bumps90, 90, Some(3600));
}
