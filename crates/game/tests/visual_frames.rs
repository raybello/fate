//! FATE-37 (the stacked pickups at spawn): every part drawn from a node of
//! its vehicle's own model is drawn against the part's pose. FATE-107's wheel
//! alignment turned the wheels' poses but not their visual frames, so the
//! clients took each aligned wheel for a part with its own glb (FATE-49) and
//! drew the whole vehicle model at every wheel: five pickups in a pile.

use fate_core::App;
use fate_game::{content, garage, physics, vehicle};
use fate_sim::Isometry;
use fate_sim::vehicle::VehicleDef;

/// Every `data/vehicles` file, spawned on its own.
fn each_vehicle(mut f: impl FnMut(&VehicleDef, &vehicle::VehicleEntry)) {
    for (path, text) in content::VEHICLES {
        let def = VehicleDef::parse(text, path).expect("parses");
        let mut app = App::new();
        physics::install(&mut app);
        vehicle::install(&mut app);
        let Ok(_) = vehicle::spawn_vehicle(
            &mut app,
            &def,
            garage::library(),
            Isometry::from_pos(fate_core::Vec3::new(0.0, 2.0, 0.0)),
        ) else {
            continue;
        };
        let v = app
            .world
            .resource::<vehicle::Vehicles>()
            .0
            .last()
            .expect("spawned");
        f(&def, v);
    }
}

#[test]
fn a_node_of_the_vehicle_model_is_drawn_against_its_part_pose() {
    let mut checked = 0;
    each_vehicle(|def, v| {
        for p in &v.assembly.parts {
            let Some((path, node)) = &p.visual else {
                continue;
            };
            if def.model.as_deref() != Some(path.as_str()) {
                continue;
            }
            assert_eq!(
                p.visual_frame, p.pose_vs,
                "{}: {}{} ({node}) is drawn against another frame than its pose",
                def.id, p.part_id, p.suffix
            );
            checked += 1;
        }
    });
    assert!(checked > 100, "only {checked} parts checked");
}

#[test]
fn only_parts_from_their_own_glb_have_a_separate_visual_frame() {
    // The clients draw every mesh node of a part's glb when its visual
    // frame is not its pose (FATE-49): that must mean a glb of its own,
    // never the vehicle's model.
    each_vehicle(|def, v| {
        for p in &v.assembly.parts {
            if let Some((path, _)) = &p.visual
                && p.visual_frame != p.pose_vs
            {
                assert_ne!(
                    def.model.as_deref(),
                    Some(path.as_str()),
                    "{}: {}{} would draw the whole vehicle model",
                    def.id,
                    p.part_id,
                    p.suffix
                );
            }
        }
    });
}

#[test]
fn the_loaded_cargo_pickup_is_drawn_as_one_truck() {
    // The world worker's report (test.cargo.brake, about 120 ticks after the
    // crates load): a second truck drawn upright or flipped on the first
    // and a ghost chassis trailing it. The same aligned wheels.
    let mut app = App::new();
    let mut s = fate_game::scenarios::make("test.cargo.brake").expect("registered");
    s.build(&mut app, 1);
    for t in 0..120 {
        app.world
            .insert_resource(fate_core::CurrentInputs(s.inputs(fate_core::Tick(t))));
        app.step_ticks(1);
    }
    let vs = &app.world.resource::<vehicle::Vehicles>().0;
    assert!(!vs.is_empty());
    for v in vs {
        let model = content::vehicle(&v.assembly.id)
            .expect("vehicle file")
            .model;
        for p in &v.assembly.parts {
            if let Some((path, _)) = &p.visual
                && model.as_deref() == Some(path.as_str())
            {
                assert_eq!(
                    p.visual_frame, p.pose_vs,
                    "{}: {}{} would draw the whole truck",
                    v.assembly.id, p.part_id, p.suffix
                );
            }
        }
    }
}
