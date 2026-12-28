//! FATE-133 acceptance: a voxel bridge span carries the pickup, and blasting
//! both ends cuts the span loose: it is removed as a detached island and
//! drops as debris, and the pickup falls with it.

use bevy_ecs::message::Messages;
use fate_core::vfx::VfxEvent;
use fate_core::{App, CurrentInputs, Quat, Vec3, WorldPos};
use fate_game::scenarios::PICKUP;
use fate_game::terrain::{self, Terrain};
use fate_game::vehicle::{self, Vehicles};
use fate_game::{content, physics};
use fate_sim::{Isometry, PhysicsWorld};
use fate_world::edit::{Brush, Edit, EditOp};
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, WorldData};

const GROUND: f32 = 4.0;
/// Top of the span: pillars 3 m high carry a 1 m slab.
const DECK: f32 = GROUND + 4.0;

fn add_box(w: &mut WorldData, c: Vec3, half: Vec3, m: Material) {
    w.apply(&Edit {
        brush: Brush::Box,
        size: half,
        rot: Quat::IDENTITY,
        ..Edit::sphere(WorldPos::new(Default::default(), c), 1.0, EditOp::Add, m)
    });
}

fn scene() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    app.world.init_resource::<Messages<VfxEvent>>();
    let mut world = WorldData::new(
        1,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Grass,
            top_depth: 0.35,
            below: Material::Dirt,
        }),
    );
    for z in -3..3 {
        for x in -3..3 {
            for y in -1..2 {
                world.load(fate_world::ChunkCoord::new(x, y, z));
            }
        }
    }
    for x in [-7.0f32, 7.0] {
        add_box(
            &mut world,
            Vec3::new(x, GROUND + 1.5, 0.0),
            Vec3::new(1.0, 1.5, 1.2),
            Material::Rock,
        );
    }
    add_box(
        &mut world,
        Vec3::new(0.0, DECK - 0.5, 0.0),
        Vec3::new(8.0, 0.5, 1.2),
        Material::Concrete,
    );
    let mut tr = Terrain::new(world);
    tr.residency.config.rings = [48.0, 48.0, 48.0];
    terrain::install(&mut app, tr);
    vehicle::install(&mut app);
    let lib = content::library().expect("parts");
    let def = content::vehicle(PICKUP).expect("pickup");
    vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, DECK + 0.05, 0.0)),
    )
    .expect("spawn");
    let (frame, wheels) = {
        let v = &app.world.resource::<Vehicles>().0[0];
        (
            v.assembly.root,
            v.assembly.wheels.iter().map(|w| w.body).collect::<Vec<_>>(),
        )
    };
    {
        let mut t = app.world.resource_mut::<Terrain>();
        t.focus.push((frame, false));
        t.focus.extend(wheels.into_iter().map(|w| (w, true)));
    }
    terrain::prime(&mut app);
    app.world.init_resource::<CurrentInputs>();
    app
}

fn frame_y(app: &App) -> f32 {
    let v = &app.world.resource::<Vehicles>().0[0];
    app.world
        .resource::<physics::Physics>()
        .world
        .body_state(v.assembly.root)
        .pos
        .y
}

#[test]
fn the_span_carries_the_pickup_and_drops_it_when_both_ends_are_blasted() {
    let mut app = scene();
    app.step_ticks(120);
    let held = frame_y(&app);
    assert!(held > DECK, "the pickup rests on the deck: frame at {held}");
    // Blast both ends of the 2.4 m deck, beside the pillars: 40 MJ makes a
    // 3.18 m crater whose bowl cuts through the 1 m slab across ±2.1 m.
    for x in [-4.0f32, 4.0] {
        terrain::blast(&mut app.world, Vec3::new(x, DECK, 0.0), 40_000.0).expect("terrain");
    }
    app.step_ticks(2);
    let t = app.world.resource::<Terrain>();
    assert!(
        t.stats.islands >= 1,
        "the middle of the deck came loose: {:?}",
        t.stats
    );
    assert!(
        t.world
            .sample(WorldPos::new(
                Default::default(),
                Vec3::new(0.0, DECK - 0.5, 0.0)
            ))
            .0
            > 0.0,
        "the deck under the pickup is gone"
    );
    app.step_ticks(180);
    let after = frame_y(&app);
    assert!(after < held - 2.0, "the pickup fell: {held} -> {after}");
}
