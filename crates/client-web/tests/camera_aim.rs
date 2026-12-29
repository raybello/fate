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

use fate_client_web::demo::{CameraMode, aim_chase_camera, aim_orbit_framing, play_camera};
use fate_core::{App, Quat, Vec3};
use fate_game::aim::{AimConfig, AimTarget, cast_aim_ray};
use fate_game::physics::Physics;
use fate_game::scenarios;
use fate_game::vehicle::Vehicles;
use fate_game::weapons::{Hitbox, Hitboxes};
use fate_render::{Camera, OrbitCamera};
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
/// orbit view across its yaw, pitch and zoom.
fn views(pos: Vec3, rot: Quat) -> Vec<(String, CameraMode, Camera)> {
    let mut out = Vec::new();
    for mode in CameraMode::ALL {
        match mode {
            CameraMode::Chase => {
                let mut chase = aim_chase_camera();
                for _ in 0..120 {
                    play_camera(mode, &mut chase, &OrbitCamera::default(), pos, rot, DT);
                }
                let cam = play_camera(mode, &mut chase, &OrbitCamera::default(), pos, rot, DT);
                out.push(("chase".to_string(), mode, cam));
            }
            CameraMode::Orbit => {
                let f = aim_orbit_framing();
                let mut chase = aim_chase_camera();
                for yaw_step in 0..8 {
                    let yaw = yaw_step as f32 * std::f32::consts::FRAC_PI_4;
                    for pitch in [f.min_pitch, 0.2, 0.35, f.max_pitch, 1.4] {
                        for distance in [1.0, f.min_distance, 12.0, 25.0] {
                            let orbit = OrbitCamera {
                                target: Vec3::ZERO,
                                yaw,
                                pitch,
                                distance,
                            };
                            let cam = play_camera(mode, &mut chase, &orbit, pos, rot, DT);
                            out.push((
                                format!("orbit yaw {yaw:.2} pitch {pitch:.2} distance {distance}"),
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
fn every_camera_mode_puts_the_reticle_clear_of_the_own_vehicle() {
    let app = pickup_app();
    let (v_entity, pos, rot) = {
        let p = app.world.resource::<Physics>();
        let v = &app.world.resource::<Vehicles>().0[0];
        let st = p.world.body_state(v.assembly.root);
        (v.entity, st.pos, st.rot)
    };
    let corners = vehicle_corners(&app);
    let cfg = AimConfig::builtin();
    let f = aim_orbit_framing();
    for (name, mode, cam) in views(pos, rot) {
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
        let zoomed = mode == CameraMode::Chase || {
            let dist = (cam.eye - pos).length();
            dist >= 8.0
        };
        if zoomed {
            let root = vp.project_point3(pos);
            assert!(
                root.x.abs() < 1.0 && root.y > -1.0 && root.y < 0.0,
                "{name}: vehicle at {root}"
            );
        }
        if mode == CameraMode::Orbit {
            let flat = Vec3::new(cam.eye.x - pos.x, 0.0, cam.eye.z - pos.z).length();
            let up = cam.eye.y - pos.y;
            let p = up.atan2(flat);
            let (lo, hi) = f.pitch_range((cam.eye - pos).length());
            assert!(p <= hi + 1e-4 && p >= lo - 1e-4, "{name}: pitch {p}");
        }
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
    for (name, _, cam) in views(pos, rot) {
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
