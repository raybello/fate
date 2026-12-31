//! FATE-53: the player's world saves through fate-meta
//! (`world_meta::MetaWorldStore`). A crater blasted in Mission 1's world is
//! in the store's edit log, and a fresh client attached to the same world
//! reads it back. The SpacetimeDB backend restart test
//! (`crates/meta-spacetime/tests/restart.rs`) runs the same adapter against
//! a restarted server.

use std::sync::Arc;

use fate_core::App;
use fate_game::meta_bridge;
use fate_game::world_meta::MetaWorldStore;
use fate_meta::{Credential, MetaStore};
use fate_meta_memory::{ManualClock, MemoryConfig, MemoryStore, TestVerifier};
use fate_sim::PhysicsWorld;

fn store() -> MemoryStore {
    let (rules, catalog, roller) = meta_bridge::solo_parts();
    MemoryStore::new(MemoryConfig {
        rules,
        catalog,
        roller,
        verifier: Arc::new(TestVerifier::default()),
        clock: Arc::new(ManualClock::new(1_798_416_000_000)),
        seed: 7,
        allow_sandbox: false,
    })
}

fn mission() -> App {
    let mut app = App::new();
    fate_game::scenarios::make("m1.first_host")
        .expect("registered")
        .build(&mut app, 1);
    app
}

/// The ground's density and material at `at`, its chunk loaded.
fn ground(app: &mut App, at: fate_core::origin::WorldPos) -> (f32, String) {
    let mut t = app.world.resource_mut::<fate_game::terrain::Terrain>();
    t.world.load(fate_world::voxel::ChunkCoord::new(
        at.chunk.x, at.chunk.y, at.chunk.z,
    ));
    let (d, m) = t.world.sample(at);
    (d, format!("{m:?}"))
}

#[test]
fn a_crater_is_kept_in_the_store_and_read_back() {
    let meta = store();
    let s = pollster::block_on(meta.sign_in(Credential::Dev {
        subject: "world-meta".into(),
        display_name: "World".into(),
    }))
    .expect("sign in");
    let mut app = mission();
    let id = {
        let mut ws = MetaWorldStore::new(&meta, s, 1);
        fate_game::terrain::attach_world_store(&mut app, &mut ws, None).expect("a world")
    };
    // A crater six metres ahead of the pickup.
    let v = fate_game::mission::player_vehicle(&app.world).expect("the pickup");
    let root = app.world.resource::<fate_game::vehicle::Vehicles>().0[v]
        .assembly
        .root;
    let pos = app
        .world
        .resource::<fate_game::physics::Physics>()
        .world
        .body_state(root)
        .pos
        + fate_core::Vec3::new(0.0, -0.5, 6.0);
    let at = app
        .world
        .get_resource::<fate_core::origin::WorldOrigin>()
        .copied()
        .unwrap_or_default()
        .to_world(pos);
    let before = ground(&mut app, at);
    fate_game::terrain::blast(&mut app.world, pos, 400.0).expect("a crater");
    app.step_ticks(2);
    let crater = ground(&mut app, at);
    assert_ne!(crater, before, "the blast moved the ground");
    {
        let mut ws = MetaWorldStore::new(&meta, s, 1);
        fate_game::terrain::save_world_now(&mut app, &mut ws).expect("saved");
    }
    // The store holds the edits.
    let w: fate_meta::WorldId = id.0.parse().expect("a store world id");
    let chunks =
        pollster::block_on(meta.chunks(&fate_meta::WorldAuth::Member(s), w)).expect("chunks");
    assert!(!chunks.is_empty(), "edits in the store");
    // A fresh client on the same world reads the crater back.
    let mut fresh = mission();
    {
        let mut ws = MetaWorldStore::new(&meta, s, 1);
        let again =
            fate_game::terrain::attach_world_store(&mut fresh, &mut ws, Some(&id)).expect("attach");
        assert_eq!(again, id);
    }
    assert_eq!(ground(&mut fresh, at), crater, "the crater came back");
    // A world that is not the store's is a new one, not an error.
    let mut other = mission();
    let mut ws = MetaWorldStore::new(&meta, s, 2);
    let made = fate_game::terrain::attach_world_store(
        &mut other,
        &mut ws,
        Some(&fate_world::persist::WorldId("not-a-world".into())),
    )
    .expect("a new world");
    assert_ne!(made, id);
}

