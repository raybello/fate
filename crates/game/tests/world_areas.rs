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

#[test]
fn a_kill_in_an_area_claims_its_tier_table() {
    use fate_game::ai::{Drone, DroneHit, HollowHits, HollowLedger};
    use fate_game::vehicle::Vehicles;
    let mut s = scenarios::make("test.world.leash").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let mut t = 0;
    let mut step = |app: &mut App, n: u32| {
        for _ in 0..n {
            app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
            app.step_ticks(1);
            t += 1;
        }
    };
    step(&mut app, 30);
    let by = app.world.resource::<Vehicles>().0[0].entity;
    let drones: Vec<_> = app
        .world
        .query::<(bevy_ecs::entity::Entity, &Drone)>()
        .iter(&app.world)
        .map(|(e, d)| (e, d.hp))
        .collect();
    assert!(!drones.is_empty(), "the nest filled");
    for (e, hp) in &drones {
        app.world.resource_mut::<HollowHits>().0.push(DroneHit {
            drone: *e,
            damage: hp + 1.0,
            by: Some(by),
            disable_ticks: 0,
        });
    }
    step(&mut app, 2);
    let ledger = app.world.resource::<HollowLedger>();
    let tier = app.world.resource::<WorldAreas>().areas[0].tier;
    let want = format!("enemy.hollow_drone.t{}", tier + 1);
    assert_eq!(
        ledger.kills.get(&want).copied(),
        Some(drones.len() as u16),
        "{:?}",
        ledger.kills
    );
}

#[test]
fn a_crate_empties_and_a_player_world_refills_it_24_hours_later() {
    use fate_game::scavenge::SalvageNode;
    use fate_game::scenarios::CRATE_ID;
    use fate_game::world_caches::{Cache, LootedCaches, StoreClock};

    const T0: u64 = 1_798_000_000_000;
    const HOUR: u64 = 3_600_000;
    // A player world: the store's time as read on attach (a fake reading
    // here) and a record that persists.
    let player_world = |store_ms: u64, looted: LootedCaches| {
        let mut s = scenarios::make("test.world.caches").expect("registered");
        let mut app = App::new();
        app.world.insert_resource(StoreClock::at(store_ms, 0));
        app.world.insert_resource(LootedCaches {
            persist: true,
            ..looted
        });
        s.build(&mut app, 1);
        (app, s)
    };
    let crate_node = |app: &mut App| {
        app.world
            .query::<(&Cache, &SalvageNode)>()
            .iter(&app.world)
            .find(|(c, _)| c.id == CRATE_ID)
            .map(|(_, n)| n.clone())
            .expect("the crate")
    };

    let (mut app, mut s) = player_world(T0, LootedCaches::default());
    assert!(
        app.world.query::<&Cache>().iter(&app.world).count() > 5,
        "caches placed from seed"
    );
    let mut t = 0;
    let mut step = |app: &mut App, n: u32| {
        for _ in 0..n {
            app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
            app.step_ticks(1);
            t += 1;
        }
        t
    };
    let now = step(&mut app, 60 * 8);
    let node = crate_node(&mut app);
    assert_eq!(node.table, "salvage.crate.t1");
    assert_eq!(node.left(), 0, "emptied");
    // One scavenge rolled the crate's table (a part pick lands nothing
    // without the store, so count the scavenge rather than the grams).
    assert_eq!(
        app.world
            .resource::<fate_game::scavenge::ScavengeStats>()
            .scavenged,
        1,
        "scavenged once"
    );
    let looted = app.world.resource::<LootedCaches>().clone();
    // Emptied at the store's time carried forward by the ticks since the
    // reading (60 a second), never the machine's clock.
    let at = *looted.emptied.get(&CRATE_ID).expect("recorded");
    assert!(at > T0 && at <= T0 + u64::from(now) * 1000 / 60, "{at}");

    // Loaded again 23 hours later it is still empty; 24 hours later it is
    // full and forgotten.
    let (mut again, _) = player_world(at + 23 * HOUR, looted.clone());
    assert_eq!(crate_node(&mut again).left(), 0);
    let (mut again, _) = player_world(at + 24 * HOUR, looted.clone());
    assert_eq!(crate_node(&mut again).left(), 1);
    assert!(
        !again
            .world
            .resource::<LootedCaches>()
            .emptied
            .contains_key(&CRATE_ID)
    );

    // While the world runs, a fresh store reading (a flush) moves its time:
    // nothing at 23 hours, refilled within a second once 24 have passed.
    let now = step(&mut app, 0);
    app.world
        .insert_resource(StoreClock::at(at + 23 * HOUR, now));
    step(&mut app, 60);
    assert_eq!(crate_node(&mut app).left(), 0);
    let now = step(&mut app, 0);
    app.world
        .insert_resource(StoreClock::at(at + 24 * HOUR, now));
    step(&mut app, 60);
    assert_eq!(
        crate_node(&mut app).left(),
        1,
        "refilled in the running world"
    );
    assert!(
        !app.world
            .resource::<LootedCaches>()
            .emptied
            .contains_key(&CRATE_ID)
    );
}

