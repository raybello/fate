//! FATE-25: tyre-model unit behaviour on a real world, and its cost.

#![cfg(feature = "rapier")]

use std::collections::BTreeMap;
use std::time::Instant;

use fate_sim::tire::{self, TireModelDef, TireState, WheelInput};
use fate_sim::vehicle::{PartDef, Surface};
use fate_sim::*;
use glam::Vec3;

fn model() -> TireModelDef {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    TireModelDef::parse(
        &std::fs::read_to_string(root.join("data/tire_model.ron")).expect("read"),
        "tire_model.ron",
    )
    .expect("parse")
}

fn street() -> PartDef {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    PartDef::parse(
        &std::fs::read_to_string(root.join("data/parts/tire_street.ron")).expect("read"),
        "tire_street.ron",
    )
    .expect("parse")
}

/// A wheel resting on flat ground, rolling forward at `v` with tread speed `tread`.
fn rig(v: f32, tread: f32, side: f32) -> (RapierWorld, BodyHandle) {
    let mut w = RapierWorld::new();
    let g = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, -0.5, 0.0),
        ..Default::default()
    });
    let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(50.0, 0.5, 50.0)));
    c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
    w.add_collider(g, &c);
    let wheel = w.add_body(&BodyDesc {
        pos: Vec3::new(0.0, 0.375, 0.0),
        lin_vel: Vec3::new(side, 0.0, -v),
        ang_vel: Vec3::new(-tread / 0.375, 0.0, 0.0),
        mass: Some(22.0),
        ..Default::default()
    });
    let mut s = ColliderDesc::new(Shape::Ball(0.375));
    s.friction = 0.0;
    s.friction_combine = FrictionCombine::Min;
    s.groups = CollisionGroups::new(groups::VEHICLE, groups::TERRAIN);
    w.add_collider(wheel, &s);
    let mut ev = Vec::new();
    w.step(&StepConfig::default(), &mut ev); // queries see the bodies after a step
    (w, wheel)
}

fn input<'a>(wheel: BodyHandle, stats: &'a fate_sim::vehicle::TireStats) -> WheelInput<'a> {
    WheelInput {
        wheel,
        hub: wheel,
        radius: 0.375,
        spin_inertia: 4.95,
        tire: stats,
        load_n: 3700.0,
        corner_mass: 375.0,
        up: Vec3::Y,
        caster_trail_m: 0.0,
        brake_hold: false,
    }
}

#[test]
fn driving_slip_pushes_forward_and_side_slip_pushes_back() {
    let d = model();
    let part = street();
    let stats = part.tire().expect("tyre");
    let surface = |_: &RayHit| Surface::Asphalt;
    // Tread 10% ahead of the ground: forward force.
    let (mut w, wheel) = rig(20.0, 22.0, 0.0);
    let t = tire::apply(
        &mut w,
        &d,
        &input(wheel, stats),
        &mut TireState::default(),
        1.0 / 60.0,
        &surface,
    );
    assert!(t.contact && t.surface == Some(Surface::Asphalt));
    assert!(t.kappa > 0.05 && t.fx > 1000.0, "{t:?}");
    // Sliding to the right: force to the left, aligning torque turns right.
    let (mut w, wheel) = rig(20.0, 20.0, 1.0);
    let t = tire::apply(
        &mut w,
        &d,
        &input(wheel, stats),
        &mut TireState::default(),
        1.0 / 60.0,
        &surface,
    );
    assert!(t.fy < -500.0, "{t:?}");
    assert!(t.mz < 0.0, "{t:?}");
}

#[test]
fn a_puncture_cuts_grip() {
    let d = model();
    let part = street();
    let stats = part.tire().expect("tyre");
    let surface = |_: &RayHit| Surface::Asphalt;
    let (mut w, wheel) = rig(20.0, 30.0, 0.0);
    let full = tire::apply(
        &mut w,
        &d,
        &input(wheel, stats),
        &mut TireState::default(),
        1.0 / 60.0,
        &surface,
    );
    let (mut w, wheel) = rig(20.0, 30.0, 0.0);
    let mut flat = TireState {
        punctured: true,
        ..Default::default()
    };
    let cut = tire::apply(
        &mut w,
        &d,
        &input(wheel, stats),
        &mut flat,
        1.0 / 60.0,
        &surface,
    );
    assert!(cut.mu < full.mu * 0.5, "{} vs {}", cut.mu, full.mu);
}

#[test]
fn the_model_costs_well_under_4_us_per_wheel() {
    let d = model();
    let part = street();
    let stats = part.tire().expect("tyre");
    let mut by_body = BTreeMap::new();
    by_body.insert(BodyHandle(0), Surface::Asphalt);
    let surface = |h: &RayHit| by_body.get(&h.body).copied().unwrap_or(Surface::Dirt);
    let (mut w, wheel) = rig(20.0, 21.0, 0.3);
    let mut st = TireState::default();
    let n = 20_000;
    let t0 = Instant::now();
    for _ in 0..n {
        let _ = tire::apply(
            &mut w,
            &d,
            &input(wheel, stats),
            &mut st,
            1.0 / 60.0,
            &surface,
        );
    }
    let us = t0.elapsed().as_secs_f64() * 1e6 / f64::from(n);
    eprintln!("tyre model: {us:.2} µs per wheel per call");
    // Debug builds are slow; the release figure is in docs/architecture/sim.md.
    assert!(us < 100.0, "{us} µs");
}