/// FATE-128: the store keeps a world's profile, and a mission scene given an
/// open world's id makes its own world rather than open ground it does not
/// have.
#[test]
fn the_store_keeps_the_profile_and_a_mission_skips_an_open_world() {
    use fate_world::persist::{GEN_VERSION, WorldKind, WorldProfile, WorldStore};
    let meta = store();
    let s = pollster::block_on(meta.sign_in(Credential::Dev {
        subject: "world-profile".into(),
        display_name: "World".into(),
    }))
    .expect("sign in");
    let mut ws = MetaWorldStore::new(&meta, s, 1);
    let mut ids = Vec::new();
    for profile in [WorldProfile::Mission, WorldProfile::OpenWorld] {
        let id = ws
            .create_world(9, GEN_VERSION, WorldKind::PlayerWorld, profile)
            .expect("create");
        let m = ws.world(&id).expect("read").expect("exists");
        assert_eq!(m.profile, profile);
        ids.push(id);
    }
    let mut app = mission();
    let mine = fate_game::terrain::attach_world_store(&mut app, &mut ws, Some(&ids[0]))
        .expect("the mission world");
    assert_eq!(mine, ids[0]);
    let mut app = mission();
    let other = fate_game::terrain::attach_world_store(&mut app, &mut ws, Some(&ids[1]))
        .expect("a new world");
    assert!(!ids.contains(&other));
    let m = ws.world(&other).expect("read").expect("exists");
    assert_eq!(m.profile, WorldProfile::Mission);
}

/// FATE-128: the store's time reaches the player world on attach, carried
/// forward by the ticks, and comes back on each flush; a local store has
/// none, so loot caches never refill by the device's clock.
#[test]
fn the_store_clock_reaches_the_player_world_and_local_stores_have_none() {
    use fate_game::world_caches::{LootedCaches, StoreClock};
    use fate_world::persist::{MemoryWorldStore, WorldStore};

    let clock = Arc::new(ManualClock::new(1_798_416_000_000));
    let (rules, catalog, roller) = meta_bridge::solo_parts();
    let meta = MemoryStore::new(MemoryConfig {
        rules,
        catalog,
        roller,
        verifier: Arc::new(TestVerifier::default()),
        clock: clock.clone(),
        seed: 7,
        allow_sandbox: false,
    });
    let s = pollster::block_on(meta.sign_in(Credential::Dev {
        subject: "world-clock".into(),
        display_name: "Clock".into(),
    }))
    .expect("sign in");
    let mut ws = MetaWorldStore::new(&meta, s, 1);
    assert_eq!(ws.now_ms(), Some(1_798_416_000_000));
    assert_eq!(MemoryWorldStore::default().now_ms(), None);

    let mut app = mission();
    fate_game::terrain::attach_world_store(&mut app, &mut ws, None).expect("attached");
    let c = *app.world.resource::<StoreClock>();
    assert_eq!(c.anchor_ms, 1_798_416_000_000);
    // A second of ticks moves the world's store time by a second.
    assert_eq!(c.now_ms(c.anchor_tick + 60), 1_798_416_001_000);
    // A flush reads the store again: an hour passed there.
    clock.advance_ms(3_600_000);
    app.step_ticks(1);
    fate_game::terrain::save_world_now(&mut app, &mut ws).expect("saved");
    let tick = app.world.resource::<fate_core::Tick>().0;
    assert_eq!(
        app.world.resource::<StoreClock>().now_ms(tick),
        1_798_419_600_000
    );

    // The emptied caches ride in the save and come back on resume.
    let mut looted = LootedCaches {
        persist: true,
        ..Default::default()
    };
    looted.emptied.insert(42, 1_798_416_000_000);
    app.world.insert_resource(looted.clone());
    let save = fate_game::mission::save_file(&app.world);
    let mut fresh = mission();
    fate_game::mission::resume(&mut fresh, &save);
    assert_eq!(*fresh.world.resource::<LootedCaches>(), looted);

    // A local store leaves no store clock behind.
    let mut local = mission();
    fate_game::terrain::attach_world_store(&mut local, &mut MemoryWorldStore::default(), None)
        .expect("attached");
    assert!(local.world.get_resource::<StoreClock>().is_none());
}
