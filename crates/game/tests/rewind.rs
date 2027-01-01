//! FATE-57: a rewound simulation re-runs exactly. Save at tick S, run on to
//! S + 20, load, re-run the same inputs: the state hash at S + 20 matches,
//! bit for bit.

use fate_game::physics::Physics;
use fate_game::sim_host::SimHost;
use fate_sim::PhysicsWorld;

/// Runs `id` to `save_at`, saves, runs 20 more, loads, re-runs them.
/// Returns the first tick that differs, if any, and whether the drive
/// changed the state at all over the 20 ticks.
fn rewind(id: &str, save_at: u32) -> (Option<u32>, bool) {
    let mut host = SimHost::new(id, 7).expect("scenario");
    for _ in 0..save_at {
        let i = host.scripted_inputs();
        host.step(i);
    }
    let saved = host.save_rewind();
    let at_save = host.hash();
    let (mut inputs, mut hashes) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let i = host.scripted_inputs();
        inputs.push(i.clone());
        host.step(i);
        hashes.push(host.hash());
    }
    host.load_rewind(&saved);
    assert_eq!(host.tick().0, save_at);
    assert_eq!(
        host.hash(),
        at_save,
        "{id}: state immediately after restoring tick {save_at}"
    );
    for (k, i) in inputs.into_iter().enumerate() {
        host.step(i);
        if host.hash() != hashes[k] {
            return (Some(save_at + k as u32 + 1), hashes[19] != at_save);
        }
    }
    (None, hashes[19] != at_save)
}

#[test]
fn art_pickup_rewinds_bit_for_bit() {
    for id in ["smoke.pickup_art", "test.pickup.slalom", "test.wreck.wall"] {
        for at in [60, 240, 500] {
            let (diff, _) = rewind(id, at);
            assert_eq!(
                diff, None,
                "{id}: first differing tick after restoring {at}"
            );
        }
    }
}

#[test]
fn a_rewound_drive_reruns_bit_for_bit() {
    // Launch, cruise and a later point of the drive (gear changes included).
    for at in [60, 240, 500] {
        let (diff, moved) = rewind("test.longdrive", at);
        assert!(moved, "the vehicle must be driving at {at}");
        assert_eq!(diff, None, "first differing tick after rewinding to {at}");
    }
}

/// The bots' inputs without the trigger: guns, damage and score are the
/// server's and are not part of a rewind.
fn driving_only(host: &mut SimHost) -> Vec<fate_core::InputFrame> {
    let mut inputs = host.scripted_inputs();
    for f in &mut inputs {
        f.buttons &= !fate_game::weapons::BUTTON_FIRE;
    }
    inputs
}

/// The chunks that have a terrain collider.
fn colliders(host: &SimHost) -> Vec<(fate_world::voxel::ChunkCoord, u32)> {
    let t = host.app.world.resource::<fate_game::terrain::Terrain>();
    t.colliders.live().collect()
}

/// The health of every part of every vehicle.
fn health(host: &SimHost) -> Vec<f32> {
    let vehicles = host.app.world.resource::<fate_game::vehicle::Vehicles>();
    let parts = vehicles.0.iter().flat_map(|v| &v.assembly.parts);
    parts.map(|p| p.health).collect()
}

/// Vehicles on voxel ground get and lose terrain colliders as they drive.
/// After a rewind the terrain still knows which bodies are its own, and
/// swaps the same ones again. The world goes back 20 ticks 30 times while
/// the bots drive off, as a networked client's does with every correction.
/// Damage and what falls off are not rewound, so the full state is compared
/// up to the first damage, and the colliders all the way.
#[test]
fn a_rewind_on_voxel_ground_keeps_the_terrains_colliders() {
    let mut host = SimHost::new("test.brawl.bots12", 7).expect("scenario");
    let whole = health(&host);
    let (mut changed, mut compared) = (0, 0);
    for _ in 0..30 {
        let saved = host.save_rewind();
        let at = host.tick().0;
        let before = colliders(&host);
        let mut first = Vec::new();
        for _ in 0..20 {
            let i = driving_only(&mut host);
            host.step(i.clone());
            let hash = (health(&host) == whole).then(|| host.hash());
            first.push((i, hash, colliders(&host)));
        }
        changed += usize::from(colliders(&host) != before);
        host.load_rewind(&saved);
        assert!(colliders(&host) == before, "colliders back at tick {at}");
        for (k, (i, hash, live)) in first.into_iter().enumerate() {
            host.step(i);
            let tick = at + k as u32 + 1;
            assert!(colliders(&host) == live, "colliders at tick {tick}");
            if let Some(hash) = hash {
                assert_eq!(host.hash(), hash, "state at tick {tick}");
                compared += 1;
            }
        }
    }
    assert!(changed > 5, "the drive swaps colliders: {changed} of 30");
    assert!(compared > 200, "ticks before the first damage: {compared}");
}

