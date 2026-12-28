//! FATE-131 round 2b: the vendored rapier3d's per-group substeps in scenes
//! with multibody joints (every vehicle's wheel hubs). Extra solver
//! iterations on one vehicle (the impact boost, ADR 0005) must cost only that
//! vehicle: a second vehicle in another lane, not touching it, comes out
//! bit-identical to the same run with no boost at all. Unpatched 0.36.1
//! solved every body at the boosted substep count in such scenes, so the
//! second vehicle's state changed with the first one's boost. The patched
//! solver is also the same on a repeat run.
//!
//! `cargo test --release -p fate-game --test solver_groups`.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::physics::{self, Physics};
use fate_game::vehicle::{self, DriverInput, GroundSurfaces, Vehicles};
use fate_sim::vehicle::Surface;
use fate_sim::{
    BodyDesc, BodyKind, BodyState, ColliderDesc, CollisionGroups, Isometry, PhysicsWorld, Shape,
    groups,
};

const TICKS: u32 = 600;

/// Two art pickups 12 m apart driving straight; vehicle 0's parts get
/// `boost` extra solver iterations for the whole run. Returns vehicle 1's
/// root state after `TICKS` ticks, and a state hash of the run.
fn run(boost: u32) -> (BodyState, u64) {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    let ground = {
        let half = Vec3::new(40.0, 0.5, 300.0);
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::new(0.0, -0.5, -250.0),
            rot: Quat::IDENTITY,
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(half));
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
        g
    };
    app.world
        .resource_mut::<GroundSurfaces>()
        .by_body
        .insert(ground, Surface::Asphalt);
    let lib = fate_game::content::library().expect("parts");
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").expect("pickup");
    for i in 0..2 {
        let e = vehicle::spawn_vehicle(
            &mut app,
            &def,
            &lib,
            Isometry::from_pos(Vec3::new(i as f32 * 12.0, 0.05, 0.0)),
        )
        .expect("spawn");
        app.world.entity_mut(e).insert(DriverInput(i));
    }
    let parts: Vec<_> = app.world.resource::<Vehicles>().0[0]
        .assembly
        .parts
        .iter()
        .map(|p| p.body)
        .collect();
    {
        let mut p = app.world.resource_mut::<Physics>();
        for b in parts {
            p.world.set_extra_solver_iterations(b, boost);
        }
    }
    let other = app.world.resource::<Vehicles>().0[1].assembly.root;
    let drive = InputFrame {
        throttle: InputFrame::axis(0.6),
        ..Default::default()
    };
    let mut hash = 0u64;
    for t in 0..TICKS {
        app.world.insert_resource(CurrentInputs(vec![drive, drive]));
        app.step_ticks(1);
        if t % 60 == 59 {
            hash = hash.rotate_left(7) ^ app.world.resource::<Physics>().world.state_hash();
        }
    }
    let state = app.world.resource::<Physics>().world.body_state(other);
    (state, hash)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_boost_on_one_vehicle_leaves_another_vehicle_unchanged() {
    let (plain, _) = run(0);
    let (boosted, hash_a) = run(2);
    // The other vehicle, in its own lane, is solved in its own group.
    assert_eq!(plain.pos.to_array(), boosted.pos.to_array(), "position");
    assert_eq!(plain.rot.to_array(), boosted.rot.to_array(), "rotation");
    assert_eq!(
        plain.lin_vel.to_array(),
        boosted.lin_vel.to_array(),
        "velocity"
    );
    // It moved: the comparison is not of two parked vehicles.
    assert!(plain.pos.z < -20.0, "{:?}", plain.pos);
    // And the patched solver repeats exactly.
    let (_, hash_b) = run(2);
    assert_eq!(hash_a, hash_b);
}
