//! The tyre model reads the generated Dead Town's roads as asphalt
//! (FATE-28 acceptance): the FATE-23 pickup is spawned on the town's centre
//! crossing in the generated world, settles on the terrain colliders, and
//! every wheel's tyre telemetry reports `Surface::Asphalt`; off the road, in a
//! block, the tyres report dirt (grass maps to the dirt surface).

use fate_core::{App, Vec3, WorldOrigin};
use fate_game::scenarios::PICKUP;
use fate_game::terrain::{self, Terrain};
use fate_game::vehicle::{self, Vehicles};
use fate_game::{content, physics};
use fate_sim::Isometry;
use fate_sim::vehicle::Surface;
use fate_world::WorldData;
use fate_world::worldgen::Generator;

fn surfaces_at(seed: u64, x: f32, z: f32) -> Vec<Option<Surface>> {
    let g = Generator::new(seed);
    let mut app = App::new();
    physics::install(&mut app);
    let mut t = Terrain::new(WorldData::new(seed, Box::new(g.clone())));
    t.residency.config.rings = [64.0, 64.0, 64.0];
    terrain::install(&mut app, t);
    vehicle::install(&mut app);
    let spawn = g.spawn();
    let origin = *app.world.resource::<WorldOrigin>();
    let ground = origin.to_local(spawn) + Vec3::new(x, 0.0, z);
    let lib = content::library().expect("parts");
    let def = content::vehicle(PICKUP).expect("pickup");
    vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry::from_pos(ground + Vec3::new(0.0, 0.3, 0.0)),
    )
    .expect("assemble");
    let (frame, wheels) = {
        let v = app.world.resource::<Vehicles>();
        let a = &v.0[0].assembly;
        (a.root, a.wheels.iter().map(|w| w.body).collect::<Vec<_>>())
    };
    {
        let mut tr = app.world.resource_mut::<Terrain>();
        tr.focus.push((frame, false));
        tr.focus.extend(wheels.iter().map(|w| (*w, true)));
    }
    terrain::prime(&mut app);
    app.step_ticks(90);
    let v = app.world.resource::<Vehicles>();
    v.0[0].tires.iter().map(|t| t.telemetry.surface).collect()
}

#[test]
fn tyres_read_the_town_roads_as_asphalt() {
    for seed in [1u64, 2] {
        let s = surfaces_at(seed, 0.0, 0.0);
        assert_eq!(s, vec![Some(Surface::Asphalt); 4], "seed {seed}: {s:?}");
        // The middle of a block is grass, which the tyre reads as dirt.
        let s = surfaces_at(seed, 20.0, 20.0);
        assert_eq!(s, vec![Some(Surface::Dirt); 4], "seed {seed}: {s:?}");
    }
}
