//! FATE-158: the FATE-143 aim framing in every camera view the camera key
//! cycles through. For each [`CameraMode`] (and, for the orbit view, a
//! sweep of the player's yaw, pitch and zoom), with the pickup at driving
//! height on flat ground:
//!
//! - the screen-centre reticle lies outside the own vehicle's screen
//!   bounds (the projected box of all its part hit boxes), and the
//!   centre ray with nothing excluded does not hit the own vehicle;
//! - the horizon is in view and the vehicle is in frame (the view keeps
//!   its character);
//! - the aim ray from that view's eye, aimed through the vehicle at an
//!   enemy, passes the own pickup, bed and mounted weapon and hits the
//!   enemy (the FATE-143 self-occlusion test, from every view's eye).
//!
//! The orbit view is the aim rig (FATE-158 orbit pitch,
//! `data/orbit_camera.ron`), and for every vehicle in the Source pack and
//! the excavator, at every yaw and every look pitch from the lowest to 90°:
//! the line of fire never meets the own vehicle, the eye stays above the
//! ground and outside the vehicle, looking up to 70° the vehicle stays in
//! the bottom quarter of the frame, and a drone 3 m in front of the bumper
//! at ground level can be aimed at.

use fate_client_web::demo::{CameraMode, aim_chase_camera, orbit_rig, play_camera, rig_boxes};
use fate_core::bevy_ecs::entity::Entity;
use fate_core::{App, Quat, Vec3};
use fate_game::aim::{AimConfig, AimTarget, cast_aim_ray};
use fate_game::physics::Physics;
use fate_game::scenarios;
use fate_game::vehicle::Vehicles;
use fate_game::weapons::{Hitbox, Hitboxes};
use fate_render::{Camera, OrbitCamera, RigBody};
use fate_sim::PhysicsWorld;
use fate_sim::vehicle::Obb;

const ASPECT: f32 = 16.0 / 9.0;
const DT: f32 = 1.0 / 60.0;

fn pickup_app() -> App {
    let mut app = App::new();
    let mut s = scenarios::make("test.weapons.mg").expect("registered");
    s.build(&mut app, 7);
    // Settle onto the ground: driving height.
    app.step_ticks(30);
    app
}

/// Every view the player can be in: the chase view once settled, and the
/// orbit rig across its yaw, look pitch (lowest to 90°) and zoom.
fn views(body: &RigBody, rot: Quat) -> Vec<(String, CameraMode, Camera)> {
    let mut out = Vec::new();
    let rig = orbit_rig();
    for mode in CameraMode::ALL {
        match mode {
            CameraMode::Chase => {
                let mut chase = aim_chase_camera();
                let o = OrbitCamera::default();
                for _ in 0..120 {
                    play_camera(mode, &mut chase, &o, body, rot, DT);
                }
                let cam = play_camera(mode, &mut chase, &o, body, rot, DT);
                out.push(("chase".to_string(), mode, cam));
            }
            CameraMode::Orbit => {
                let mut chase = aim_chase_camera();
                for yaw_step in 0..8 {
                    let yaw = yaw_step as f32 * std::f32::consts::FRAC_PI_4;
                    for pitch_deg in pitch_samples() {
                        for distance in [1.0, rig.zoom_ref_m, 25.0] {
                            let orbit = OrbitCamera {
                                target: Vec3::ZERO,
                                yaw,
                                pitch: -pitch_deg.to_radians(),
                                distance,
                            };
                            let cam = play_camera(mode, &mut chase, &orbit, body, rot, DT);
                            out.push((
                                format!("orbit yaw {yaw:.2} look {pitch_deg:.0}° zoom {distance}"),
                                mode,
                                cam,
                            ));
                        }
                    }
                }
            }
        }
    }
    out
}

/// Look pitches from the rig's lowest to its highest (90°), every 5°.
fn pitch_samples() -> Vec<f32> {
    let rig = orbit_rig();
    let n = ((rig.max_pitch_deg - rig.min_pitch_deg) / 5.0).round() as usize;
    (0..=n)
        .map(|i| rig.min_pitch_deg + (rig.max_pitch_deg - rig.min_pitch_deg) * i as f32 / n as f32)
        .collect()
}

