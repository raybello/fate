//! FATE-133 part 6: a crater changes the ground the Skitters walk. When the
//! terrain collider under it swaps, the nav tiles and flow fields over it
//! are dropped, and a rebuilt tile reads the crater's floor.

use bevy_ecs::message::Messages;
use fate_core::vfx::VfxEvent;
use fate_core::{App, CurrentInputs, Vec3};
use fate_game::ai::{self, Drone, HollowFile, HollowNoise, HollowWorld, nav::FlowField};
use fate_game::scenarios::PICKUP;
use fate_game::terrain::{self, Terrain};
use fate_game::vehicle::{self, DriverInput, Vehicles};
use fate_game::{content, physics};
use fate_sim::Isometry;
use fate_world::source::LayeredFlatSource;
use fate_world::{Edit, EditOp, Material, WorldData};

const GROUND: f32 = 4.0;
/// Where the crater goes, beside the parked pickup, inside its collider ring.
const AT: Vec3 = Vec3::new(8.0, GROUND, 0.0);

fn scene() -> App {
    let mut app = App::new();
    physics::install(&mut app);
    app.world.init_resource::<Messages<VfxEvent>>();
    let world = WorldData::new(
        1,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Grass,
            top_depth: 0.35,
            below: Material::Dirt,
        }),
    );
    let mut tr = Terrain::new(world);
    tr.residency.config.rings = [64.0, 64.0, 64.0];
    terrain::install(&mut app, tr);
    vehicle::install(&mut app);
    let lib = content::library().expect("parts");
    let def = content::vehicle(PICKUP).expect("pickup");
    vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, GROUND + 0.05, 0.0)),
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
    ai::install(&mut app);
    app.world.init_resource::<CurrentInputs>();
    app
}

/// Builds the nav tiles around [`AT`] and a flow field over it.
fn build_nav(app: &mut App) {
    let nav = app.world.resource::<HollowFile>().nav;
    app.world
        .resource_scope(|w, mut hw: bevy_ecs::prelude::Mut<HollowWorld>| {
            let p = w.resource::<physics::Physics>();
            hw.grid.configure(&nav);
            hw.grid.ensure(&p.world, AT, 12.0);
            let cell = hw.grid.cell_of(AT);
            let f = FlowField::build(&hw.grid, cell, 8);
            hw.fields
                .insert(bevy_ecs::entity::Entity::PLACEHOLDER, (0, f));
        });
}

#[test]
fn a_crater_drops_the_nav_tiles_over_it_and_they_rebuild_on_its_floor() {
    let mut app = scene();
    app.step_ticks(30);
    build_nav(&mut app);
    let before = {
        let hw = app.world.resource::<HollowWorld>();
        assert!(!hw.fields.is_empty());
        hw.grid.height_at(AT).expect("a nav tile over the ground")
    };
    assert!((before - GROUND).abs() < 0.3, "flat ground at {before}");
    // 40 MJ: a 3.2 m crater, 1.6 m deep at the centre.
    terrain::blast(&mut app.world, AT, 40_000.0).expect("terrain");
    app.step_ticks(2);
    {
        let hw = app.world.resource::<HollowWorld>();
        assert_eq!(
            hw.grid.height_at(AT),
            None,
            "the tile over the crater was dropped"
        );
        assert!(hw.fields.is_empty(), "the flow field across it was dropped");
    }
    build_nav(&mut app);
    let after = app
        .world
        .resource::<HollowWorld>()
        .grid
        .height_at(AT)
        .expect("rebuilt");
    assert!(
        after < before - 1.0,
        "the rebuilt tile reads the crater floor: {before} -> {after}"
    );
}

/// FATE-126, with the navmesh on: a trench dug between a pack and its target
/// while they run is in the mesh before they get there, and they go round it.
#[test]
fn skitters_on_the_navmesh_go_round_a_fresh_trench() {
    let mut app = scene();
    {
        let mut f = app.world.resource_mut::<HollowFile>();
        f.nav.navmesh = true;
        f.senses.lose_target_s = 1e3;
        f.ram.min_kmh = f32::MAX;
    }
    let pickup = app.world.resource::<Vehicles>().0[0].entity;
    app.world.entity_mut(pickup).insert(DriverInput(0));
    let kind = app
        .world
        .resource::<HollowFile>()
        .kind_index("hollow.skitter")
        .expect("skitter");
    let from = Vec3::new(0.0, GROUND, -45.0);
    ai::spawn_group(&mut app.world, kind, 12, from, 5.0, 1);
    app.step_ticks(120);
    app.world.resource_mut::<HollowNoise>().0.push(from);
    let origin = *app.world.resource::<fate_core::WorldOrigin>();
    let mut deepest = GROUND;
    for t in 0..600 {
        if t == 80 {
            // 20 m wide and 2.5 m deep, 20 m in front of the pickup.
            let mut tr = app.world.resource_mut::<Terrain>();
            for k in -5..=5 {
                let at = origin.to_world(Vec3::new(k as f32 * 2.0, GROUND, -20.0));
                tr.pending
                    .push(Edit::sphere(at, 2.5, EditOp::Remove, Material::Air));
            }
        }
        app.step_ticks(1);
        for d in app.world.query::<&Drone>().iter(&app.world) {
            deepest = f32::min(deepest, d.pos.y - 0.6);
        }
    }
    assert!(
        deepest > GROUND - 0.5,
        "nobody went through the trench: {deepest}"
    );
    let near = app
        .world
        .query::<&Drone>()
        .iter(&app.world)
        .filter(|d| (d.pos - Vec3::new(0.0, GROUND, 0.0)).length() < 10.0)
        .count();
    assert_eq!(near, 12, "everyone reached the pickup");
}
