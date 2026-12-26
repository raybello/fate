//! FATE-22 acceptance in the game layer: `test.assembly` settles with joint
//! error under 1 cm, `smoke.pickup_art` drives the art pickup 200 m, and both
//! are deterministic.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::physics::{self, Physics};
use fate_game::scenarios::{AssemblyProbe, Scenario, SmokePickupArt, TestAssembly};
use fate_game::vehicle::{PartOf, Vehicles};
use fate_sim::PhysicsWorld;

fn run(s: &mut dyn Scenario, ticks: u32) -> (App, Vec<u64>) {
    let mut app = App::new();
    s.build(&mut app, 1);
    let mut hashes = Vec::new();
    for t in 0..ticks {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        if (t + 1) % 60 == 0 {
            hashes.push(physics::state_hash(&app));
        }
    }
    (app, hashes)
}

#[test]
fn test_assembly_settles_under_1_cm() {
    let (mut app, hashes) = run(&mut TestAssembly, TestAssembly.default_ticks());
    let probe = *app.world.resource::<AssemblyProbe>();
    eprintln!(
        "test.assembly: settled {:.2} mm, landing peak {:.2} mm",
        probe.settled_max_m * 1e3,
        probe.peak_m * 1e3
    );
    assert!(probe.settled_max_m < 0.01, "{probe:?}");
    // One entity per part, all still attached.
    let parts = app.world.query::<&PartOf>().iter(&app.world).count();
    assert_eq!(parts, 25);
    let (_, again) = run(&mut TestAssembly, TestAssembly.default_ticks());
    assert_eq!(hashes, again, "test.assembly is not deterministic");
}

#[test]
fn smoke_pickup_art_drives_200_m() {
    let ticks = SmokePickupArt.default_ticks();
    let (app, hashes) = run(&mut SmokePickupArt, ticks);
    let v = app.world.resource::<Vehicles>();
    let a = &v.0[0].assembly;
    let p = app.world.resource::<Physics>();
    let frame = p.world.body_state(a.root);
    eprintln!(
        "smoke.pickup_art: frame at {:?}, speed {:.1} m/s, joint error {:.2} mm",
        frame.pos,
        frame.lin_vel.length(),
        a.joint_error(&p.world) * 1e3
    );
    assert!(frame.pos.is_finite());
    assert!(-frame.pos.z >= 200.0, "drove {} m", -frame.pos.z);
    // The temporary motor drive has no tyre model: the launch wheelspin yaws
    // the truck a few degrees. FATE-23's straight-line test bounds drift.
    assert!(
        frame.pos.x.abs() < 40.0,
        "drifted {} m sideways",
        frame.pos.x
    );
    let up = frame.rot * fate_core::Vec3::Y;
    assert!(up.y > 0.95, "frame tilted: up {up:?}");
    assert!(a.parts.iter().all(|pt| pt.attached), "a part fell off");
    assert!(a.joint_error(&p.world) < 0.02);
    let (_, again) = run(&mut SmokePickupArt, SmokePickupArt.default_ticks());
    assert_eq!(hashes, again, "smoke.pickup_art is not deterministic");
}
