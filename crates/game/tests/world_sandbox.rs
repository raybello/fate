//! FATE-128: the open-world sandbox. The scripted pickup drives off the
//! settlement pad into shaped ground: it gets well clear of the pad, stays
//! on its wheels, never sinks into the generated terrain, and the foliage
//! around it has colliders.

use fate_core::{App, CurrentInputs, Tick, Vec3, WorldOrigin};
use fate_game::physics::Physics;
use fate_game::scenarios;
use fate_game::terrain::Terrain;
use fate_game::vehicle::Vehicles;
use fate_sim::PhysicsWorld;

#[test]
fn the_pickup_drives_into_open_ground() {
    let mut s = scenarios::make("world.sandbox").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    let (frame, wheels) = {
        let v = &app.world.resource::<Vehicles>().0[0];
        (
            v.assembly.root,
            v.assembly.wheels.iter().map(|w| w.body).collect::<Vec<_>>(),
        )
    };
    let world_pos = |app: &App, h| {
        let p = app.world.resource::<Physics>().world.body_state(h).pos;
        let w = app.world.resource::<WorldOrigin>().to_world(p);
        w.chunk.as_vec3() * fate_core::CHUNK_SIZE + w.local
    };
    let start = world_pos(&app, frame);
    let (mut min_clear, mut min_up, mut far) = (f32::MAX, f32::MAX, 0.0f32);
    for t in 0..1800 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        let f = world_pos(&app, frame);
        far = far.max(Vec3::new(f.x - start.x, 0.0, f.z - start.z).length());
        let rot = app.world.resource::<Physics>().world.body_state(frame).rot;
        min_up = min_up.min((rot * Vec3::Y).y);
        let origin = *app.world.resource::<WorldOrigin>();
        let terrain = app.world.resource::<Terrain>();
        for &w in &wheels {
            let p = app.world.resource::<Physics>().world.body_state(w).pos;
            min_clear = min_clear.min(terrain.world.sample(origin.to_world(p)).0);
        }
        if t % 300 == 0 {
            eprintln!("tick {t}: {f:?}, {far:.0} m out");
        }
    }
    eprintln!("far {far:.0} m, lowest up {min_up:.2}, wheel clearance {min_clear:.2} m");
    // The scripted weave is blind: since trees collide (FATE-128 foliage) it
    // can end against one, but well clear of the pad.
    assert!(far > 100.0, "only {far} m from the start");
    // The trees and rocks around it have colliders.
    let foliage = app.world.resource::<fate_game::foliage::Foliage>();
    let bodies: usize = foliage
        .cells
        .values()
        .map(|c| c.bodies.iter().flatten().count())
        .sum();
    assert!(
        bodies > 10,
        "only {bodies} foliage colliders near the pickup"
    );
    assert!(min_up > 0.3, "rolled over: up.y = {min_up}");
    assert!(
        min_clear > 0.0,
        "a wheel centre went into the ground: {min_clear}"
    );
}
