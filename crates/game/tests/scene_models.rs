//! FATE-132 part 2: the web client fetches only the sim models a scene
//! declares (`Scenario::models`), plus the save's garage. A model a scene
//! touches without declaring it would be missing on the web, so every
//! declaring scene is built and run with a recording library here, and every
//! vehicle its spawn tables name is spawned on its own.

use std::collections::BTreeSet;

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::{self, SceneModels};
use fate_game::{content, garage, physics, vehicle};
use fate_sim::Isometry;
use fate_sim::vehicle::record_models;

/// Ticks each scene runs while recording.
const TICKS: u32 = 300;

/// Every registered scene that declares its models.
fn declaring() -> Vec<(&'static str, SceneModels)> {
    scenarios::registry()
        .into_iter()
        .filter_map(|(id, _, f)| f().models().map(|m| (id, m)))
        .collect()
}

#[test]
fn the_web_scenes_declare_their_models() {
    let ids: Vec<&str> = declaring().iter().map(|(id, _)| *id).collect();
    for id in [
        "m1.first_host",
        "test.m1.autoplay",
        "test.camp",
        "test.possess",
    ] {
        assert!(ids.contains(&id), "{id} declares no models: {ids:?}");
    }
}

#[test]
fn a_scene_touches_only_the_models_it_declares() {
    let lib = garage::library();
    for (id, m) in declaring() {
        let declared = m.paths(lib);
        let mut s = scenarios::make(id).expect("registered");
        let mut app = App::new();
        let ((), seen) = record_models(|| {
            s.build(&mut app, 1);
            for t in 0..TICKS {
                app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
                app.step_ticks(1);
            }
        });
        let missing: BTreeSet<&String> = seen.iter().filter(|p| !declared.contains(*p)).collect();
        assert!(
            missing.is_empty(),
            "{id} touched undeclared models {missing:?} (declared {declared:?})"
        );
    }
}

/// Spawns `def` alone and returns the models it touched.
fn spawn_touches(def: &fate_sim::vehicle::VehicleDef) -> BTreeSet<String> {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    let (r, seen) = record_models(|| {
        vehicle::spawn_vehicle(
            &mut app,
            def,
            garage::library(),
            Isometry::from_pos(fate_core::Vec3::new(0.0, 2.0, 0.0)),
        )
    });
    r.expect("spawns");
    seen
}

#[test]
fn every_vehicle_in_a_spawn_table_needs_only_its_listed_models() {
    // The run-time spawns the scripted ticks may not reach: mission beats,
    // the loaner, and each vehicle file the helper reads (FATE-132 review).
    let lib = garage::library();
    let rules = garage::GarageRules::builtin();
    let mut checked = 0;
    for (path, text) in content::VEHICLES {
        let def = fate_sim::vehicle::VehicleDef::parse(text, path).expect("parses");
        let listed = content::vehicle_models(&def, lib);
        let touched = spawn_touches(&def);
        assert!(
            touched.is_subset(&listed),
            "{}: touched {touched:?}, listed {listed:?}",
            def.id
        );
        checked += 1;
    }
    assert!(checked >= 10);
    let loaner = rules.loaner.loadout(lib).expect("loaner");
    let base = content::vehicle(&loaner.vehicle).expect("loaner vehicle");
    let def = loaner.def(&base);
    let declared = SceneModels {
        loaner: true,
        ..Default::default()
    }
    .paths(lib);
    assert!(spawn_touches(&def).is_subset(&declared));
}

#[test]
fn a_saved_garage_vehicle_the_scene_does_not_list_is_fetched() {
    // A save holding a sedan, which the camp does not list: its models come
    // from the save (content::garage_models) and cover its spawn.
    let lib = garage::library();
    let camp = scenarios::make("test.camp")
        .and_then(|s| s.models())
        .expect("declares")
        .paths(lib);
    let sedan = content::vehicle("vehicle.sedan").expect("sedan");
    let mut g = garage::Garage::default();
    let loadout = garage::Loadout::stock(&sedan, None);
    g.vehicles.push(garage::GarageVehicle {
        id: 1,
        name: "Saloon".into(),
        state: garage::VehicleState::Ok,
        loadout: loadout.clone(),
        wreck_damage: Default::default(),
        charge: 1.0,
    });
    let from_save = content::garage_models(&g, lib);
    let def = loadout.def(&sedan);
    let touched = spawn_touches(&def);
    assert!(
        !touched.is_subset(&camp),
        "the camp already lists the sedan"
    );
    assert!(
        touched.is_subset(&from_save),
        "{touched:?} vs {from_save:?}"
    );
}
