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
use fate_game::{content, garage, physics, structure};
use fate_sim::{Isometry, Shape};
use fate_world::nav::{NavQuery, TileCoord};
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

/// Where [`pack`] waits.
const PACK: Vec3 = Vec3::new(0.0, GROUND, -45.0);

/// Twelve Skitters 45 m from the pickup, on the navmesh, that never give up.
/// A noise at [`PACK`] sets them off.
fn pack(app: &mut App) {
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
    ai::spawn_group(&mut app.world, kind, 12, PACK, 5.0, 1);
}

/// FATE-126, with the navmesh on: a trench dug between a pack and its target
/// while they run is in the mesh before they get there, and they go round it.
#[test]
fn skitters_on_the_navmesh_go_round_a_fresh_trench() {
    let mut app = scene();
    pack(&mut app);
    app.step_ticks(120);
    app.world.resource_mut::<HollowNoise>().0.push(PACK);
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

/// The navmesh's tiles, hashed.
fn mesh(app: &App) -> Vec<(TileCoord, u64)> {
    let hw = app.world.resource::<HollowWorld>();
    let tiles = &hw.swarm.as_ref().expect("on").tiles;
    tiles.mesh.tiles().map(|t| (t.coord, t.hash())).collect()
}

/// The tiles in which `a` and `b` differ.
fn changed(a: &[(TileCoord, u64)], b: &[(TileCoord, u64)]) -> Vec<(i64, i64)> {
    assert_eq!(a.len(), b.len());
    let diff = a.iter().zip(b).filter(|(a, b)| a != b);
    diff.map(|(a, _)| (a.0.x, a.0.z)).collect()
}

/// Is there a way over the mesh from `a` to `b`?
fn reaches(app: &App, a: Vec3, b: Vec3) -> bool {
    let hw = app.world.resource::<HollowWorld>();
    let m = &hw.swarm.as_ref().expect("on").tiles.mesh;
    let on = |p| m.nearest(p, Vec3::new(0.3, 0.6, 0.3));
    let (Some(a), Some(b)) = (on(a), on(b)) else {
        return false;
    };
    NavQuery::new()
        .find_path(m, a, b, 4096)
        .is_some_and(|p| p.complete)
}

/// FATE-126: a player puts a wall up in front of a running pack, and takes it
/// down again.
#[test]
fn skitters_go_round_a_fresh_wall_and_straight_once_it_is_gone() {
    let mut app = scene();
    pack(&mut app);
    // Nobody sees the pickup: they wait for the noise while all the tiles
    // stream in.
    app.world.resource_mut::<HollowFile>().senses.sight_m = 0.0;
    app.step_ticks(120);
    let open = mesh(&app);
    app.world.resource_mut::<HollowNoise>().0.push(PACK);
    app.step_ticks(60);
    assert!(drones(&mut app).iter().all(|(_, p)| p.z < -30.0));
    // 24 m wide, 3 m high and 0.2 m thick, 20 m in front of the pickup.
    let half = Vec3::new(12.0, 1.5, 0.1);
    let at = Vec3::new(0.0, GROUND + 1.5, -20.0);
    let wall = structure::spawn_shapes(
        &mut app.world,
        Isometry::from_pos(at),
        vec![(Shape::Cuboid(half), Isometry::IDENTITY)],
    );
    // One tile starts per tick and takes four.
    app.step_ticks(12);
    let walled = mesh(&app);
    assert_eq!(changed(&open, &walled), [(-1, -2), (0, -2)]);
    let mut crossed_ends = 0;
    for _ in 0..500 {
        let before: Vec<(u32, Vec3)> = drones(&mut app);
        app.step_ticks(1);
        for ((_, a), (id, b)) in before.iter().zip(drones(&mut app)) {
            if (a.z < at.z) != (b.z < at.z) {
                assert!(b.x.abs() > half.x, "{id} went through the wall at {b}");
                crossed_ends += 1;
            }
        }
    }
    assert!(crossed_ends >= 12, "{crossed_ends} went round an end");
    assert_eq!(near(&mut app), 12, "everyone reached the pickup");
    assert!(structure::remove(&mut app.world, wall));
    app.step_ticks(12);
    assert_eq!(changed(&walled, &mesh(&app)), [(-1, -2), (0, -2)]);
    assert_eq!(mesh(&app), open, "as before the wall");
    assert!(!structure::remove(&mut app.world, wall), "only once");
}

fn drones(app: &mut App) -> Vec<(u32, Vec3)> {
    let mut d: Vec<(u32, Vec3)> = app
        .world
        .query::<&Drone>()
        .iter(&app.world)
        .map(|d| (d.id, d.pos))
        .collect();
    d.sort_by_key(|d| d.0);
    d
}

fn near(app: &mut App) -> usize {
    drones(app)
        .iter()
        .filter(|(_, p)| (*p - Vec3::new(0.0, GROUND, 0.0)).length() < 10.0)
        .count()
}

/// FATE-126: the garage's door is a way in while it is open, and opening it
/// builds nothing.
#[test]
fn the_garage_is_open_to_skitters_only_while_its_door_is() {
    let mut app = scene();
    pack(&mut app);
    app.step_ticks(300);
    let empty = mesh(&app);
    let bay = Vec3::new(24.0, GROUND, -24.0);
    let def = structure::get("structure.garage_bay").expect("garage");
    let (e, doors) = structure::spawn(
        &mut app.world,
        def,
        garage::library(),
        Isometry::from_pos(bay),
    )
    .expect("spawn");
    app.step_ticks(20);
    let built = mesh(&app);
    assert_ne!(built, empty);
    let (front, inside) = (bay + Vec3::NEG_Z * 8.0, bay);
    let behind = bay + Vec3::Z * 8.0;
    // Nobody is near it, so its door is shut.
    assert!(reaches(&app, front, behind), "around it");
    assert!(!reaches(&app, front, inside), "shut");
    for (open, way) in [(0.5, false), (1.0, true), (0.9, false)] {
        app.world
            .get_mut::<structure::Door>(doors[0])
            .expect("door")
            .open = open;
        app.step_ticks(1);
        assert_eq!(reaches(&app, front, inside), way, "{open} open");
    }
    assert_eq!(mesh(&app), built, "no tile was rebuilt");
    assert!(structure::remove(&mut app.world, e));
    app.step_ticks(20);
    assert_eq!(mesh(&app), empty);
    assert!(app.world.get_entity(doors[0]).is_err(), "door and all");
}
