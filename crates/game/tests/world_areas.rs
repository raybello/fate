//! FATE-128 world enemy areas: placed from the seed, filled under the Hollow
//! spawn rules, packs that give up at their leash and patrols that walk.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::ai::{HollowFile, Nests};
use fate_game::scenarios::{self, AreasProbe, LEASH_NEST_AT};
use fate_game::world_areas::{AreaKind, WorldAreas};

fn run(id: &str) -> App {
    let mut s = scenarios::make(id).expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app
}

#[test]
fn a_drive_through_the_areas_wakes_them_under_the_cap() {
    let app = run("test.world.areas");
    let w = app.world.resource::<WorldAreas>();
    let kinds = |k| w.areas.iter().filter(|a| a.kind == k).count();
    assert!(kinds(AreaKind::Nest) > 0 && kinds(AreaKind::Patrol) > 0);
    assert_eq!(
        kinds(AreaKind::Hot),
        1,
        "one hot zone by the point of interest"
    );
    let p = app.world.resource::<AreasProbe>();
    let cap = app.world.resource::<HollowFile>().spawn.max_active;
    assert!(p.stats.spawned > 0, "areas filled");
    assert!(
        p.stats.peak_active <= cap,
        "{} > {cap}",
        p.stats.peak_active
    );
    assert!(p.engaged.iter().any(|n| *n > 0), "a pack gave chase");
}

#[test]
fn a_pack_gives_up_at_its_leash() {
    let app = run("test.world.leash");
    let p = app.world.resource::<AreasProbe>();
    let leash = app.world.resource::<WorldAreas>().areas[0].tuning.leash_m;
    assert!(p.engaged.iter().any(|n| *n > 0), "the pack gave chase");
    // A Skitter covers 0.23 m a tick; it turns back the tick it passes.
    assert!(
        p.max_from_home <= leash + 1.0,
        "{} > {leash}",
        p.max_from_home
    );
    assert_eq!(*p.engaged.last().unwrap(), 0, "every drone gave up");
    let pickup = *p.pos.last().unwrap();
    assert!(
        (pickup - LEASH_NEST_AT).length() > leash,
        "the pickup got away"
    );
}

#[test]
fn a_patrol_walks_its_loop() {
    let app = run("test.world.patrol");
    let p = app.world.resource::<AreasProbe>();
    let a = &app.world.resource::<WorldAreas>().areas[0];
    assert_eq!(a.kind, AreaKind::Patrol);
    assert!(p.alive.iter().any(|n| *n > 0), "the patrol spawned");
    assert_eq!(
        p.engaged.iter().copied().max(),
        Some(0),
        "nobody saw the pickup"
    );
    // The homes move through at least three of the loop's points.
    let mut centres: Vec<(i32, i32)> = p
        .homes
        .iter()
        .filter_map(|h| h.first())
        .map(|h| ((h.x / 10.0) as i32, (h.z / 10.0) as i32))
        .collect();
    centres.dedup();
    assert!(centres.len() >= 3, "{centres:?}");
    // and the drones follow, at a walk.
    let first = p.drones.iter().find(|d| !d.is_empty()).unwrap()[0];
    let last = p.drones.last().unwrap()[0];
    let nests = app.world.resource::<Nests>();
    assert!(nests.0[0].area.is_some());
    assert!((last - first).length() > 30.0, "{first} -> {last}");
}
