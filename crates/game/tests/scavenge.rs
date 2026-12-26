//! `test.scavenge` acceptance (FATE-34, spec 06b §14): scavenging two wrecks
//! fills the inventory within the loot table's ranges, a dig adds mined
//! material, and the inventory survives a save and load.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::items::{Inventory, MaterialDefs};
use fate_game::loot;
use fate_game::save::{MemoryStore, SLOT0, SaveFile, SaveStore};
use fate_game::scavenge::ScavengeStats;
use fate_game::scenarios::{self, ScavengeProbe};

fn run(seed: u64, ticks: u32) -> App {
    let mut s = scenarios::make("test.scavenge").expect("registered");
    let mut app = App::new();
    s.build(&mut app, seed);
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app
}

#[test]
fn two_wrecks_fill_the_inventory_within_the_table_ranges() {
    for seed in [1, 2, 3] {
        let app = run(seed, 1160);
        let p = app.world.resource::<ScavengeProbe>().clone();
        let inv = app.world.resource::<Inventory>().clone();
        let stats = *app.world.resource::<ScavengeStats>();
        eprintln!("seed {seed}: {p:?}\n{stats:?}");
        assert_eq!(p.scavenges, 2, "seed {seed}: both wrecks scavenged; {p:?}");
        assert!(p.max_progress >= 1.0 && p.progress_ticks >= 300, "{p:?}");
        let table = loot::get("loot.wreck").expect("table");
        for e in &table.entries {
            let (lo, hi) = table.range_g(&e.material);
            let got = p.looted.get(&e.material).copied().unwrap_or(0);
            assert!(
                (2 * lo..=2 * hi).contains(&got),
                "seed {seed}: {} {got} g not in {}..={}",
                e.material,
                2 * lo,
                2 * hi
            );
        }
        // The inventory is exactly loot + pickups + mining.
        for (id, g) in &inv.materials {
            let want = p.looted.get(id).unwrap_or(&0)
                + p.collected.get(id).unwrap_or(&0)
                + p.mined.get(id).unwrap_or(&0);
            assert_eq!(*g, want, "seed {seed}: {id}");
        }
        // The dig went through grass into dirt: some dirt, nothing refused.
        assert!(inv.grams("mat.dirt") > 0, "seed {seed}: {inv:?}");
        assert_eq!(stats.refused_g, 0);
        assert!(
            inv.materials
                .keys()
                .all(|k| MaterialDefs::builtin().get(k).is_some())
        );
    }
}

#[test]
fn the_inventory_round_trips_through_a_save() {
    let app = run(1, 1160);
    let inv = app.world.resource::<Inventory>().clone();
    let mut store = MemoryStore::default();
    store
        .store(SLOT0, &SaveFile::new(inv.clone()))
        .expect("store");
    let back = store.load(SLOT0).expect("load").expect("saved");
    assert_eq!(back.inventory, inv);
}

#[test]
fn runs_are_deterministic() {
    let (a, b) = (run(2, 1160), run(2, 1160));
    assert_eq!(
        a.world.resource::<Inventory>(),
        b.world.resource::<Inventory>()
    );
    assert_eq!(
        fate_game::physics::state_hash(&a),
        fate_game::physics::state_hash(&b)
    );
}

#[test]
fn pickups_within_3_m_are_collected() {
    use fate_game::physics::Physics;
    use fate_game::scavenge::{Pickup, Player, drop_pickup};
    use fate_sim::PhysicsWorld;
    let mut s = scenarios::make("test.scavenge").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let frame = app.world.resource::<Player>().body;
    let at = app.world.resource::<Physics>().world.body_state(frame).pos;
    let near = drop_pickup(
        &mut app,
        "mat.rubber",
        2000,
        at + fate_core::Vec3::new(2.0, 0.0, 0.0),
    );
    let far = drop_pickup(
        &mut app,
        "mat.glass",
        1000,
        at + fate_core::Vec3::new(6.0, 0.0, 0.0),
    );
    // Parked: brakes on, no Interact.
    let parked = s.inputs(Tick(300));
    for _ in 0..60 {
        app.world.insert_resource(CurrentInputs(parked.clone()));
        app.step_ticks(1);
    }
    let inv = app.world.resource::<Inventory>();
    assert_eq!(inv.grams("mat.rubber"), 2000);
    assert_eq!(inv.grams("mat.glass"), 0);
    assert!(
        app.world.get::<Pickup>(near).is_none(),
        "collected pickups despawn"
    );
    assert!(app.world.get::<Pickup>(far).is_some());
    assert_eq!(app.world.resource::<ScavengeStats>().pickups_collected, 1);
}

#[test]
fn fallen_cargo_is_collected_as_an_item_after_its_delay() {
    use fate_game::items::item_flags;
    use fate_game::physics::Physics;
    use fate_game::scavenge::{Pickup, Player};
    use fate_sim::{BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, Shape};
    let mut s = scenarios::make("test.scavenge").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let frame = app.world.resource::<Player>().body;
    let pickup = {
        let mut p = app.world.resource_mut::<Physics>();
        let at = p.world.body_state(frame).pos + fate_core::Vec3::new(2.0, 1.0, 0.0);
        let body = p.world.add_body(&BodyDesc {
            kind: BodyKind::Dynamic,
            pos: at,
            mass: Some(20.0),
            ..Default::default()
        });
        p.world.add_collider(
            body,
            &ColliderDesc::new(Shape::Cuboid(fate_core::Vec3::splat(0.3))),
        );
        Pickup::cargo(&mut p.world, "cargo.crate_small", body)
    };
    let e = app.world.spawn(pickup).id();
    let parked = s.inputs(Tick(300));
    let step = |app: &mut App, n: u32| {
        for _ in 0..n {
            app.world.insert_resource(CurrentInputs(parked.clone()));
            app.step_ticks(1);
        }
    };
    // Not before the 5 s cargo delay...
    step(&mut app, 280);
    assert!(app.world.resource::<Inventory>().items.is_empty());
    // ...then into the inventory as an item.
    step(&mut app, 40);
    let inv = app.world.resource::<Inventory>();
    assert_eq!(inv.items.len(), 1);
    assert_eq!(inv.items[0].archetype, "cargo.crate_small");
    assert_eq!(inv.items[0].flags, item_flags::CARGO);
    assert!(app.world.get::<Pickup>(e).is_none());
}
