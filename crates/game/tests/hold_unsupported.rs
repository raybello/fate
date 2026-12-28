//! FATE-139: loose dynamic bodies far from the player do not fall through
//! the terrain. A crate, a debris chunk and a parked pickup (LOD does not
//! manage it here) are placed 500 m from the player's pickup, where no
//! terrain collider is live. After 10 minutes they are at the same height;
//! when the player arrives (residency and colliders follow it there), they
//! are let go and rest on the ground.
//!
//! `cargo test --release -p fate-game --test hold_unsupported`.

use fate_core::{App, CurrentInputs, Quat, Vec3};
use fate_game::physics::{self, Physics};
use fate_game::terrain::{self, Held, Terrain};
use fate_game::vehicle::{self, DriverInput, Vehicles};
use fate_sim::{Isometry, PhysicsWorld, Shape};
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, WorldData};

const GROUND: f32 = 4.25;
const FAR: f32 = 500.0;
const PICKUP: &str = "vehicle.pickup_4x4_art";

fn y(app: &App, b: fate_sim::BodyHandle) -> f32 {
    app.world.resource::<Physics>().world.body_state(b).pos.y
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn far_bodies_hold_their_height_until_the_player_arrives() {
    let mut app = App::new();
    physics::install(&mut app);
    let world = WorldData::new(
        7,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Dirt,
            top_depth: 0.6,
            below: Material::Rock,
        }),
    );
    terrain::install(&mut app, Terrain::new(world));
    vehicle::install(&mut app);
    let def = fate_game::content::vehicle(PICKUP).expect("pickup");
    let lib = fate_game::garage::library();
    let home = vehicle::spawn_vehicle(
        &mut app,
        &def,
        lib,
        Isometry::from_pos(Vec3::new(0.0, GROUND + 0.02, 0.0)),
    )
    .expect("the player's pickup");
    app.world.entity_mut(home).insert(DriverInput(0));
    let player = app.world.resource::<Vehicles>().0[0].assembly.root;
    app.world
        .resource_mut::<Terrain>()
        .focus
        .push((player, false));
    // 500 m away: a crate, a debris chunk and a parked pickup.
    let (crate_body, _) = fate_game::possess::spawn_crate(
        &mut app,
        Vec3::new(FAR, GROUND + 0.3, 0.0),
        Vec3::splat(0.3),
        40.0,
    );
    let debris = {
        let half = Vec3::new(0.4, 0.15, 0.25);
        let b = {
            let mut p = app.world.resource_mut::<Physics>();
            let b = p.world.add_body(&fate_sim::BodyDesc {
                pos: Vec3::new(FAR, GROUND + 0.15, 4.0),
                rot: Quat::from_rotation_y(0.4),
                mass: Some(12.0),
                ..Default::default()
            });
            p.world
                .add_collider(b, &fate_sim::ColliderDesc::new(Shape::Cuboid(half)));
            b
        };
        physics::track(
            &mut app,
            b,
            fate_sim::BodyKind::Dynamic,
            vec![(Shape::Cuboid(half), Isometry::IDENTITY)],
        );
        b
    };
    vehicle::spawn_vehicle(
        &mut app,
        &def,
        lib,
        Isometry::from_pos(Vec3::new(FAR, GROUND + 0.02, -6.0)),
    )
    .expect("the parked pickup");
    let parked = app.world.resource::<Vehicles>().0[1].assembly.root;
    terrain::prime(&mut app);
    app.world
        .insert_resource(CurrentInputs(vec![fate_core::InputFrame::default()]));

    app.step_ticks(1);
    let start = [y(&app, crate_body), y(&app, debris), y(&app, parked)];
    assert!(
        app.world
            .resource::<Held>()
            .bodies
            .contains_key(&crate_body),
        "the crate is held"
    );
    // Ten minutes.
    app.step_ticks(36_000);
    let after = [y(&app, crate_body), y(&app, debris), y(&app, parked)];
    // The crate and the debris sleep untouched. The parked pickup's
    // controller pushes its parts every tick, which wakes them; they go back
    // to the held pose at the start of each tick, so what is read after a
    // physics step is within one tick's motion of it, and it never adds up.
    for (k, (a, b)) in start.iter().zip(&after).enumerate() {
        let tol = if k == 2 { 1e-3 } else { 1e-5 };
        assert!((a - b).abs() < tol, "body {k}: {a} then {b}");
    }

    // The player arrives: residency and colliders follow it out there.
    {
        let mut t = app.world.resource_mut::<Terrain>();
        t.focus.insert(0, (crate_body, false));
    }
    app.step_ticks(900);
    let held = app.world.resource::<Held>().bodies.clone();
    assert!(
        !held.contains_key(&crate_body) && !held.contains_key(&debris),
        "let go: {held:?}"
    );
    let arrived = [y(&app, crate_body), y(&app, debris), y(&app, parked)];
    eprintln!("start {start:?} after 10 min {after:?} arrived {arrived:?}");
    // Resting on the ground, not under it.
    assert!(
        (arrived[0] - (GROUND + 0.3)).abs() < 0.05,
        "crate {}",
        arrived[0]
    );
    assert!(
        (arrived[1] - (GROUND + 0.15)).abs() < 0.05,
        "debris {}",
        arrived[1]
    );
    assert!(
        arrived[2] > GROUND - 0.1 && (arrived[2] - start[2]).abs() < 0.5,
        "parked pickup {}",
        arrived[2]
    );
}