/// A client that joins a match under way takes the server's bodies, so it
/// must also take which of them are terrain. It plays on for 10 s.
#[test]
fn a_late_joiner_on_voxel_ground_knows_the_terrains_colliders() {
    let id = "test.brawl.bots12";
    let mut server = SimHost::new(id, 7).expect("scenario");
    for _ in 0..600 {
        let i = server.scripted_inputs();
        server.step(i);
    }
    let bytes = fate_game::rewind::capture_world(&server.app.world);
    let mut late = SimHost::new(id, 7).expect("scenario");
    let loaded = fate_game::rewind::load_world(&mut late.app.world, &bytes).expect("loads");
    assert_eq!(loaded.tick, 600);
    assert!(
        colliders(&server) == colliders(&late),
        "the same chunks have colliders"
    );
    for _ in 0..600 {
        let i = late.scripted_inputs();
        late.step(i);
    }
}

/// A saved state is of no use once an entity has got or lost a physics body:
/// a respawned vehicle has none in it. A networked client asks before it
/// loads one.
#[test]
fn a_state_does_not_fit_once_a_vehicle_came_or_went() {
    let mut host = SimHost::new("test.brawl.bots12", 7).expect("scenario");
    let run = |host: &mut SimHost| {
        for _ in 0..20 {
            let i = driving_only(host);
            host.step(i);
        }
    };
    run(&mut host);
    let saved = host.save_rewind();
    run(&mut host);
    assert!(saved.fits(&host.app.world), "driving changes nothing");
    let world = &mut host.app.world;
    let gone = world.resource::<fate_game::vehicle::Vehicles>().0[3].entity;
    fate_game::vehicle::despawn_vehicle(world, gone);
    assert!(!saved.fits(world), "a vehicle went");
    let saved = host.save_rewind();
    let world = &mut host.app.world;
    let def = world.resource::<fate_game::brawl::BrawlRespawn>().0.clone();
    let at = fate_sim::Isometry::from_pos(fate_core::Vec3::new(0.0, 3.0, 40.0));
    fate_game::vehicle::spawn_vehicle_in(world, &def, fate_game::garage::library(), at)
        .expect("builds");
    assert!(!saved.fits(world), "a vehicle came");
    assert!(host.save_rewind().fits(&host.app.world));
}

/// The soil clumps: how long each has lain still and lived.
fn clumps(host: &SimHost) -> Vec<(u32, u32, u32)> {
    let t = host.app.world.resource::<fate_game::terrain::Terrain>();
    let one = |c: &fate_game::terrain::Clump| (c.body.0, c.rest_ticks, c.age_ticks);
    t.clumps.iter().map(one).collect()
}

