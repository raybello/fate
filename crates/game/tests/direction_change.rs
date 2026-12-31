//! Playtest finding 11: W while rolling backwards brakes the truck to a
//! stop and then engages first. Before the fix the gearbox kept reverse and
//! the throttle sped the truck up backwards, to about 50 km/h.
//!
//! Release-only: `cargo test --release -p fate-game --test direction_change`.

use fate_core::{App, CurrentInputs, InputFrame, Vec3};
use fate_game::physics::Physics;
use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};
use fate_game::vehicle::{GroundSurfaces, Vehicles};
use fate_sim::vehicle::Surface;
use fate_sim::{BodyDesc, BodyKind, ColliderDesc, PhysicsWorld, Shape};

/// Reverse for this many ticks (3 s), then full W.
const REVERSE: u32 = 210;

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn w_while_rolling_backwards_brakes_then_drives_forward() {
    let mut s = PickupTest(PickupTestKind::Straight);
    let mut app = App::new();
    s.build(&mut app, 1);
    // (tick, forward speed m/s, gear)
    let mut trace = Vec::new();
    for t in 0..REVERSE + 420 {
        let throttle = match t {
            0..30 => 0.0,
            30..REVERSE => -1.0,
            _ => 1.0,
        };
        let f = InputFrame {
            throttle: InputFrame::axis(throttle),
            ..Default::default()
        };
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
        let v = &app.world.resource::<Vehicles>().0[0];
        let b = app
            .world
            .resource::<Physics>()
            .world
            .body_state(v.assembly.root);
        let fwd = b.lin_vel.dot(b.rot * fate_core::Vec3::NEG_Z);
        trace.push((t, fwd, v.drive_telemetry.gear));
    }
    for (t, v, g) in trace.iter().step_by(15) {
        eprintln!(
            "direction: t {:.2} s, forward {v:.2} m/s, gear {g}",
            *t as f32 / 60.0
        );
    }
    let at_w = trace[REVERSE as usize - 1].1;
    assert!(at_w < -2.0, "reversing at {at_w} m/s when W is pressed");
    let after = &trace[REVERSE as usize..];
    // Braking: never faster backwards than when W was pressed, give or take
    // the tick the press lands in (the brake acts from the next step).
    let worst = after.iter().map(|x| x.1).fold(f32::MAX, f32::min);
    assert!(worst >= at_w - 0.2, "sped up backwards to {worst} m/s");
    // Stopped within 2 s, then in first and driving forward.
    let stop = after
        .iter()
        .position(|x| x.1 > -0.2)
        .expect("never stopped");
    assert!(stop < 120, "took {} s to stop", stop as f32 / 60.0);
    let (_, end, gear) = *trace.last().unwrap();
    assert!(gear >= 1, "gear {gear} after W");
    assert!(end > 5.0, "only {end} m/s forward after W");
}

