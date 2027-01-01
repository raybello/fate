//! Scrapyard Brawl's yard as it is built (FATE-62): no spawn can see the
//! other team's, and what stands in the yard stands on the ground.

use fate_core::{App, Vec3};
use fate_game::brawl::spawn_pose;
use fate_game::physics::Physics;
use fate_game::scenarios::{self, brawl_def};
use fate_sim::{PhysicsWorld, QueryFilter};

/// Eye heights above the ground, m: a driver's, a roof gun's, and a high
/// chase camera's.
const EYES: [f32; 3] = [1.5, 2.6, 4.5];

#[test]
fn no_spawn_sees_the_other_spawn() {
    let (def, _) = brawl_def();
    let mut app = App::new();
    scenarios::make("test.brawl.bots12")
        .expect("the scene")
        .build(&mut app, 1);
    // One tick, so that queries see every body.
    app.step_ticks(1);
    let p = app.world.resource::<Physics>();
    let filter = QueryFilter::default();
    for a in 0..def.team_size {
        for b in def.team_size..2 * def.team_size {
            for eye in EYES {
                let from = spawn_pose(&def, a).pos;
                let to = spawn_pose(&def, b).pos;
                // From in front of the truck, so it does not block itself.
                let from = from + Vec3::new(0.0, eye, -4.0);
                let to = to + Vec3::new(0.0, eye, 4.0);
                let way = to - from;
                let hit = p.world.raycast(from, way.normalize(), way.length(), filter);
                assert!(hit.is_some(), "slot {a} sees slot {b} from {eye} m up");
            }
        }
    }
}

/// The ground under every spawn and in the hold zone is where the map says.
#[test]
fn the_ground_is_where_the_map_says() {
    let (def, _) = brawl_def();
    let mut app = App::new();
    scenarios::make("test.brawl.bots12")
        .expect("the scene")
        .build(&mut app, 1);
    app.step_ticks(1);
    let p = app.world.resource::<Physics>();
    let filter = QueryFilter::default();
    for (x, z) in [(3.0, 3.0), (0.0, 94.0), (-20.0, -94.0)] {
        let hit = p
            .world
            .raycast(Vec3::new(x, 5.0, z), Vec3::NEG_Y, 10.0, filter);
        let ground = 5.0 - hit.expect("ground").toi;
        let says = def.map.height(x, z);
        assert!(
            (ground - says).abs() < 0.1,
            "({x}, {z}): {ground}, not {says}"
        );
    }
}