/// A vehicle's boxes for the rig, from its parts' colliders and any vehicle
/// coupled to it, as the client builds them.
fn vehicle_body(app: &App, k: usize) -> (RigBody, Quat, Vec<Entity>) {
    let vs = &app.world.resource::<Vehicles>().0;
    let p = app.world.resource::<Physics>();
    let v = &vs[k];
    let root = p.world.body_state(v.assembly.root);
    let mut own = vec![v.entity];
    if let Some(c) = app.world.get_resource::<fate_game::tow::Couplings>() {
        for x in &c.0 {
            if x.tractor == v.entity {
                own.push(x.trailer);
            } else if x.trailer == v.entity {
                own.push(x.tractor);
            }
        }
    }
    let mut boxes = Vec::new();
    for x in vs.iter().filter(|x| own.contains(&x.entity)) {
        for e in &x.parts {
            if let (Some(s), Some(t)) = (
                app.world.get::<fate_game::physics::BodyShapes>(*e),
                app.world.get::<fate_core::Transform>(*e),
            ) {
                boxes.extend(rig_boxes(s, t));
            }
        }
    }
    assert!(!boxes.is_empty(), "{} has colliders", v.assembly.id);
    (
        RigBody {
            root: root.pos,
            boxes,
        },
        root.rot,
        own,
    )
}

/// The own vehicle's part hit boxes as world corners.
fn vehicle_corners(app: &App) -> Vec<Vec3> {
    let p = app.world.resource::<Physics>();
    let v = &app.world.resource::<Vehicles>().0[0];
    let boxes = &app.world.resource::<Hitboxes>().0[&v.entity];
    let mut out = Vec::new();
    for (part, b) in v.assembly.parts.iter().zip(&boxes.parts) {
        let Some((obb, _)) = b else { continue };
        let st = p.world.body_state(part.body);
        let (c, h) = (Vec3::from(obb.centre), Vec3::from(obb.half));
        for i in 0..8 {
            let s = Vec3::new(
                if i & 1 == 0 { -1.0 } else { 1.0 },
                if i & 2 == 0 { -1.0 } else { 1.0 },
                if i & 4 == 0 { -1.0 } else { 1.0 },
            );
            out.push(st.pos + st.rot * (c + h * s));
        }
    }
    assert!(!out.is_empty(), "the pickup has hit boxes");
    out
}

#[test]
fn the_chase_view_puts_the_reticle_clear_of_the_own_vehicle() {
    let app = pickup_app();
    let (v_entity, pos, rot) = {
        let p = app.world.resource::<Physics>();
        let v = &app.world.resource::<Vehicles>().0[0];
        let st = p.world.body_state(v.assembly.root);
        (v.entity, st.pos, st.rot)
    };
    let corners = vehicle_corners(&app);
    let cfg = AimConfig::builtin();
    let (body, _, _) = vehicle_body(&app, 0);
    for (name, mode, cam) in views(&body, rot) {
        if mode == CameraMode::Orbit {
            // The rig's own checks are below, for every vehicle.
            continue;
        }
        let vp = cam.view_proj(ASPECT);
        // The vehicle's screen bounds, from the corners in front of the eye.
        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for c in &corners {
            let p = vp * c.extend(1.0);
            if p.w > 1e-3 {
                let n = p.truncate() / p.w;
                lo = lo.min(n);
                hi = hi.max(n);
            }
        }
        let inside = lo.x < 0.0 && hi.x > 0.0 && lo.y < 0.0 && hi.y > 0.0;
        assert!(
            !inside,
            "{name}: reticle inside the vehicle's screen bounds {lo} .. {hi}"
        );
        assert!(hi.y < 0.0, "{name}: the reticle sits above the roofline");
        // The centre ray with nothing excluded does not touch the vehicle.
        let dir = (cam.target - cam.eye).normalize();
        let hit = cast_aim_ray(&app.world, cam.eye, dir, cfg.aim_max_m, &[]);
        assert_ne!(hit.target, AimTarget::Vehicle(v_entity), "{name}");
        // The horizon is in view: the view's pitch is inside the field.
        let pitch = dir.y.asin();
        assert!(pitch.abs() < cam.fov_y * 0.5, "{name}: pitch {pitch}");
        // The view keeps its character: the vehicle is in frame, at the
        // zooms where it fits (from right on top it cannot be).
        let root = vp.project_point3(pos);
        assert!(
            root.x.abs() < 1.0 && root.y > -1.0 && root.y < 0.0,
            "{name}: vehicle at {root}"
        );
    }
}

