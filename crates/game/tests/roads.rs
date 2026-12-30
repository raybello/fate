//! FATE-128 acceptance: the pickup drives the whole road network of the
//! open world (the sandbox seed) headless, every road end to end, through
//! its tunnels: it reaches the far end, never leaves the road, never rolls
//! over and no wheel centre goes into the ground.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::scenarios::Scenario;
use fate_game::scenarios::{RoadProbe, RoadsDrive, SandboxParams};
use fate_world::worldgen::Generator;

fn drive(road: usize, length_m: f32) -> RoadProbe {
    let mut s = RoadsDrive::road(road);
    let mut app = App::new();
    s.build(&mut app, 1);
    // At least 8 m/s on average, plus time to get going.
    let ticks = (length_m / 8.0 * 60.0) as u32 + 600;
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        let p = s.probe();
        if p.reached + 1 >= p.points {
            break;
        }
    }
    s.probe()
}

#[test]
fn the_pickup_drives_every_road() {
    let g = Generator::open_world(SandboxParams::builtin().seed);
    let net = g.roads().expect("roads");
    let width = net.params.width_m;
    let mut tunnel_ticks = 0;
    for (i, r) in net.roads.iter().enumerate() {
        let p = drive(i, r.length());
        eprintln!("road {i}: {:.0} m, {p:?}", r.length());
        assert!(
            p.reached + 2 >= p.points,
            "road {i}: stopped at {} of {}",
            p.reached,
            p.points
        );
        assert!(
            p.max_off_m < width,
            "road {i}: {} m off the centre line",
            p.max_off_m
        );
        assert!(
            p.min_up > 0.5,
            "road {i}: nearly rolled, up.y = {}",
            p.min_up
        );
        assert!(
            p.min_wheel_clearance > 0.0,
            "road {i}: a wheel in the ground"
        );
        tunnel_ticks += p.tunnel_ticks;
    }
    assert!(tunnel_ticks > 0, "no road went through a tunnel");
}

/// The registered scene (and its golden) starts before the tunnel and is
/// through the portal within its 60 s.
#[test]
fn the_registered_scene_drives_into_the_tunnel() {
    let mut s = fate_game::scenarios::make("test.roads.drive").expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    let slot = app
        .world
        .resource::<fate_game::scenarios::RoadsSlot>()
        .clone();
    let p = slot.0.lock().expect("slot").1.clone();
    eprintln!("{p:?}");
    assert!(p.tunnel_ticks > 120, "{p:?}");
    assert!(p.min_up > 0.5 && p.min_wheel_clearance > 0.0, "{p:?}");
}
