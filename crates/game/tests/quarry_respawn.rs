//! FATE-63: a respawn in Quarry Rush needs a clear spot, as in Scrapyard
//! Brawl (`brawl_respawn.rs`), so a player wrecked on their own spawn point
//! is not put into their own husk and wrecked again.

use bevy_ecs::entity::Entity;
use fate_core::{InputFrame, Vec3};
use fate_game::activity::MatchClock;
use fate_game::damage::{Wrecked, set_part_state};
use fate_game::physics::Physics;
use fate_game::quarry::QuarryRun;
use fate_game::sim_host::SimHost;
use fate_game::vehicle::{BUTTON_HANDBRAKE, DriverInput, Vehicles, despawn_vehicle};
use fate_sim::PhysicsWorld;

/// The quarry with six players parked where they started, in play.
fn quarry() -> SimHost {
    let mut host = SimHost::new("test.quarry.rush6", 7).expect("scenario");
    step(&mut host, 180);
    let clock = host.app.world.resource::<MatchClock>();
    assert!(clock.running_from.is_some(), "in play");
    host
}

fn step(host: &mut SimHost, ticks: u32) {
    let parked = InputFrame {
        brake: 255,
        buttons: BUTTON_HANDBRAKE,
        ..Default::default()
    };
    for _ in 0..ticks {
        host.step(vec![parked; 6]);
    }
}

/// The vehicle `slot` drives, and where it is.
fn driven(host: &SimHost, slot: usize) -> (Entity, Vec3) {
    let w = &host.app.world;
    let mut vs = w.resource::<Vehicles>().0.iter();
    let v = vs
        .find(|v| w.get::<DriverInput>(v.entity).is_some_and(|d| d.0 == slot))
        .expect("a vehicle");
    let p = &w.resource::<Physics>().world;
    (v.entity, p.body_state(v.assembly.root).pos)
}

fn wreck(host: &mut SimHost, slot: usize) -> Entity {
    let e = driven(host, slot).0;
    set_part_state(&mut host.app.world, e, 0, 0.0, true);
    step(host, 1);
    assert!(host.app.world.get::<Wrecked>(e).is_some(), "wrecked");
    e
}

fn flat(a: Vec3, b: Vec3) -> f32 {
    libm::hypotf(a.x - b.x, a.z - b.z)
}

#[test]
fn wrecked_on_their_own_spawn_they_respawn_at_the_next_clear_one() {
    let mut host = quarry();
    let run = host.app.world.resource::<QuarryRun>();
    let (def, spawns) = (run.def.clone(), run.layout.spawns.clone());
    // Slot 3's place, next to slot 2's, is free. The others are taken.
    let empty = driven(&host, 3).0;
    despawn_vehicle(&mut host.app.world, empty);
    let husk = wreck(&mut host, 2);
    step(&mut host, 60 * def.respawn_s as u32 + 5);
    let (fresh, at) = driven(&host, 2);
    assert_ne!(fresh, husk, "respawned on time");
    assert!(flat(at, spawns[3]) < 1.0, "at {at}, not {}", spawns[3]);
    // The husk lies there for the rest of its 20 s, and nobody is wrecked.
    assert!(host.app.world.get_entity(husk).is_ok());
    step(&mut host, 60 * def.wreck_clear_s as u32);
    assert!(host.app.world.get_entity(husk).is_err(), "cleared away");
    assert_eq!(driven(&host, 2).0, fresh);
    assert!(host.app.world.get::<Wrecked>(fresh).is_none());
    assert_eq!(host.app.world.resource::<QuarryRun>().respawns, 1);
}

#[test]
fn with_no_clear_spot_a_respawn_waits_for_one() {
    let mut host = quarry();
    let run = host.app.world.resource::<QuarryRun>();
    let (def, spawns) = (run.def.clone(), run.layout.spawns.clone());
    let husk = wreck(&mut host, 2);
    // Every spot has a parked vehicle or the husk.
    step(&mut host, 60 * (def.wreck_clear_s as u32 - 1));
    assert_eq!(driven(&host, 2).0, husk, "still waiting");
    // The husk's time is up: it goes, and its player gets the place between
    // two parked neighbours.
    step(&mut host, 70);
    let (fresh, at) = driven(&host, 2);
    assert_ne!(fresh, husk);
    assert!(host.app.world.get_entity(husk).is_err(), "cleared away");
    assert!(flat(at, spawns[2]) < 1.0, "at {at}");
    step(&mut host, 300);
    assert_eq!(driven(&host, 2).0, fresh);
    assert!(host.app.world.get::<Wrecked>(fresh).is_none());
    assert_eq!(host.app.world.resource::<QuarryRun>().respawns, 1);
}
