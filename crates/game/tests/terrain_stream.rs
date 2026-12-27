//! FATE-124: the simulation never depends on how fast the terrain loader
//! runs. The pickup drives flat out over fresh voxel terrain twice, once
//! with every wanted chunk loaded each update and once with no chunk beyond
//! the synchronous ring at all (as a slow web client would leave them): the
//! state hashes match, and it never falls through the ground. And at the
//! game's top speed (140 km/h) the colliders still keep ahead of the body.
//!
//! Release-only: `cargo test --release -p fate-game --test terrain_stream`.

use fate_core::{App, CurrentInputs, InputFrame, Vec3};
use fate_game::physics::{self, Physics};
use fate_game::terrain::{self, Terrain};
use fate_game::vehicle::{self, DriverInput, Vehicles};
use fate_sim::{Isometry, PhysicsWorld};
use fate_world::source::LayeredFlatSource;
use fate_world::{Material, ResidencyConfig, WorldData};

/// Top of the flat ground, m.
const GROUND: f32 = 4.25;

/// Ticks driven: 40 s.
const TICKS: u32 = 2400;

/// Runs the drive with `far_loads` chunks beyond the synchronous ring per
/// update. Returns the hashes every 60 ticks, the top speed (m/s) and the
/// lowest the frame got above the ground, m.
fn drive(far_loads: usize) -> (Vec<u64>, f32, f32) {
    let mut app = App::new();
    physics::install(&mut app);
    let world = WorldData::new(
        1,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Asphalt,
            top_depth: 0.35,
            below: Material::Dirt,
        }),
    );
    let mut tr = Terrain::new(world);
    tr.residency.config = ResidencyConfig {
        loads_per_update: far_loads,
        ..ResidencyConfig::default()
    };
    terrain::install(&mut app, tr);
    vehicle::install(&mut app);
    let lib = fate_game::content::library().expect("parts");
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").expect("pickup");
    let e = vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, GROUND + 0.02, 0.0)),
    )
    .expect("assemble");
    app.world.entity_mut(e).insert(DriverInput(0));
    let (frame, wheels) = {
        let v = app.world.resource::<Vehicles>();
        let a = &v.0[0].assembly;
        (a.root, a.wheels.iter().map(|w| w.body).collect::<Vec<_>>())
    };
    {
        let mut t = app.world.resource_mut::<Terrain>();
        t.focus.push((frame, false));
        t.focus.extend(wheels.iter().map(|w| (*w, true)));
    }
    terrain::prime(&mut app);
    let mut hashes = Vec::new();
    let (mut top, mut low) = (0.0f32, f32::MAX);
    for t in 0..TICKS {
        app.world.insert_resource(CurrentInputs(vec![InputFrame {
            throttle: if t >= 30 { InputFrame::axis(1.0) } else { 0 },
            ..Default::default()
        }]));
        app.step_ticks(1);
        let st = app.world.resource::<Physics>().world.body_state(frame);
        top = top.max(st.lin_vel.length());
        low = low.min(st.pos.y - GROUND);
        if (t + 1) % 60 == 0 {
            hashes.push(physics::state_hash(&app));
        }
    }
    (hashes, top, low)
}

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_throttled_terrain_loader_never_changes_the_simulation() {
    let (full, top, low) = drive(usize::MAX);
    let (throttled, _, low_t) = drive(0);
    eprintln!(
        "terrain stream: top speed {:.0} km/h, frame at least {low:.2} m (all loaded) / {low_t:.2} m (sync ring only) above the ground",
        top * 3.6
    );
    assert_eq!(full, throttled, "the loader's pace changed the simulation");
    assert!(top * 3.6 >= 80.0, "only reached {} km/h", top * 3.6);
    // The frame rides about 1 m up; through the ground would be below 0.
    assert!(low > 0.2, "the pickup sank to {low} m");
}

/// A probe body moved at 140 km/h over fresh terrain, with no loading
/// beyond the synchronous ring: the ground chunk under it has a live
/// collider on every tick.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn colliders_keep_ahead_at_140_kmh_with_no_far_loading() {
    use fate_sim::{BodyDesc, BodyKind, BodyState};
    use fate_world::ChunkCoord;
    let mut app = App::new();
    physics::install(&mut app);
    let world = WorldData::new(
        1,
        Box::new(LayeredFlatSource {
            height: GROUND,
            top: Material::Asphalt,
            top_depth: 0.35,
            below: Material::Dirt,
        }),
    );
    let mut tr = Terrain::new(world);
    tr.residency.config.loads_per_update = 0;
    terrain::install(&mut app, tr);
    let probe = app
        .world
        .resource_mut::<Physics>()
        .world
        .add_body(&BodyDesc {
            kind: BodyKind::Kinematic,
            pos: Vec3::new(0.0, GROUND + 0.4, 0.0),
            ..Default::default()
        });
    app.world
        .resource_mut::<Terrain>()
        .focus
        .push((probe, true));
    terrain::prime(&mut app);
    let v = 140.0 / 3.6;
    let mut missing = 0;
    for t in 0..1200u32 {
        let pos = Vec3::new(0.0, GROUND + 0.4, -v * t as f32 / 60.0);
        app.world.resource_mut::<Physics>().world.set_body_state(
            probe,
            &BodyState {
                pos,
                lin_vel: Vec3::new(0.0, 0.0, -v),
                ..Default::default()
            },
        );
        app.step_ticks(1);
        let origin = *app.world.resource::<fate_core::WorldOrigin>();
        let p = app.world.resource::<Physics>().world.body_state(probe).pos;
        let at = origin.to_world(p - Vec3::Y * 0.4);
        let under = ChunkCoord::containing(at.chunk, 0);
        let t_ = app.world.resource::<Terrain>();
        if !t_.colliders.live().any(|(c, _)| c == under) {
            missing += 1;
        }
    }
    eprintln!("140 km/h probe: {missing} of 1200 ticks without a collider underneath");
    assert_eq!(missing, 0);
}