#[test]
fn an_activity_map_starts_every_run_full_and_never_refills() {
    use fate_game::scavenge::SalvageNode;
    use fate_game::scenarios::CRATE_ID;
    use fate_game::world_caches::{Cache, LootedCaches, StoreClock};

    const T0: u64 = 1_798_000_000_000;
    let crate_left = |app: &mut App| {
        app.world
            .query::<(&Cache, &SalvageNode)>()
            .iter(&app.world)
            .find(|(c, _)| c.id == CRATE_ID)
            .map(|(_, n)| n.left())
    };
    // An activity run: its record does not persist. Empty the crate, then
    // let a week pass on the store clock: it stays empty for the run.
    let mut s = scenarios::make("test.world.caches").expect("registered");
    let mut app = App::new();
    app.world.insert_resource(StoreClock::at(T0, 0));
    s.build(&mut app, 1);
    for t in 0..60 * 8 + 120 {
        if t == 60 * 8 {
            app.world
                .insert_resource(StoreClock::at(T0 + 7 * 86_400_000, t));
        }
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    assert_eq!(crate_left(&mut app), Some(0));
    assert!(!app.world.resource::<LootedCaches>().persist);
    // The next run is a new world: full again.
    let mut s = scenarios::make("test.world.caches").expect("registered");
    let mut next = App::new();
    s.build(&mut next, 1);
    assert_eq!(crate_left(&mut next), Some(1));
}

#[test]
fn the_sandbox_places_its_areas_and_caches() {
    use fate_game::world_caches::Cache;
    let mut s = scenarios::make("world.sandbox").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let areas = app.world.resource::<WorldAreas>().areas.len();
    let caches = app.world.query::<&Cache>().iter(&app.world).count();
    assert!(areas > 20, "{areas} areas");
    assert!(caches > 10, "{caches} caches");
    assert_eq!(app.world.resource::<Nests>().0.len(), areas);
    // Hot zones stand beside the road network's sites (FATE-128 roads): one
    // within 60 m of a site for every hot zone.
    let g = fate_world::worldgen::Generator::open_world(26);
    let sites = &g.roads().expect("the open world has roads").pois;
    let w = app.world.resource::<WorldAreas>();
    let hot: Vec<_> = w.areas.iter().filter(|a| a.kind == AreaKind::Hot).collect();
    assert!(hot.len() >= 2, "{} hot zones", hot.len());
    for h in hot {
        assert!(
            sites
                .iter()
                .any(|p| fate_core::Vec3::new(p.x - h.pos.x, 0.0, p.y - h.pos.z).length() < 60.0),
            "hot zone at {} is by no site",
            h.pos
        );
    }
}
