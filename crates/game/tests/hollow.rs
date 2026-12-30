//! FATE-50 acceptance (Plane spec 07a §11): Skitters catch a pickup at
//! 50 km/h and lose it at 90 km/h; a nest refills only after its respawn
//! time; a pickup rams through a nest, the same every run. On the flow-field
//! grid, which `nav.navmesh: false` still picks; `hollow_navmesh.rs` covers the
//! navmesh.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::ai::{Drone, HollowBrain, HollowFile, HollowLedger, PlayerViews, ViewCone};
use fate_game::scenarios::{self, HollowProbe, RESPAWN_NEST_AT, RESPAWN_S, STRIKE_TICK};

fn build(id: &str) -> (App, Box<dyn scenarios::Scenario>) {
    let mut s = scenarios::make(id).expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    app.world.resource_mut::<HollowFile>().nav.navmesh = false;
    (app, s)
}

fn step(app: &mut App, s: &mut Box<dyn scenarios::Scenario>, from: u32, ticks: u32) {
    for t in from..from + ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
}

fn run(id: &str) -> App {
    let (mut app, mut s) = build(id);
    let n = s.default_ticks();
    step(&mut app, &mut s, 0, n);
    app
}

#[test]
fn skitters_catch_a_pickup_at_50_kmh() {
    let app = run("test.hollow.chase50");
    let p = app.world.resource::<HollowProbe>();
    let at_speed = p.speed.iter().rev().take(600).all(|v| *v > 12.5);
    assert!(at_speed, "the pickup holds 50 km/h");
    assert!(p.stats.attacks >= 3, "attacks {}", p.stats.attacks);
    assert!(p.engaged.iter().any(|n| *n >= 5), "most of the pack chases");
}

#[test]
fn skitters_lose_a_pickup_at_90_kmh_and_go_home() {
    let mut app = run("test.hollow.chase90");
    let p = app.world.resource::<HollowProbe>().clone();
    assert!(
        p.speed.iter().rev().take(600).all(|v| *v > 23.0),
        "the pickup holds 90 km/h"
    );
    assert!(p.engaged.iter().any(|n| *n > 0), "they gave chase");
    assert_eq!(p.stats.attacks, 0, "no Skitter landed a hit");
    let last = p.resting.last().copied().unwrap_or(0);
    assert_eq!(last, *p.alive.last().unwrap(), "every Skitter gave up");
    let homeward = app
        .world
        .query::<&Drone>()
        .iter(&app.world)
        .all(|d| matches!(d.brain, HollowBrain::Return | HollowBrain::Dormant));
    assert!(homeward);
}

#[test]
fn a_cleared_nest_refills_after_its_respawn_time_and_not_in_view() {
    let app = run("test.hollow.respawn");
    let p = app.world.resource::<HollowProbe>();
    assert_eq!(p.nest[1], 1, "awake from the start");
    let cleared = p.nest.iter().position(|s| *s == 2).expect("cleared");
    assert_eq!(cleared as u32, STRIKE_TICK);
    let back = p.nest.iter().rposition(|s| *s == 2).unwrap() + 1;
    let wait = fate_game::ai::ticks(RESPAWN_S) as usize;
    assert!(
        back - cleared >= wait,
        "refilled after {} ticks",
        back - cleared
    );
    assert_eq!(p.nest.last(), Some(&1), "awake again");
    assert!(*p.alive.last().unwrap() >= 4);
    let ledger = app.world.resource::<HollowLedger>();
    let kills: u16 = ledger.kills.values().sum();
    assert_eq!(kills as u32, p.stats.killed, "every kill is claimable");
    assert!(p.stats.killed >= 4);

    // With the player's camera on the nest it waits.
    let (mut app, mut s) = build("test.hollow.respawn");
    let pos = fate_core::Vec3::new(0.0, 1.5, 0.0);
    app.world.insert_resource(PlayerViews(vec![ViewCone {
        pos,
        dir: (RESPAWN_NEST_AT - pos).normalize(),
        cos_half: 0.7,
        range_m: 500.0,
    }]));
    step(&mut app, &mut s, 0, 240);
    let p = app.world.resource::<HollowProbe>();
    assert!(p.nest.iter().all(|s| *s == 0), "never spawned in view");
}

#[test]
fn a_pickup_rams_through_a_nest_the_same_every_run() {
    let a = run("test.hollow.nest");
    let b = run("test.hollow.nest");
    let (pa, pb) = (
        a.world.resource::<HollowProbe>(),
        b.world.resource::<HollowProbe>(),
    );
    assert_eq!(pa, pb);
    assert_eq!(
        fate_game::physics::state_hash(&a),
        fate_game::physics::state_hash(&b)
    );
    assert!(pa.stats.spawned >= 4);
    assert!(pa.stats.rammed >= 1, "{:?}", pa.stats);
    assert!(pa.stats.attacks >= 1, "{:?}", pa.stats);
    assert!(pa.stats.peak_active <= 24);
}

#[test]
fn rounds_kill_skitters_and_their_hits_land_on_the_pickup_through_armour() {
    let a = run("test.hollow.gunfight");
    let p = a.world.resource::<HollowProbe>().clone();
    assert!(p.rounds_hit > 0, "rounds hit drones");
    assert!(p.stats.killed >= 2, "{:?}", p.stats);
    let ledger = a.world.resource::<HollowLedger>();
    let kills: u16 = ledger.kills.values().sum();
    assert_eq!(
        kills as u32, p.stats.killed,
        "gun kills are credited to the shooter"
    );
    assert!(p.vehicle_hits > 0, "survivors reach the pickup and hit it");
    assert!(p.vehicle_damage > 0.0);
    assert!(
        p.vehicle_damage <= p.stats.damage_dealt + 1e-3,
        "armour only takes damage away"
    );
    // The same every run.
    let b = run("test.hollow.gunfight");
    assert_eq!(&p, b.world.resource::<HollowProbe>());
    assert_eq!(
        fate_game::physics::state_hash(&a),
        fate_game::physics::state_hash(&b)
    );
}
