//! FATE-133 explosions in play: `terrain::blast` carves its crater at the
//! start of the next tick, throws the soil out as clumps, plays the
//! explosion effect, and opens a closed cavity when it is buried.

use bevy_ecs::message::Messages;
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{App, CurrentInputs, Vec3, WorldPos};
use fate_game::physics;
use fate_game::terrain::{self, Terrain};
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, WorldData};

const GROUND: f32 = 4.0;

fn scene() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    app.world.init_resource::<Messages<VfxEvent>>();
    let mut tr = Terrain::new(WorldData::new(
        1,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Grass,
            top_depth: 0.35,
            below: Material::Dirt,
        }),
    ));
    // No vehicle stands here to draw residency, so load the chunks round the
    // blast directly.
    for z in -2..2 {
        for x in -2..2 {
            for y in -2..1 {
                tr.world.load(fate_world::ChunkCoord::new(x, y, z));
            }
        }
    }
    terrain::install(&mut app, tr);
    app.world.init_resource::<CurrentInputs>();
    app.step_ticks(2);
    app
}

fn at(app: &App, p: Vec3) -> WorldPos {
    app.world.resource::<fate_core::WorldOrigin>().to_world(p)
}

#[test]
fn a_blast_carves_its_crater_throws_clumps_and_plays_the_effect() {
    let mut app = scene();
    let c = terrain::blast(&mut app.world, Vec3::new(0.0, GROUND, 0.0), 40_000.0).expect("terrain");
    assert!(!c.cavity && (c.radius - 3.18).abs() < 0.05, "{c:?}");
    let effects: Vec<VfxEvent> = app
        .world
        .resource_mut::<Messages<VfxEvent>>()
        .drain()
        .collect();
    assert!(
        effects
            .iter()
            .any(|e| e.kind == VfxKind::Explosion && e.intensity > 0.0)
    );
    app.step_ticks(1);
    let t = app.world.resource::<Terrain>();
    // The bowl is 1.6 m deep: air where the ground was.
    assert!(
        t.world
            .sample(at(&app, Vec3::new(0.0, GROUND - 1.0, 0.0)))
            .0
            > 0.0
    );
    assert!(t.stats.clumps_spawned > 0, "the soil is thrown out");
}

#[test]
fn a_buried_blast_leaves_the_surface_and_opens_a_cavity() {
    let mut app = scene();
    let c = terrain::blast(&mut app.world, Vec3::new(0.0, GROUND - 6.0, 0.0), 10_000.0)
        .expect("terrain");
    assert!(c.cavity, "6 m down with a 2 m radius: {c:?}");
    app.step_ticks(1);
    let t = app.world.resource::<Terrain>();
    assert!(
        t.world
            .sample(at(&app, Vec3::new(0.0, GROUND - 6.0, 0.0)))
            .0
            > 0.0,
        "the cavity"
    );
    assert!(
        t.world
            .sample(at(&app, Vec3::new(0.0, GROUND - 0.5, 0.0)))
            .0
            < 0.0,
        "the ground over it"
    );
}
