//! FATE-121 (filed in FATE-109): a locked tyre should lose its lateral grip.
//! Lock the pickup's rear wheels with the handbrake (2,500 N·m) in a 50 km/h
//! turn and the rear should come round: within 2 s the body's heading turns
//! more than 30° away from its velocity (body slip). Yaw alone is not the
//! measure: the turn itself yaws the pickup a long way in that time. Before
//! FATE-121 the slip stayed at 8.5°: the braked rear wheels' tyre load
//! carried the brake's jacking moment, so the locked tyres pressed too hard.

use fate_core::{App, CurrentInputs, InputFrame, Tick, Vec3};
use fate_game::physics::Physics;
use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};
use fate_game::vehicle::{BUTTON_HANDBRAKE, Vehicles};
use fate_sim::PhysicsWorld;

#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn locked_rear_wheels_in_a_turn_spin_the_pickup() {
    let mut s = PickupTest(PickupTestKind::Straight);
    let mut app = App::new();
    s.build(&mut app, 1);
    let state = |app: &App| {
        let v = app.world.resource::<Vehicles>();
        let p = app.world.resource::<Physics>();
        p.world.body_state(v.0[0].assembly.root)
    };
    let mut lock_at = None;
    let mut slip = 0.0_f32;
    let mut yaw0 = None;
    let mut yaw_max = 0.0_f32;
    for t in 0..1500u32 {
        let st = state(&app);
        let speed = st.lin_vel.length();
        // Up to 50 km/h, a turn for a second, then the handbrake with the turn held.
        let turning = lock_at.is_some() || (speed > 50.0 / 3.6 && t > 30);
        if turning && lock_at.is_none() {
            lock_at = Some(t + 60);
        }
        let locked = lock_at.is_some_and(|l| t >= l);
        let f = InputFrame {
            throttle: if turning { 0 } else { InputFrame::axis(1.0) },
            steer: if turning { InputFrame::axis(0.3) } else { 0 },
            buttons: if locked { BUTTON_HANDBRAKE } else { 0 },
            ..Default::default()
        };
        app.world.insert_resource(CurrentInputs(vec![f]));
        let _ = s.inputs(Tick(t));
        app.step_ticks(1);
        if let Some(l) = lock_at
            && t >= l
            && t < l + 120
        {
            let st = state(&app);
            let heading = st.rot * Vec3::NEG_Z;
            let yaw = libm::atan2f(heading.x, -heading.z);
            let y0 = *yaw0.get_or_insert(yaw);
            yaw_max = yaw_max.max((yaw - y0).abs());
            let v = Vec3::new(st.lin_vel.x, 0.0, st.lin_vel.z);
            if v.length() > 1.0 {
                let h = Vec3::new(heading.x, 0.0, heading.z).normalize();
                slip = slip.max(h.angle_between(v.normalize()));
            }
        }
    }
    eprintln!(
        "lock spin: body slip up to {:.1}°, yaw change {:.1}°, speed at lock {:?}",
        slip.to_degrees(),
        yaw_max.to_degrees(),
        lock_at
    );
    assert!(lock_at.is_some(), "never reached 50 km/h");
    assert!(
        slip > 30f32.to_radians(),
        "the pickup held its line: {slip} rad"
    );
}
