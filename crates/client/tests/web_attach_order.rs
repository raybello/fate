//! Regression tests for the web startup attach order (scene -> solo meta ->
//! save -> ticks) and atomic vehicle rebuilds.
//!
//! Before the fix, `garage::rebuild` despawned the old vehicle's part entities
//! before `spawn_vehicle_in` ran: if assembly failed (for example when a
//! streamed sim model such as the starter gun was missing), `Vehicles` kept
//! the old entry with despawned part entities, causing `art_vehicles` to panic
//! with `Entity despawned` on the next frame.

use fate_client::demo::persist::ClientPersist;
use fate_client::demo::solo_meta::SlotStorage;
use fate_core::App;
use fate_game::save::MemoryStore;
use fate_game::vehicle::Vehicles;

fn assert_all_vehicle_entities_alive(app: &App) {
    let vs = app.world.resource::<Vehicles>();
    assert!(!vs.0.is_empty(), "expected at least one vehicle");
    for (vi, v) in vs.0.iter().enumerate() {
        assert!(
            app.world.get_entity(v.entity).is_ok(),
            "vehicle {vi} entity {:?} was despawned while still in Vehicles",
            v.entity
        );
        for (p, e) in v.assembly.parts.iter().zip(&v.parts) {
            if p.attached {
                assert!(
                    app.world.get_entity(*e).is_ok(),
                    "vehicle {vi} part {} entity {e:?} was despawned while still in Vehicles",
                    p.part_id
                );
            }
        }
    }
}

#[test]
fn m1_attach_meta_then_save_keeps_all_vehicle_parts_alive() {
    let mut app = App::new();
    fate_game::scenarios::make("m1.first_host")
        .expect("m1.first_host registered")
        .build(&mut app, 1);

    let mut persist = ClientPersist::new("m1.first_host");
    // Exact web order on first visit (empty IndexedDB): attach solo meta
    // (which binds the starter pickup with its starter gun), then attach an
    // empty save store, then step frames.
    persist
        .attach_meta(
            &mut app,
            Box::new(SlotStorage::new(
                Box::new(MemoryStore::default()),
                "profile-0",
            )),
            "profile-0",
        )
        .expect("attach solo meta");
    let found = persist
        .attach_save(&mut app, Box::new(MemoryStore::default()))
        .expect("attach empty save");
    assert!(!found, "fresh profile should have no save");

    assert_all_vehicle_entities_alive(&app);

    // Starter pickup should now carry the starter gun from data/meta.ron.
    let has_starter_gun = app.world.resource::<Vehicles>().0.iter().any(|v| {
        v.assembly
            .parts
            .iter()
            .any(|p| p.part_id == "weapon.mg_light_rapid")
    });
    assert!(
        has_starter_gun,
        "expected starter pickup to be rebuilt with weapon.mg_light_rapid"
    );

    for _ in 0..30 {
        app.step_ticks(1);
        persist.drain(&mut app);
        persist.autosave(&mut app, 1.0 / 60.0);
        assert_all_vehicle_entities_alive(&app);
    }
}

#[test]
fn failed_garage_rebuild_leaves_existing_vehicle_and_parts_intact() {
    let mut app = App::new();
    fate_game::scenarios::make("m1.first_host")
        .expect("m1.first_host registered")
        .build(&mut app, 1);

    let v = fate_game::mission::player_vehicle(&app.world).expect("player pickup");
    let before_entity = app.world.resource::<Vehicles>().0[v].entity;
    let before_parts = app.world.resource::<Vehicles>().0[v].parts.clone();

    let mut bad_def =
        fate_game::garage::loadout_of(&app.world, before_entity).expect("pickup loadout");
    bad_def.mounts.push(fate_sim::vehicle::MountDef {
        anchor: "ANCHOR_mount_hood".into(),
        part: "weapon.nonexistent_part_for_test".into(),
        suffix: String::new(),
        mirror: false,
        node: None,
    });

    let err = fate_game::garage::rebuild(&mut app.world, v, &bad_def, None);
    assert!(
        err.is_err(),
        "rebuild with unknown part should return Err, not succeed"
    );

    // The existing vehicle and every one of its part entities must still be alive.
    assert_eq!(
        app.world.resource::<Vehicles>().0[v].entity,
        before_entity,
        "failed rebuild must keep the original vehicle entity"
    );
    assert_eq!(
        app.world.resource::<Vehicles>().0[v].parts,
        before_parts,
        "failed rebuild must keep the original part entity list"
    );
    assert_all_vehicle_entities_alive(&app);
}