#[test]
fn aim_ray_excludes_the_own_vehicle_from_every_camera_mode() {
    let mut app = pickup_app();
    let (v_entity, pos, rot) = {
        let p = app.world.resource::<Physics>();
        let v = &app.world.resource::<Vehicles>().0[0];
        let st = p.world.body_state(v.assembly.root);
        (v.entity, st.pos, st.rot)
    };
    // The scene's target truck stands ahead of the pickup; leave it out so
    // the views from in front see the pickup.
    let others: Vec<_> = app.world.resource::<Vehicles>().0[1..]
        .iter()
        .map(|v| v.entity)
        .collect();
    let mut with_own = others.clone();
    with_own.push(v_entity);
    let cfg = AimConfig::builtin();
    // An enemy behind the pickup at bed height, seen from each view's eye
    // through the pickup's body and mounted weapon (FATE-143's test, run
    // from every camera mode).
    let (body, _, _) = vehicle_body(&app, 0);
    for (name, _, cam) in views(&body, rot) {
        let flat = Vec3::new(pos.x - cam.eye.x, 0.0, pos.z - cam.eye.z);
        let Some(away) = flat.try_normalize() else {
            continue;
        };
        let target_pos = pos + away * 12.0 + Vec3::Y * 0.65;
        let enemy = app
            .world
            .spawn(Hitbox {
                pos: target_pos,
                rot: Quat::IDENTITY,
                obb: Obb {
                    centre: (0.0, 0.0, 0.0),
                    half: (0.6, 0.6, 0.6),
                },
            })
            .id();
        // From the view's eye height down to bed level so the line crosses
        // the pickup.
        let eye = Vec3::new(cam.eye.x, pos.y + 0.75, cam.eye.z);
        let dir = (target_pos - eye).normalize();
        let hit = cast_aim_ray(&app.world, eye, dir, cfg.aim_max_m, &with_own);
        assert_eq!(hit.target, AimTarget::Enemy(enemy), "{name}");
        let blocked = cast_aim_ray(&app.world, eye, dir, cfg.aim_max_m, &others);
        assert_eq!(blocked.target, AimTarget::Vehicle(v_entity), "{name}");
        app.world.despawn(enemy);
    }
}

/// Every vehicle the orbit rig must frame: each scene's vehicles (each in
/// turn the player's, with what is coupled to it) and the excavator.
const SCENES: [&str; 14] = [
    "test.weapons.mg",
    "fleet.sedan",
    "fleet.police_sedan",
    "fleet.panel_van",
    "fleet.ambulance",
    "fleet.armoured_van",
    "fleet.armoured_car",
    "fleet.cab_truck",
    "fleet.box_truck",
    "fleet.city_bus",
    "fleet.semi_tractor",
    "test.rig.crash",
    "test.props",
    "test.excavator",
];

fn settled(id: &str) -> App {
    let mut app = App::new();
    let mut s = scenarios::make(id).expect("registered");
    s.build(&mut app, 7);
    app.step_ticks(30);
    app
}

/// The excavator's five bodies as the rig's boxes.
fn excavator_body(app: &mut App) -> Option<(RigBody, Quat)> {
    let (bodies, root) = {
        let mut q = app.world.query::<&fate_game::excavator::Excavator>();
        let x = q.iter(&app.world).next()?;
        let p = app.world.resource::<Physics>();
        (x.bodies, p.world.body_state(x.bodies[0]))
    };
    let mut q = app.world.query::<(
        &fate_game::physics::SimBody,
        &fate_game::physics::BodyShapes,
        &fate_core::Transform,
    )>();
    let boxes = q
        .iter(&app.world)
        .filter(|(b, ..)| bodies.contains(&b.0))
        .flat_map(|(_, s, t)| rig_boxes(s, t))
        .collect::<Vec<_>>();
    Some((
        RigBody {
            root: root.pos,
            boxes,
        },
        root.rot,
    ))
}