/// The explosion at tick 240 of the dig drive throws soil clumps, which
/// settle into the ground from about 2 s later. From tick 370 (the last dig
/// is over) the world goes back 10 ticks from every tick until all have
/// settled. Where the saved state still fits, the clumps' own counters go
/// back too, so they settle on the same ticks; a state from either side of a
/// clump settling, or of its body going a tick later, does not fit.
#[test]
fn a_rewind_keeps_the_soil_clumps() {
    let mut host = SimHost::new("test.dig.drive", 7).expect("scenario");
    let step = |host: &mut SimHost| {
        let i = host.scripted_inputs();
        host.step(i);
    };
    while host.tick().0 < 370 {
        step(&mut host);
    }
    assert!(!clumps(&host).is_empty(), "clumps lie about");
    // Every body but the terrain's own: the voxel world is not rewound, so
    // chunks that streamed in meanwhile get their colliders sooner.
    let bodies = |h: &SimHost| {
        let terrain = h.app.world.resource::<fate_game::terrain::Terrain>();
        let world = &h.app.world.resource::<Physics>().world;
        (0..4096)
            .map(fate_sim::BodyHandle)
            .filter(|b| world.body_exists(*b) && !terrain.colliders.owns(*b))
            .map(|b| (b.0, world.body_state(b)))
            .collect::<Vec<_>>()
    };
    let (mut fitted, mut refused) = (0, 0);
    while !clumps(&host).is_empty() && host.tick().0 < 1500 {
        let saved = host.save_rewind();
        let (at, before) = (host.tick().0, (clumps(&host), bodies(&host)));
        let mut first = Vec::new();
        for _ in 0..10 {
            step(&mut host);
            first.push((clumps(&host), bodies(&host)));
            if !saved.fits(&host.app.world) {
                break;
            }
        }
        if !saved.fits(&host.app.world) {
            refused += 1;
            continue;
        }
        fitted += 1;
        host.load_rewind(&saved);
        assert!(
            (clumps(&host), bodies(&host)) == before,
            "back at tick {at}"
        );
        for (k, then) in first.into_iter().enumerate() {
            step(&mut host);
            let tick = at + k as u32 + 1;
            assert_eq!(clumps(&host), then.0, "clumps at tick {tick}");
            assert!(bodies(&host) == then.1, "bodies at tick {tick}");
        }
    }
    assert!(clumps(&host).is_empty(), "all settled");
    assert!(fitted > 5 && refused > 1, "{fitted} fitted, {refused} not");
}

/// A client that comes in after respawns takes the vehicles there are now,
/// not the ones its scene started with: the same drivers, each vehicle on
/// its own bodies, with the same parts on, and nothing left over. It plays
/// on for 5 s.
#[test]
fn a_late_joiner_after_respawns_has_the_vehicles_there_are_now() {
    use fate_game::replicate::{NetId, NetIds};
    use fate_game::vehicle::{DriverInput, Vehicles};
    let id = "test.brawl.bots12";
    let mut server = SimHost::new(id, 7).expect("scenario");
    NetIds::update(&mut server.app.world);
    let respawns = |h: &SimHost| {
        h.app
            .world
            .resource::<fate_game::brawl::BrawlRun>()
            .respawns
    };
    // Until some have respawned and their husks are gone.
    let mut gone = 0;
    while (respawns(&server) < 4 || gone < 2) && server.tick().0 < 12_000 {
        let i = server.scripted_inputs();
        server.step(i);
        gone += NetIds::update(&mut server.app.world).despawned.len();
    }
    assert!(respawns(&server) >= 4 && gone >= 2);
    let bytes = fate_game::rewind::capture_world(&server.app.world);
    let mut late = SimHost::new(id, 7).expect("scenario");
    late.app
        .world
        .insert_resource(fate_game::damage::ServerAuthority);
    let loaded = fate_game::rewind::load_world(&mut late.app.world, &bytes).expect("loads");
    type Seen = (Option<usize>, Vec<(bool, Option<fate_sim::BodyState>)>);
    let see = |h: &SimHost, e: bevy_ecs::entity::Entity| -> Seen {
        let w = &h.app.world;
        let v = w.resource::<Vehicles>();
        let v = v.0.iter().find(|v| v.entity == e).expect("a vehicle");
        let p = &w.resource::<Physics>().world;
        let part = |p2: &fate_sim::vehicle::AssembledPart| {
            let live = p.body_exists(p2.body);
            (p2.attached, live.then(|| p.body_state(p2.body)))
        };
        (
            w.get::<DriverInput>(e).map(|d| d.0),
            v.assembly.parts.iter().map(part).collect(),
        )
    };
    let ids = server.app.world.resource::<NetIds>();
    let count = |h: &SimHost| h.app.world.resource::<Vehicles>().0.len();
    assert_eq!(count(&late), count(&server));
    assert_eq!(loaded.vehicles.len(), count(&server));
    assert!(
        loaded.vehicles.iter().any(|(id, _)| id.0 >= 12),
        "a fresh one"
    );
    for &(NetId(id), e) in &loaded.vehicles {
        let there = ids.entity(NetId(id)).expect("the server has it");
        assert!(see(&late, e) == see(&server, there), "vehicle {id}");
    }
    for _ in 0..300 {
        let i = late.scripted_inputs();
        late.step(i);
    }
}
