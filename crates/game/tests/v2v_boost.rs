//! FATE-109: the impact boost's vehicle-to-vehicle look-ahead. Two sedans
//! drive at each other; the boost must be on before they touch, and the joint
//! error stays within 2 cm through the crash.

use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::content;
use fate_game::physics::{self, Physics};
use fate_game::vehicle::{self, DriverInput, Vehicles};
use fate_sim::{
    BodyDesc, BodyKind, ColliderDesc, CollisionGroups, Isometry, PhysicsEvent, PhysicsWorld, Shape,
    groups,
};

#[test]
fn head_on_boosts_before_contact() {
    let mut app = App::new();
    physics::install(&mut app);
    vehicle::install(&mut app);
    {
        let mut p = app.world.resource_mut::<Physics>();
        let g = p.world.add_body(&BodyDesc {
            kind: BodyKind::Fixed,
            pos: Vec3::new(0.0, -0.5, 0.0),
            ..Default::default()
        });
        let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(50.0, 0.5, 200.0)));
        c.friction = 1.0;
        c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
        p.world.add_collider(g, &c);
    }
    let lib = content::library().expect("parts");
    let def = content::vehicle("vehicle.sedan").expect("sedan");
    // Facing each other 80 m apart, slightly offset so they meet corner to corner.
    let a = vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry::from_pos(Vec3::new(0.0, 0.05, 40.0)),
    )
    .expect("a");
    let b = vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        Isometry {
            pos: Vec3::new(0.6, 0.05, -40.0),
            rot: Quat::from_rotation_y(std::f32::consts::PI),
        },
    )
    .expect("b");
    app.world.entity_mut(a).insert(DriverInput(0));
    app.world.entity_mut(b).insert(DriverInput(1));
    let throttle = InputFrame {
        throttle: InputFrame::axis(1.0),
        ..Default::default()
    };
    let mut first_boost = None;
    let mut first_touch = None;
    let mut worst = 0.0_f32;
    for t in 0..600u32 {
        app.world
            .insert_resource(CurrentInputs(vec![throttle, throttle]));
        app.step_ticks(1);
        let v = app.world.resource::<Vehicles>();
        let p = app.world.resource::<Physics>();
        if first_boost.is_none() && v.0.iter().all(|e| e.boost_left > 0) {
            first_boost = Some(t);
        }
        // A hard frame-to-frame contact: the first collision between the cars.
        let frames: Vec<_> =
            v.0.iter()
                .flat_map(|e| e.assembly.parts[0].colliders.clone())
                .collect();
        if first_touch.is_none()
            && p.events.iter().any(|ev| {
                matches!(ev, PhysicsEvent::Contact { a, b, .. }
                    if frames.contains(a) && frames.contains(b))
            })
        {
            first_touch = Some(t);
        }
        for e in &v.0 {
            worst = worst.max(e.assembly.joint_error(&p.world));
        }
    }
    eprintln!(
        "v2v: boost from tick {first_boost:?}, first contact at {first_touch:?}, joint error {:.2} mm",
        worst * 1e3
    );
    let (boost, touch) = (
        first_boost.expect("boosted"),
        first_touch.expect("they met"),
    );
    assert!(
        boost + 3 <= touch,
        "boost at {boost} only, contact at {touch}"
    );
    assert!(worst <= 0.02, "joint error {worst}");
}