/// Points along every edge of the vehicle's boxes, 65 per edge.
fn edge_points(body: &RigBody) -> Vec<Vec3> {
    let c = body.corners();
    let mut out = Vec::new();
    for b in c.chunks(8) {
        for i in 0..8usize {
            for bit in [1usize, 2, 4] {
                if i & bit == 0 {
                    for k in 0..=64 {
                        out.push(b[i].lerp(b[i | bit], k as f32 / 64.0));
                    }
                }
            }
        }
    }
    out
}

/// The rig's checks for one vehicle: from every yaw, look pitch and zoom,
/// the line of fire clears the vehicle and the eye stays above the ground
/// and outside it; facing its heading, some pitch puts the reticle on a
/// drone 3 m in front of its bumper at ground level, past nothing of the
/// vehicle.
fn check_rig(name: &str, app: &mut App, body: &RigBody, rot: Quat, own: Option<Entity>) {
    let rig = orbit_rig();
    let floor = body.floor();
    let cfg = AimConfig::builtin();
    let mut chase = aim_chase_camera();
    for yaw_step in 0..8 {
        let yaw = yaw_step as f32 * std::f32::consts::FRAC_PI_4;
        for pitch_deg in pitch_samples() {
            for distance in [1.0, rig.zoom_ref_m, 25.0] {
                let orbit = OrbitCamera {
                    target: Vec3::ZERO,
                    yaw,
                    pitch: -pitch_deg.to_radians(),
                    distance,
                };
                let at = format!("{name}: yaw {yaw:.2} look {pitch_deg:.0}° zoom {distance}");
                let cam = play_camera(CameraMode::Orbit, &mut chase, &orbit, body, rot, DT);
                let dir = (cam.target - cam.eye).normalize();
                // The reticle's line is the player's look pitch.
                assert!(
                    (dir.y.asin().to_degrees() - pitch_deg).abs() < 0.05,
                    "{at}: line at {}",
                    dir.y.asin().to_degrees()
                );
                assert!(
                    body.first_hit(cam.eye, dir, cfg.aim_max_m, 0.0).is_none(),
                    "{at}: the line of fire meets the own vehicle"
                );
                if let Some(v) = own {
                    let hit = cast_aim_ray(&app.world, cam.eye, dir, cfg.aim_max_m, &[]);
                    assert_ne!(hit.target, AimTarget::Vehicle(v), "{at}");
                }
                assert!(
                    cam.eye.y >= floor + rig.ground_clear_m - 1e-3,
                    "{at}: eye {} under the ground clearance over {floor}",
                    cam.eye.y
                );
                assert!(
                    body.first_hit(cam.eye, Vec3::Y, 0.0, 0.0).is_none(),
                    "{at}: eye inside the vehicle"
                );
                // Looking up to about 70°, the vehicle stays in the bottom
                // quarter of the frame, below the reticle.
                if (35.0..=70.0).contains(&pitch_deg) && distance == rig.zoom_ref_m {
                    let vp = cam.view_proj(ASPECT);
                    let seen = edge_points(body).iter().any(|c| {
                        let p = vp * c.extend(1.0);
                        let n = p.truncate() / p.w;
                        p.w > 0.0 && n.x.abs() <= 0.35 && (-0.95..=-0.4).contains(&n.y)
                    });
                    assert!(seen, "{at}: the vehicle is not in the bottom quarter");
                }
            }
        }
    }
    // The close drone, straight ahead of the vehicle's front.
    let fwd = {
        let f = rot * Vec3::NEG_Z;
        Vec3::new(f.x, 0.0, f.z).normalize()
    };
    let front = body.reach(fwd);
    let half = 0.35;
    let drone_at = body.root + fwd * (front + 3.0);
    let drone_at = Vec3::new(drone_at.x, floor + half, drone_at.z);
    let enemy = app
        .world
        .spawn(Hitbox {
            pos: drone_at,
            rot: Quat::IDENTITY,
            obb: Obb {
                centre: (0.0, 0.0, 0.0),
                half: (half, half, half),
            },
        })
        .id();
    let heading = (-fwd.x).atan2(-fwd.z);
    // Every half degree below the horizon and a little either side of the
    // heading (the shoulder offsets the line of fire), as the player's
    // drag would.
    let pitches = (0..=(-rig.min_pitch_deg * 2.0) as i32).map(|i| -(i as f32) * 0.5);
    let reached = pitches
        .flat_map(|p| (-30..=30).map(move |y| (p, heading + (y as f32 * 0.5).to_radians())))
        .any(|(pitch_deg, yaw)| {
            let orbit = OrbitCamera {
                target: Vec3::ZERO,
                yaw,
                pitch: -pitch_deg.to_radians(),
                distance: rig.zoom_ref_m,
            };
            let cam = play_camera(CameraMode::Orbit, &mut chase, &orbit, body, rot, DT);
            let dir = (cam.target - cam.eye).normalize();
            let hit = cast_aim_ray(&app.world, cam.eye, dir, cfg.aim_max_m, &[]);
            hit.target == AimTarget::Enemy(enemy)
                && body.first_hit(cam.eye, dir, hit.distance, 0.0).is_none()
        });
    app.world.despawn(enemy);
    assert!(
        reached,
        "{name}: no pitch puts the reticle on a drone 3 m in front of the bumper"
    );
}

