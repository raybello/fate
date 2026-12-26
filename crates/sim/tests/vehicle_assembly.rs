//! FATE-22 acceptance: every data file loads, both pickups assemble with the
//! 06a §4 body and joint counts, `detach` makes debris, and a dropped pickup
//! settles with joint error under 1 cm.

#![cfg(feature = "rapier")]

use std::path::{Path, PathBuf};
use std::time::Instant;

use fate_sim::vehicle::*;
use fate_sim::*;
use glam::{Quat, Vec3};

fn root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn library() -> PartLibrary {
    PartLibrary::load_dir(&root()).expect("load data/parts")
}

fn vehicle(name: &str) -> VehicleDef {
    let path = root().join("data/vehicles").join(name);
    VehicleDef::parse(&std::fs::read_to_string(&path).expect("read"), name).expect("parse")
}

fn ground(w: &mut RapierWorld) {
    let g = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, -0.5, 0.0),
        ..Default::default()
    });
    let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(100.0, 0.5, 100.0)));
    c.friction = 1.0;
    c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
    w.add_collider(g, &c);
}

#[test]
fn every_data_file_loads_and_every_vehicle_resolves() {
    let lib = library();
    assert!(lib.parts.len() >= 20, "{} parts", lib.parts.len());
    let dir = root().join("data/vehicles");
    let mut names: Vec<_> = std::fs::read_dir(&dir)
        .expect("dir")
        .filter_map(Result::ok)
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .filter(|n| n.ends_with(".ron"))
        .collect();
    names.sort();
    assert!(names.len() >= 2);
    let mut lib = lib;
    for n in &names {
        let v = vehicle(n);
        lib.load_models(&root(), v.model.as_deref())
            .expect("models");
        let mut w = RapierWorld::new();
        assemble(&mut w, &v, &lib, Isometry::IDENTITY).unwrap_or_else(|e| panic!("{n}: {e}"));
    }
}

#[test]
fn an_unknown_field_fails() {
    let text = std::fs::read_to_string(root().join("data/parts/panel_hood.ron")).expect("read");
    let bad = text.replace("perk_slots: 0,", "perk_slots: 0, sparkle: true,");
    assert!(PartDef::parse(&bad, "panel_hood.ron").is_err());
    let v = std::fs::read_to_string(root().join("data/vehicles/pickup_4x4.ron")).expect("read");
    let bad = v.replace("class: Pickup4x4,", "class: Pickup4x4, colour: 1,");
    assert!(VehicleDef::parse(&bad, "pickup_4x4.ron").is_err());
}

#[test]
fn the_primitive_pickup_has_25_bodies_and_the_expected_joints() {
    let lib = library();
    let mut w = RapierWorld::new();
    let t0 = Instant::now();
    let v =
        assemble(&mut w, &vehicle("pickup_4x4.ron"), &lib, Isometry::IDENTITY).expect("assemble");
    let dt = t0.elapsed();
    eprintln!("assemble: {:.3} ms", dt.as_secs_f64() * 1e3);
    assert_eq!(v.body_count(), 25);
    assert_eq!(v.joints.len(), 28, "24 mounts + 4 springs");
    assert_eq!(v.joints.iter().filter(|j| !j.rigid).count(), 4, "4 springs");
    assert_eq!(v.joints.iter().filter(|j| j.child.is_some()).count(), 24);
    // Every part but the frame has a parent joint.
    assert!(
        v.parts
            .iter()
            .skip(1)
            .all(|p| p.joint.is_some() && p.parent.is_some())
    );
    // Wheels in order, on their sides.
    for (i, wr) in v.wheels.iter().enumerate() {
        let p = &v.parts[wr.part];
        assert_eq!(p.suffix, ["fl", "fr", "rl", "rr"][i]);
        let x = p.pose_vs.pos.x;
        assert!(
            if i % 2 == 0 { x < -1.0 } else { x > 1.0 },
            "wheel {i} at x {x}"
        );
        assert!((wr.radius - 0.375).abs() < 1e-6);
    }
    assert!(v.max_mass_ratio <= 60.0, "mass ratio {}", v.max_mass_ratio);
    assert!(
        (v.attached_mass() - 1_503.0).abs() < 1.0,
        "{}",
        v.attached_mass()
    );
    assert!(dt.as_secs_f64() < 0.05, "assemble took {dt:?}");
}

