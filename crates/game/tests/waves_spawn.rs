//! FATE-50 part 3: Hollow waves obey the nest spawn rules. No drone spawns
//! within `min_player_m` of a player or inside a camera's view, and a wave
//! spawns at most the room under the 24-drone cap; the rest wait for the
//! next wave.

use bevy_ecs::prelude::*;
use fate_core::{App, Vec3};
use fate_game::ai::{Drone, HollowFile, PlayerViews, ViewCone};
use fate_game::physics::Physics;
use fate_game::vehicle::Vehicles;
use fate_game::waves::{HollowSpawner, WaveRequest, WaveSpawner};
use fate_sim::PhysicsWorld;

/// `test.hollow.chase50`: a driven pickup at the origin and 10 Skitters
/// 264 m away (inside the 300 m that counts toward the cap).
fn world() -> App {
    let mut s = fate_game::scenarios::make("test.hollow.chase50").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    app.step_ticks(1);
    app
}

fn wave(n: u32) -> WaveRequest {
    WaveRequest {
        hold: "h".into(),
        wave: 0,
        enemies: vec![("hollow.skitter".into(), n)],
        centre: Vec3::ZERO,
        radius_m: 25.0,
        tick: 1,
        seed: 7,
    }
}

fn pickup(app: &App) -> Vec3 {
    let v = app.world.resource::<Vehicles>();
    let p = app.world.resource::<Physics>();
    p.world.body_state(v.0[0].assembly.root).pos
}

fn pos(app: &App, e: Entity) -> Vec3 {
    app.world.get::<Drone>(e).expect("a drone").pos
}

#[test]
fn a_wave_never_spawns_near_a_player_or_in_view() {
    let mut app = world();
    let min = app.world.resource::<HollowFile>().spawn.min_player_m;
    let me = pickup(&app);
    let view = ViewCone {
        pos: me,
        dir: Vec3::X,
        cos_half: 0.5,
        range_m: 500.0,
    };
    app.world.insert_resource(PlayerViews(vec![view]));
    let mut s = HollowSpawner::default();
    let got = s.spawn(&mut app.world, &wave(8));
    assert_eq!(got.len(), 8);
    for e in got {
        let p = pos(&app, e);
        let flat = Vec3::new(p.x - me.x, 0.0, p.z - me.z);
        assert!(flat.length() >= min - 1.5, "{} m", flat.length());
        let d = p - view.pos;
        assert!(
            d.dot(view.dir) < view.cos_half * d.length(),
            "in view at {p:?}"
        );
    }
}

#[test]
fn the_cap_holds_the_rest_for_the_next_wave() {
    let mut app = world();
    let cap = app.world.resource::<HollowFile>().spawn.max_active;
    let mut s = HollowSpawner::default();
    // 10 Skitters already count: room for cap − 10.
    let first = s.spawn(&mut app.world, &wave(20));
    assert_eq!(first.len() as u32, cap - 10);
    let held: u32 = s.held.iter().map(|(_, n)| n).sum();
    assert_eq!(held, 20 - (cap - 10));
    // No room: the next (empty) wave places none and keeps holding.
    let none = s.spawn(
        &mut app.world,
        &WaveRequest {
            enemies: vec![],
            ..wave(0)
        },
    );
    assert!(none.is_empty());
    // The first wave's drones die: the held ones arrive with the next wave.
    for e in first {
        let body = app.world.get::<Drone>(e).unwrap().body;
        app.world.resource_mut::<Physics>().world.remove_body(body);
        app.world.despawn(e);
    }
    let later = s.spawn(
        &mut app.world,
        &WaveRequest {
            enemies: vec![],
            ..wave(0)
        },
    );
    assert_eq!(later.len() as u32, held);
    assert!(s.held.is_empty());
}