#[test]
fn the_orbit_rig_aims_clear_of_every_vehicle_from_straight_down_to_straight_up() {
    let mut checked = 0;
    for id in SCENES {
        let mut app = settled(id);
        if let Some((body, rot)) = excavator_body(&mut app) {
            check_rig(&format!("{id} excavator"), &mut app, &body, rot, None);
            checked += 1;
        }
        let n = app
            .world
            .get_resource::<Vehicles>()
            .map_or(0, |v| v.0.len());
        for k in 0..n {
            let (body, rot, own) = vehicle_body(&app, k);
            let name = format!("{id} {}", app.world.resource::<Vehicles>().0[k].assembly.id);
            check_rig(&name, &mut app, &body, rot, Some(own[0]));
            checked += 1;
        }
    }
    assert!(checked >= 16, "{checked} vehicles checked");
}

#[test]
fn the_orbit_rig_curves_are_smooth_and_in_range() {
    let rig = orbit_rig();
    // No snaps: a tenth of a degree moves the boom, the pivot height and
    // its slide by little, all the way through the range.
    let mut last = rig.sample(rig.min_pitch_deg);
    let mut p = rig.min_pitch_deg;
    while p < rig.max_pitch_deg {
        p += 0.1;
        let s = rig.sample(p);
        assert!((s.0 - last.0).abs() < 0.02, "boom jumps at {p}°");
        assert!((s.1 - last.1).abs() < 0.01, "pivot height jumps at {p}°");
        assert!((s.2 - last.2).abs() < 0.01, "pivot slide jumps at {p}°");
        assert!(s.0 >= 0.0 && s.1 > rig.body_clear_m, "{p}°: {s:?}");
        last = s;
    }
    assert!(rig.max_pitch_deg >= 90.0 - 1e-3, "looks straight up");
    // Every host it names drives or is possessed.
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data");
    let ids: Vec<String> = ["possessables", "vehicles"]
        .iter()
        .flat_map(|d| std::fs::read_dir(format!("{root}/{d}")).expect("data dir"))
        .filter_map(|e| std::fs::read_to_string(e.ok()?.path()).ok())
        .filter_map(|t| {
            let at = t.find("id: \"")? + 5;
            Some(t[at..at + t[at..].find('"')?].to_string())
        })
        .collect();
    for id in rig.hosts.keys() {
        assert!(ids.contains(id), "{id} is not a vehicle or possessable");
    }
}
