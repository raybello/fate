//! `test.craft.fit` acceptance (FATE-35, spec 06b §15): crafted all-terrain
//! tyres replace street tyres, traction goes up and grip goes down, the
//! pickup still drives, short materials are refused, and a repair restores
//! health for the right bill.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::craft::CraftError;
use fate_game::garage::{self, FieldToolkit};
use fate_game::items::Inventory;
use fate_game::scenarios::{self, CraftProbe, WHEELS};
use fate_game::vehicle::Vehicles;

fn run(ticks: u32) -> App {
    let mut s = scenarios::make("test.craft.fit").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app
}

#[test]
fn crafted_all_terrain_tyres_raise_traction_and_lower_grip() {
    let app = run(900);
    let p = app.world.resource::<CraftProbe>().clone();
    eprintln!("{p:?}");
    assert_eq!(p.swap_error, None);
    assert_eq!(
        p.delivered_tick,
        Some(510),
        "8 s after the craft started at tick 30"
    );
    // Street → all-terrain: the parts table has grip 75 → 65 (−10) and
    // traction 40 → 65 (+25); the stats move the same way, by similar sizes.
    let d = fate_game::stats::compare(&p.before, &p.after);
    assert!((-20.0..=-3.0).contains(&d.grip), "{d:?}");
    assert!((10.0..=40.0).contains(&d.traction), "{d:?}");
    // The street tyres went back to the inventory at full health.
    assert_eq!(p.removed.len(), 4);
    assert!(
        p.removed
            .iter()
            .all(|(id, h)| id == "tire.street" && *h == 1.0)
    );
    let inv = app.world.resource::<Inventory>();
    assert_eq!(
        inv.items
            .iter()
            .filter(|i| i.archetype == "tire.street")
            .count(),
        4
    );
    assert_eq!(
        inv.items
            .iter()
            .filter(|i| i.archetype == "tire.all_terrain")
            .count(),
        0
    );
    // The rebuilt pickup has the new tyres and drives off.
    let a = &app.world.resource::<Vehicles>().0[0].assembly;
    assert!(
        a.wheels
            .iter()
            .all(|w| a.parts[w.part].part_id == "tire.all_terrain")
    );
    assert!(p.z_after_drive < p.z_at_swap - 5.0, "{p:?}");
    if !cfg!(debug_assertions) {
        assert!(p.rebuild_ms <= 5.0, "rebuild {} ms", p.rebuild_ms);
    }
}

#[test]
fn not_enough_materials_is_refused() {
    let app = run(40);
    let p = app.world.resource::<CraftProbe>();
    assert_eq!(
        p.refused,
        Some(CraftError::Missing(vec![("mat.rubber".into(), 6000, 1000)]))
    );
}

#[test]
fn repair_restores_health_and_spends_the_bill() {
    let app = run(900);
    let p = app.world.resource::<CraftProbe>().clone();
    // 0.3 × 0.5 missing × (6000, 1500, 500) g / 4 tyres per craft.
    assert_eq!(
        p.repair,
        vec![
            ("mat.rubber".into(), 225),
            ("mat.scrap_steel".into(), 57),
            ("mat.polymer".into(), 19)
        ]
    );
    assert_eq!(p.repaired_health, 1.0);
    let inv = app.world.resource::<Inventory>();
    assert_eq!(inv.grams("mat.rubber"), 7000 - 6000 - 225);
}

#[test]
fn swaps_need_the_workbench_or_the_field_toolkit() {
    let mut app = run(800);
    // Take the workbench away: the pickup is no longer at one.
    let benches: Vec<_> = app
        .world
        .query_filtered::<bevy_ecs::entity::Entity, bevy_ecs::query::With<garage::Workbench>>()
        .iter(&app.world)
        .collect();
    for b in benches {
        app.world.despawn(b);
    }
    let spare: Vec<u64> = app
        .world
        .resource::<Inventory>()
        .items
        .iter()
        .filter(|i| i.archetype == "tire.street")
        .map(|i| i.instance_id)
        .collect();
    let swaps: Vec<(&str, u64)> = WHEELS.iter().copied().zip(spare).collect();
    assert_eq!(
        garage::fit(&mut app.world, 0, &swaps),
        Err(CraftError::NotAtWorkbench)
    );
    app.world.insert_resource(FieldToolkit(true));
    let rep = garage::fit(&mut app.world, 0, &swaps).expect("field swap");
    assert_eq!(rep.removed.len(), 4);
    // Back on street tyres: grip is up and traction down again.
    let on_all_terrain = app.world.resource::<CraftProbe>().after;
    let back = garage::stats_of(&app.world, 0).expect("stats");
    assert!(back.grip.score > on_all_terrain.grip.score, "{back:?}");
    assert!(
        back.traction.score < on_all_terrain.traction.score,
        "{back:?}"
    );
    // A tyre cannot go where a door goes.
    let tyre = app.world.resource::<Inventory>().items[0].instance_id;
    assert!(matches!(
        garage::fit(&mut app.world, 0, &[("ANCHOR_door_l", tyre)]),
        Err(CraftError::Incompatible(_))
    ));
}
