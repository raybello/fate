//! The replicated view (FATE-157) reads a live scene and never changes it.

use fate_core::WorldOrigin;
use fate_game::replicate::{Detail, NetIds, NetKind, replicas};
use fate_game::scenarios;
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

fn run(id: &str, ticks: u32, observe: bool) -> (fate_core::App, u64) {
    let mut app = fate_core::App::new();
    let mut s = scenarios::make(id).expect("scenario");
    s.build(&mut app, 7);
    for t in 0..ticks {
        let inputs = s.inputs(fate_core::Tick(t));
        app.world.insert_resource(fate_core::CurrentInputs(inputs));
        app.step_ticks(1);
        if observe {
            NetIds::update(&mut app.world);
            assert!(!replicas(&app.world).is_empty());
        }
    }
    let hash = fate_game::physics::state_hash(&app);
    (app, hash)
}

#[test]
fn observing_a_scene_leaves_its_hash_alone() {
    let (_, plain) = run("smoke.pickup_art", 90, false);
    let (_, observed) = run("smoke.pickup_art", 90, true);
    assert_eq!(plain, observed);
}

#[test]
fn a_vehicles_replica_matches_its_simulated_state() {
    let (app, _) = run("smoke.pickup_art", 90, true);
    let all = replicas(&app.world);
    let r = all
        .iter()
        .find(|r| matches!(r.detail, Detail::Vehicle(_)))
        .expect("a vehicle");
    let Detail::Vehicle(v) = &r.detail else {
        unreachable!()
    };
    let entry = &app.world.resource::<Vehicles>().0[0];
    let frame = app
        .world
        .resource::<fate_game::physics::Physics>()
        .world
        .body_state(entry.assembly.root);
    let origin = app
        .world
        .get_resource::<WorldOrigin>()
        .copied()
        .unwrap_or_default();
    assert!((origin.to_local(r.motion.pos) - frame.pos).length() < 1e-4);
    assert_eq!(r.motion.lin_vel, frame.lin_vel);
    assert_eq!(v.wheels.len(), entry.assembly.wheels.len());
    assert_eq!(v.parts.len(), entry.assembly.parts.len());
    assert!(v.parts.iter().all(|p| p.attached && p.health > 0.0));
}

#[test]
fn drones_get_ids_and_heading() {
    let (app, _) = run("test.hollow.gunfight", 5, true);
    let ids = app.world.resource::<NetIds>();
    assert!(ids.iter().any(|(_, _, k)| k == NetKind::Drone));
    for r in replicas(&app.world) {
        if let Detail::Drone { hp, .. } = r.detail {
            assert!(hp > 0.0);
            assert!((r.motion.rot.length() - 1.0).abs() < 1e-5);
        }
    }
}
