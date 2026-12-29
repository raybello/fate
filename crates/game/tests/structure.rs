//! FATE-98 structures: the garage bay and the parts shelf spawn from their
//! glb hulls, the bay's door swings inward about its hinge as the player
//! comes near and shuts again, and the pad in front of the bay is where the
//! roster opens.

use fate_core::{App, Vec3};
use fate_game::scenarios::{self, Scenario};
use fate_game::structure::{self, Door, StructureDef};
use fate_game::{content, garage, physics};
use fate_sim::{Isometry, PhysicsWorld};

#[test]
fn every_structure_parses_and_its_model_and_hulls_load() {
    let lib = garage::library();
    let mut ids = std::collections::BTreeSet::new();
    for (path, text) in structure::STRUCTURES {
        let d = StructureDef::parse(text, path).expect("parses");
        assert!(ids.insert(d.id.clone()), "{path}: duplicate ID {}", d.id);
        let m = lib
            .models
            .get(&d.model)
            .unwrap_or_else(|| panic!("{}: model", d.id));
        assert!(m.node(&d.node).is_some(), "{}: node {}", d.id, d.node);
        for h in d.hulls.iter().chain(d.doors.iter().flat_map(|x| &x.hulls)) {
            assert!(m.node(h).is_some(), "{}: hull {h}", d.id);
        }
        for door in &d.doors {
            assert!(m.node(&door.node).is_some(), "{}: door {}", d.id, door.node);
        }
    }
    // The bay is a garage; the shelf is dressing.
    assert!(structure::get("structure.garage_bay").unwrap().pad_m > 0.0);
    assert_eq!(structure::get("structure.parts_shelf").unwrap().pad_m, 0.0);
    // Every structure model is compiled in for the sim.
    for (path, _) in content::PROP_MODELS {
        assert!(lib.models.contains_key(path), "{path}");
    }
}

fn world() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    structure::install(&mut app);
    app
}

#[test]
fn the_door_swings_its_bottom_into_the_bay() {
    let mut app = world();
    let def = structure::get("structure.garage_bay").unwrap();
    let (_, doors) =
        structure::spawn(&mut app.world, def, garage::library(), Isometry::IDENTITY).unwrap();
    let d = app.world.get::<Door>(doors[0]).unwrap().clone();
    // The hinge is at the top of the opening, at the front (-Z) of the bay.
    assert!(
        d.hinge.pos.y > 2.0 && d.hinge.pos.z < -1.0,
        "{:?}",
        d.hinge.pos
    );
    // The door hangs down from the hinge; open, that point moves inside
    // (+Z, towards the back wall) and up to the hinge's height.
    let foot = Vec3::new(0.0, -2.4, 0.0);
    let shut = structure::door_pose(&d, 0.0);
    let open = structure::door_pose(&d, 1.0);
    let at = |p: &Isometry| p.pos + p.rot * foot;
    assert!((at(&shut).y - (d.hinge.pos.y - 2.4)).abs() < 1e-3);
    assert!(at(&open).z > d.hinge.pos.z + 2.3, "{:?}", at(&open));
    assert!(
        (at(&open).y - d.hinge.pos.y).abs() < 0.01,
        "flat under the roof"
    );
}

#[test]
fn the_door_opens_near_the_player_and_shuts_away_from_them() {
    let mut app = world();
    let def = structure::get("structure.garage_bay").unwrap();
    let (_, doors) =
        structure::spawn(&mut app.world, def, garage::library(), Isometry::IDENTITY).unwrap();
    // The player: a small fixed body somewhere.
    let player = {
        let mut p = app.world.resource_mut::<physics::Physics>();
        p.world.add_body(&fate_sim::BodyDesc {
            kind: fate_sim::BodyKind::Fixed,
            pos: Vec3::new(0.0, 0.0, -30.0),
            ..Default::default()
        })
    };
    app.world
        .insert_resource(fate_game::scavenge::Player { body: player });
    let open = |app: &App| app.world.get::<Door>(doors[0]).unwrap().open;
    app.step_ticks(60);
    assert_eq!(open(&app), 0.0, "shut while the player is far");
    // Come within the trigger: fully open after open_s.
    let move_to = |app: &mut App, z: f32| {
        let mut p = app.world.resource_mut::<physics::Physics>();
        let mut s = p.world.body_state(player);
        s.pos = Vec3::new(0.0, 0.0, z);
        p.world.set_body_state(player, &s);
    };
    move_to(&mut app, -6.0);
    let ticks = (def.doors[0].open_s * fate_core::TICK_HZ as f32).ceil() as u32 + 2;
    app.step_ticks(ticks / 2);
    let half = open(&app);
    assert!((0.3..0.7).contains(&half), "{half}");
    app.step_ticks(ticks);
    assert_eq!(open(&app), 1.0);
    // The door's body went with it.
    let d = app.world.get::<Door>(doors[0]).unwrap().clone();
    let s = app
        .world
        .resource::<physics::Physics>()
        .world
        .body_state(d.body);
    let want = structure::door_pose(&d, 1.0);
    assert!((s.pos - want.pos).length() < 1e-4);
    assert!(s.rot.dot(want.rot).abs() > 0.9999);
    // Away again: it shuts.
    move_to(&mut app, -30.0);
    app.step_ticks(ticks + 2);
    assert_eq!(open(&app), 0.0);
}

#[test]
fn the_pad_is_in_front_of_the_bay_only() {
    let mut app = world();
    let def = structure::get("structure.garage_bay").unwrap();
    structure::spawn(&mut app.world, def, garage::library(), Isometry::IDENTITY).unwrap();
    assert!(structure::on_garage_pad(
        &mut app.world,
        Vec3::new(0.0, 0.0, -6.0)
    ));
    assert!(!structure::on_garage_pad(
        &mut app.world,
        Vec3::new(0.0, 0.0, -20.0)
    ));
    assert!(!structure::on_garage_pad(
        &mut app.world,
        Vec3::new(0.0, 0.0, 12.0)
    ));
}

#[test]
fn the_pickup_drives_up_the_door_opens_and_it_stops_on_the_pad() {
    let mut s = scenarios::GaragePad(true);
    let mut app = App::new();
    s.build(&mut app, 1);
    let mut doors = app.world.query::<&Door>();
    for tick in 0..480u32 {
        let frame = s.inputs(fate_core::Tick(tick));
        app.world.insert_resource(fate_core::CurrentInputs(frame));
        app.step_ticks(1);
    }
    let open = doors.iter(&app.world).next().unwrap().open;
    assert!(open > 0.99, "door open {open}");
    let root = app.world.resource::<fate_game::vehicle::Vehicles>().0[0]
        .assembly
        .root;
    let pos = app
        .world
        .resource::<physics::Physics>()
        .world
        .body_state(root)
        .pos;
    assert!(
        structure::on_garage_pad(&mut app.world, pos),
        "pickup at {pos:?}"
    );
    // It stopped short of the bay's front.
    assert!(pos.z > scenarios::BAY_AT.z + 2.0, "{pos:?}");
}

#[test]
fn every_structure_file_is_compiled_in() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut on_disk: Vec<String> = std::fs::read_dir(root.join("data/structures"))
        .expect("data/structures")
        .filter_map(Result::ok)
        .map(|e| format!("data/structures/{}", e.file_name().to_string_lossy()))
        .filter(|n| n.ends_with(".ron"))
        .collect();
    on_disk.sort();
    let listed: Vec<String> = structure::STRUCTURES
        .iter()
        .map(|(p, _)| (*p).to_string())
        .collect();
    assert_eq!(
        listed, on_disk,
        "embedded structure catalog must match data/structures"
    );
}