#[test]
fn the_art_pickup_assembles_from_the_glb() {
    let mut lib = library();
    let def = vehicle("pickup_4x4_art.ron");
    lib.load_models(&root(), def.model.as_deref())
        .expect("models");
    let mut w = RapierWorld::new();
    let v = assemble(&mut w, &def, &lib, Isometry::IDENTITY).expect("assemble");
    assert_eq!(v.body_count(), 25);
    assert_eq!(v.joints.len(), 28);
    let frame = &v.parts[0];
    assert_eq!(frame.shapes.len(), 2, "two frame hulls");
    assert!(
        frame
            .shapes
            .iter()
            .all(|(s, _)| matches!(s, Shape::ConvexHull(p) if p.len() <= 64))
    );
    // Wheels sit at the model's wheel nodes.
    let fl = &v.parts[v.wheels[0].part];
    assert!((fl.pose_vs.pos - Vec3::new(-0.878, 0.374, -1.541)).length() < 0.002);
    assert_eq!(
        fl.visual.as_ref().map(|(_, n)| n.as_str()),
        Some("wheel_fl")
    );
    assert!(v.max_mass_ratio <= 60.0, "mass ratio {}", v.max_mass_ratio);
}

fn settle(def: &str, lift: f32) -> (f32, f32) {
    let mut lib = library();
    let def = vehicle(def);
    lib.load_models(&root(), def.model.as_deref())
        .expect("models");
    let mut w = RapierWorld::new();
    ground(&mut w);
    let at = Isometry {
        pos: Vec3::new(0.0, lift, 0.0),
        rot: Quat::IDENTITY,
    };
    let v = assemble(&mut w, &def, &lib, at).expect("assemble");
    let cfg = StepConfig::default();
    let mut ev = Vec::new();
    let mut late_max = 0.0f32;
    for tick in 0..300 {
        w.step(&cfg, &mut ev);
        if tick >= 240 {
            late_max = late_max.max(v.joint_error(&w));
        }
    }
    let broken = ev
        .iter()
        .filter(|e| matches!(e, PhysicsEvent::JointBroken { .. }))
        .count();
    assert_eq!(broken, 0, "joints broke during the drop");
    (late_max, w.body_state(v.root).pos.y)
}

#[test]
fn a_dropped_primitive_pickup_settles_with_joint_error_under_1_cm() {
    let (err, y) = settle("pickup_4x4.ron", 1.0);
    eprintln!("primitive: joint error {:.2} mm, frame y {y:.3}", err * 1e3);
    assert!(err < 0.01, "joint error {err} m");
    assert!(y > 0.3 && y < 1.2, "frame at {y}");
}

#[test]
fn a_dropped_art_pickup_settles_with_joint_error_under_1_cm() {
    let (err, y) = settle("pickup_4x4_art.ron", 1.0);
    eprintln!("art: joint error {:.2} mm, frame y {y:.3}", err * 1e3);
    assert!(err < 0.01, "joint error {err} m");
    assert!(y > 0.3 && y < 2.2, "frame at {y}");
}

#[test]
fn detach_removes_the_joint_and_returns_debris() {
    let lib = library();
    let mut w = RapierWorld::new();
    let mut v =
        assemble(&mut w, &vehicle("pickup_4x4.ron"), &lib, Isometry::IDENTITY).expect("assemble");
    let hood = v.find("panel.hood", "").expect("hood");
    let old_body = v.parts[hood].body;
    let old_joint = v.parts[hood].joint.expect("joint");
    let d = detach(&mut w, &mut v, hood).expect("detach");
    assert!(!w.body_exists(old_body));
    assert!(!w.joint_exists(old_joint));
    assert!(w.body_exists(d.body));
    assert!(d.carried.is_empty());
    assert!(!v.parts[hood].attached);
    assert_eq!(v.parts[hood].joint, None);
    // Debris collides as debris.
    assert!(detach(&mut w, &mut v, hood).is_err(), "already off");
    assert!(detach(&mut w, &mut v, 0).is_err(), "frame stays");

    // The bed takes its weapon mount with it.
    let bed = v.find("bed.pickup_std", "").expect("bed");
    let mount = v.find("mount.heavy_bed", "").expect("mount");
    let d = detach(&mut w, &mut v, bed).expect("detach bed");
    assert_eq!(d.carried.len(), 1);
    assert_eq!(d.carried[0].0, mount);
    assert!(!v.parts[mount].attached);
    let mass = v.attached_mass();
    assert!(
        (mass - (1_503.0 - 25.0 - 90.0 - 30.0)).abs() < 1.0,
        "{mass}"
    );
}

#[test]
fn loading_all_parts_is_fast() {
    let t0 = Instant::now();
    let lib = library();
    let dt = t0.elapsed();
    eprintln!(
        "load {} parts + models: {:.2} ms",
        lib.parts.len(),
        dt.as_secs_f64() * 1e3
    );
    assert!(dt.as_secs_f64() < 1.0, "load took {dt:?}");
}
