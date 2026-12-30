//! The Hollow on the navmesh (FATE-126), with `nav.navmesh` on: the FATE-50
//! acceptance still holds, and a pack finds its way round walls. A dig in
//! their way is in `nav_dirty.rs`.

use fate_core::{App, CurrentInputs, Quat, Tick, Vec3};
use fate_game::ai::{Drone, HollowBrain, HollowFile, HollowNoise, HollowWorld};
use fate_game::scenarios::{self, GUNFIGHT_FIRE_FROM, HollowProbe, fixed_box};
use fate_sim::vehicle::Surface;

fn build(id: &str) -> (App, Box<dyn scenarios::Scenario>) {
    let mut s = scenarios::make(id).expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    app.world.resource_mut::<HollowFile>().nav.navmesh = true;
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
    assert!(p.speed.iter().rev().take(600).all(|v| *v > 12.5));
    assert!(p.stats.attacks >= 3, "attacks {}", p.stats.attacks);
    assert!(p.engaged.iter().any(|n| *n >= 5), "most of the pack chases");
}

#[test]
fn skitters_lose_a_pickup_at_90_kmh_and_go_home() {
    let mut app = run("test.hollow.chase90");
    let p = app.world.resource::<HollowProbe>().clone();
    assert!(p.engaged.iter().any(|n| *n > 0), "they gave chase");
    assert_eq!(p.stats.attacks, 0, "no Skitter landed a hit");
    let homeward = app
        .world
        .query::<&Drone>()
        .iter(&app.world)
        .all(|d| matches!(d.brain, HollowBrain::Return | HollowBrain::Dormant));
    assert!(homeward);
}

#[test]
fn a_nest_fight_is_the_same_every_run() {
    let (a, b) = (run("test.hollow.nest"), run("test.hollow.nest"));
    let probe = |a: &App| a.world.resource::<HollowProbe>().clone();
    assert_eq!(probe(&a), probe(&b));
    assert_eq!(
        fate_game::physics::state_hash(&a),
        fate_game::physics::state_hash(&b)
    );
    let s = probe(&a).stats;
    assert!(s.rammed >= 1 && s.attacks >= 1, "{s:?}");
}

/// A pack behind a U of walls that opens away from the pickup: the straight
/// line leads into its closed end.
#[test]
fn a_pack_walks_out_of_a_dead_end() {
    let (mut app, mut s) = build("test.hollow.gunfight");
    // Nobody shoots, sees or is rammed; they hear one shot.
    {
        let mut f = app.world.resource_mut::<HollowFile>();
        f.senses.lose_target_s = 1e3;
        f.ram.min_kmh = f32::MAX;
    }
    for (half, at) in [
        (Vec3::new(8.0, 2.0, 0.5), Vec3::new(0.0, 2.0, -45.0)),
        (Vec3::new(0.5, 2.0, 6.5), Vec3::new(-8.0, 2.0, -51.5)),
        (Vec3::new(0.5, 2.0, 6.5), Vec3::new(8.0, 2.0, -51.5)),
    ] {
        fixed_box(&mut app, half, at, Quat::IDENTITY, Surface::Asphalt);
    }
    // Let the tiles stream in, then make the noise.
    step(&mut app, &mut s, 0, 90);
    app.world
        .resource_mut::<HollowNoise>()
        .0
        .push(Vec3::new(0.0, 0.0, -60.0));
    let mut inside = 0;
    for t in 90..GUNFIGHT_FIRE_FROM + 270 {
        // The gunner holds fire throughout.
        app.world
            .insert_resource(CurrentInputs(s.inputs(Tick(t.min(100)))));
        app.step_ticks(1);
        for d in app.world.query::<&Drone>().iter(&app.world) {
            let (x, z) = (d.pos.x.abs(), d.pos.z);
            let wall = (x < 8.5 && (z + 45.0).abs() < 0.5)
                || ((x - 8.0).abs() < 0.5 && (z + 51.5).abs() < 6.5);
            inside += u32::from(wall);
        }
    }
    assert_eq!(inside, 0, "nobody runs through a wall");
    let hw = app.world.resource::<HollowWorld>();
    assert_eq!(hw.swarm.as_ref().expect("on").crowd.agents().count(), 6);
    let near = app
        .world
        .query::<&Drone>()
        .iter(&app.world)
        .filter(|d| d.pos.length() < 10.0)
        .count();
    assert_eq!(near, 6, "everyone reached the pickup");
}