/// Pinned nose-first against a wall with the wheels spinning, S engages
/// reverse and backs the truck away, and W does the same the other way
/// round. The gearbox used to wait for the wheels to slow down, so it kept
/// first and the reverse pedal drove the truck into the wall.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn pinned_with_spinning_wheels_it_still_changes_direction() {
    for into_wall in [1.0_f32, -1.0] {
        let mut app = App::new();
        PickupTest(PickupTestKind::Straight).build(&mut app, 1);
        let truck = |app: &App| {
            let v = &app.world.resource::<Vehicles>().0[0];
            let w = &app.world.resource::<Physics>().world;
            let b = w.body_state(v.assembly.root);
            let nose = b.rot * Vec3::NEG_Z;
            // The mean speed of the tyre treads, forward positive.
            let tread: f32 = v
                .assembly
                .wheels
                .iter()
                .map(|x| {
                    let s = w.body_state(x.body);
                    -s.ang_vel.dot(s.rot * Vec3::X) * x.radius
                })
                .sum::<f32>()
                / v.assembly.wheels.len() as f32;
            (b, nose, tread, v.drive_telemetry.gear)
        };
        let drive = |app: &mut App, throttle: f32, ticks: u32| {
            let f = InputFrame {
                throttle: InputFrame::axis(throttle),
                ..Default::default()
            };
            app.world.insert_resource(CurrentInputs(vec![f]));
            app.step_ticks(ticks);
        };
        // Mud: on asphalt the engine cannot spin the wheels against the wall.
        let mut ground = app.world.resource_mut::<GroundSurfaces>();
        ground.default = Surface::Mud;
        ground.by_body.values_mut().for_each(|s| *s = Surface::Mud);
        drive(&mut app, 0.0, 60);
        // A wall 4 m from the truck's middle, the way it is about to drive.
        let (b, nose, ..) = truck(&app);
        let p = &mut app.world.resource_mut::<Physics>().world;
        let wall = p.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: b.pos + nose * into_wall * 4.0,
            rot: b.rot,
            ..Default::default()
        });
        p.add_collider(
            wall,
            &ColliderDesc::new(Shape::Cuboid(Vec3::new(5.0, 3.0, 0.5))),
        );
        // On the throttle until it has stood with its wheels spinning for
        // half a second.
        let (mut waited, mut stood) = (0, 0);
        loop {
            drive(&mut app, into_wall, 1);
            let (b, nose, tread, _) = truck(&app);
            waited += 1;
            let pinned = tread * into_wall > 3.0 && b.lin_vel.dot(nose).abs() < 0.2;
            stood = if pinned { stood + 1 } else { 0 };
            if stood == 30 {
                break;
            }
            assert!(waited < 1200, "its wheels never spun: tread {tread} m/s");
        }
        let from = truck(&app).0.pos;
        drive(&mut app, -into_wall, 20);
        let gear = truck(&app).3;
        assert!(
            f32::from(gear) * into_wall < 0.0,
            "gear {gear} after 20 ticks of the other pedal"
        );
        drive(&mut app, -into_wall, 160);
        let (b, nose, ..) = truck(&app);
        let away = -into_wall * (b.pos - from).dot(nose);
        eprintln!("pinned {into_wall}: spun after {waited} ticks, {away:.1} m away in 3 s");
        assert!(away > 2.0, "only {away} m away from the wall");
    }
}

/// Rolling back down the 20° slope at 6 m/s, full W brakes the roll in
/// first gear and then climbs. The gearbox used to hunt between reverse and
/// first there, and the truck crept back down at 1 m/s.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn rolled_back_on_a_slope_it_recovers_and_climbs() {
    let mut app = App::new();
    PickupTest(PickupTestKind::Parked).build(&mut app, 1);
    let drive = |app: &mut App, throttle: f32| {
        let f = InputFrame {
            throttle: InputFrame::axis(throttle),
            ..Default::default()
        };
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
        let v = &app.world.resource::<Vehicles>().0[0];
        let w = &app.world.resource::<Physics>().world;
        let b = w.body_state(v.assembly.root);
        let nose = b.rot * Vec3::NEG_Z;
        (b.lin_vel.dot(nose), v.drive_telemetry.gear, b.pos.y)
    };
    let (mut v, mut y) = (0.0, 0.0);
    for _ in 0..120 {
        (v, _, y) = drive(&mut app, 0.0);
    }
    assert!(v < -4.0, "rolling back at {v} m/s");
    let (mut lowest, mut turned) = (y, None);
    for t in 0..360 {
        let gear;
        (v, gear, y) = drive(&mut app, 1.0);
        assert!(gear >= 1, "gear {gear} on the throttle after {t} ticks");
        lowest = lowest.min(y);
        if v > 0.0 && turned.is_none() {
            turned = Some(t);
        }
    }
    eprintln!(
        "slope: uphill after {turned:?} ticks, {v:.1} m/s and {:.1} m up from the lowest at 6 s",
        y - lowest
    );
    assert!(turned.is_some_and(|t| t < 180), "uphill after {turned:?}");
    assert!(v > 2.0, "climbing at {v} m/s");
    assert!(y - lowest > 2.0, "climbed {} m", y - lowest);
}
