//! Headless acceptance tests for FATE-143: self-occlusion, convergence,
//! turret follow, blocked limits, and Sync aim-assist cone.

use bevy_ecs::message::Messages;
use fate_core::{App, CurrentInputs, InputFrame, Quat, Vec3};
use fate_game::ability_systems::{Alien, Aliens, sync_aim_cone_rad};
use fate_game::aim::{AimConfig, AimTarget, cast_aim_ray, solve_firing_solution};
use fate_game::physics::Physics;
use fate_game::scenarios;
use fate_game::vehicle::{DriverInput, Vehicles};
use fate_game::weapons::{
    Armaments, BUTTON_FIRE, Hitbox, ProjectileModel, TargetHit, WeaponControl,
};
use fate_meta::ChipStat;
use fate_meta::chips::ChipTotals;
use fate_sim::PhysicsWorld;
use fate_sim::vehicle::Obb;

fn pickup_app() -> App {
    let mut app = App::new();
    let mut s = scenarios::make("test.weapons.mg").expect("registered");
    s.build(&mut app, 7);
    // Step a few ticks so vehicles settle and armaments/hitboxes initialise.
    app.step_ticks(5);
    app
}

#[test]
fn aim_ray_excludes_own_pickup_bed_and_mounted_weapon() {
    let mut app = pickup_app();
    let (v_entity, v_pos, v_rot) = {
        let p = app.world.resource::<Physics>();
        let vs = app.world.resource::<Vehicles>();
        let v = &vs.0[0];
        let st = p.world.body_state(v.assembly.root);
        (v.entity, st.pos, st.rot)
    };
    let fwd = (v_rot * Vec3::NEG_Z).normalize();
    // Place an enemy hitbox directly ahead of the pickup at cab/bed height so
    // a ray from behind passes right through the pickup's body and weapon mount.
    let target_pos = v_pos + fwd * 12.0 + Vec3::Y * 0.65;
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

    let cam_eye = v_pos - fwd * 8.0 + Vec3::Y * 0.75;
    let dir = (target_pos - cam_eye).normalize();

    // Excluding the player's own pickup must pass through the bed/cab/weapon
    // and hit the enemy behind it.
    let hit = cast_aim_ray(&app.world, cam_eye, dir, 200.0, &[v_entity]);
    assert_eq!(hit.target, AimTarget::Enemy(enemy));
    assert!(hit.point.distance(target_pos) < 1.0);

    // Without exclusion, the ray would have been blocked by the pickup itself.
    let self_hit = cast_aim_ray(&app.world, cam_eye, dir, 200.0, &[]);
    assert_eq!(self_hit.target, AimTarget::Vehicle(v_entity));
}

#[test]
fn ray_convergence_hits_30cm_target_at_20_100_and_300m_from_1m_offset_mount() {
    let cfg = AimConfig::builtin();
    let dt = 1.0 / 60.0;
    for dist in [20.0f32, 100.0, 300.0] {
        let mut app = pickup_app();
        // Zero spread and set Ray model on active mount, offset 1 m left of vehicle centre.
        let (v_entity, v_pos, v_rot) = {
            let p = app.world.resource::<Physics>();
            let vs = app.world.resource::<Vehicles>();
            let v = &vs.0[0];
            let st = p.world.body_state(v.assembly.root);
            (v.entity, st.pos, st.rot)
        };
        {
            let mut arms = app.world.resource_mut::<Armaments>();
            let arm = arms.0.get_mut(&v_entity).unwrap();
            let m = &mut arm.mounts[0];
            m.pivot = Vec3::new(-1.0, 1.4, 0.0);
            m.muzzle = Vec3::new(0.0, 0.0, -0.8);
            m.profile.stability = 100.0;
            m.profile.projectile = ProjectileModel::Ray { speed: 900.0 };
        }
        // Make spread zero so we test pure geometric convergence.
        {
            let mut wcfg = app
                .world
                .resource_mut::<fate_game::weapons::WeaponsConfig>();
            wcfg.weapons.shared.spread_min_deg = 0.0;
            wcfg.weapons.shared.spread_max_deg = 0.0;
        }
        let fwd = (v_rot * Vec3::NEG_Z).normalize();
        let aim_point = cfg.reference_eye(v_pos, v_rot) + fwd * dist;
        let enemy = app
            .world
            .spawn(Hitbox {
                pos: aim_point,
                rot: Quat::IDENTITY,
                obb: Obb {
                    centre: (0.0, 0.0, 0.0),
                    half: (0.15, 0.15, 0.15),
                },
            })
            .id();

        // Let the turret slew to the converged solution, then fire.
        let mut hit_pos = None;
        for step in 0..90 {
            let (pos, rot) = {
                let p = app.world.resource::<Physics>();
                let vs = app.world.resource::<Vehicles>();
                let st = p.world.body_state(vs.0[0].assembly.root);
                (st.pos, st.rot)
            };
            let (yaw, pitch, range) = cfg.encode_aim_input(pos, rot, aim_point);
            let f = InputFrame {
                brake: 255,
                buttons: if step >= 30 { BUTTON_FIRE } else { 0 },
                aim_yaw: yaw,
                aim_pitch: pitch,
                aim_range: range,
                ..Default::default()
            };
            app.world.insert_resource(CurrentInputs(vec![f]));
            app.step_ticks(1);
            let msgs = app.world.resource::<Messages<TargetHit>>();
            if let Some(ev) = msgs
                .iter_current_update_messages()
                .find(|e| e.target == enemy)
            {
                hit_pos = Some(ev.pos);
                break;
            }
        }
        let got = hit_pos.unwrap_or_else(|| panic!("missed 0.3 m target at {dist} m"));
        let err = got.distance(aim_point);
        assert!(
            err <= 0.15 + 0.15 * 3.0_f32.sqrt(),
            "at {dist} m hit point error {err:.3} m"
        );
        // Also verify the pure solver direction passes within 0.15 m of aim_point.
        let muzzle = v_pos + Vec3::new(-1.0, 1.4, -0.8);
        let sol =
            solve_firing_solution(muzzle, aim_point, ProjectileModel::Ray { speed: 900.0 }, dt);
        let closest = muzzle + sol.dir * (aim_point - muzzle).dot(sol.dir);
        assert!(closest.distance(aim_point) < 0.01);
    }
}

#[test]
fn turret_follows_at_turn_speed_fires_along_barrel_and_reports_blocked_limit() {
    let mut app = pickup_app();
    let v_entity = app.world.resource::<Vehicles>().0[0].entity;
    {
        let mut wcfg = app
            .world
            .resource_mut::<fate_game::weapons::WeaponsConfig>();
        wcfg.weapons.shared.spread_min_deg = 0.0;
        wcfg.weapons.shared.spread_max_deg = 0.0;
    }
    // Swing reticle 60 deg right and fire immediately before turret finishes slewing.
    let target_dir = Quat::from_rotation_y(-60.0_f32.to_radians()) * Vec3::NEG_Z;
    let (yaw, pitch) = fate_game::weapons::aim_angles(target_dir);
    let f = InputFrame {
        brake: 255,
        buttons: BUTTON_FIRE,
        aim_yaw: yaw,
        aim_pitch: pitch,
        aim_range: InputFrame::encode_aim_range(100.0),
        ..Default::default()
    };
    app.world.insert_resource(CurrentInputs(vec![f]));
    app.step_ticks(1);
    {
        let arms = app.world.resource::<Armaments>();
        let m = &arms.0[&v_entity].mounts[0];
        // Light mount slews at 180 deg/s = 3 deg/tick, so after 1 tick it is NOT aligned yet.
        assert!(!m.aligned, "barrel should still be slewing after 1 tick");
        let projs = app.world.resource::<fate_game::weapons::Projectiles>();
        assert!(!projs.0.is_empty(), "firing while unaligned still fires");
        let p_dir = projs.0[0].vel.normalize();
        // Round leaves along the barrel's actual direction, NOT snapped to target_dir!
        assert!(
            p_dir.dot(m.barrel_dir) > 0.999,
            "round must leave along barrel, dot={}",
            p_dir.dot(m.barrel_dir)
        );
        assert!(
            p_dir.dot(target_dir) < 0.95,
            "round must not snap to reticle"
        );
    }
    // After 30 ticks (0.5 s -> 90 deg slew budget), barrel reaches the target.
    for _ in 0..30 {
        app.world.insert_resource(CurrentInputs(vec![f]));
        app.step_ticks(1);
    }
    {
        let arms = app.world.resource::<Armaments>();
        let m = &arms.0[&v_entity].mounts[0];
        assert!(m.aligned, "barrel should align after slewing");
        assert!(!m.blocked);
    }
    // Now aim steeply downward (-40 deg, below -10 deg pitch limit) -> blocked.
    let steep = Vec3::new(
        0.0,
        -libm::sinf(40.0_f32.to_radians()),
        -libm::cosf(40.0_f32.to_radians()),
    );
    let (syaw, spitch) = fate_game::weapons::aim_angles(steep);
    let f_blocked = InputFrame {
        brake: 255,
        aim_yaw: syaw,
        aim_pitch: spitch,
        aim_range: InputFrame::encode_aim_range(50.0),
        ..Default::default()
    };
    app.world.insert_resource(CurrentInputs(vec![f_blocked]));
    app.step_ticks(1);
    let arms = app.world.resource::<Armaments>();
    let m = &arms.0[&v_entity].mounts[0];
    assert!(m.blocked, "steep downward aim must report blocked");
}

#[test]
fn sync_50_aim_assist_hits_0_8_deg_off_reticle_and_zero_chips_misses() {
    fn run_with_sync(sync_pts: u8) -> bool {
        let mut app = pickup_app();
        let cfg = AimConfig::builtin();
        let (v_entity, v_pos, v_rot) = {
            let p = app.world.resource::<Physics>();
            let vs = app.world.resource::<Vehicles>();
            let v = &vs.0[0];
            let st = p.world.body_state(v.assembly.root);
            (v.entity, st.pos, st.rot)
        };
        // Ensure driver 0 has the requested Sync chip total.
        let mut totals = ChipTotals::default();
        let sync_idx = ChipStat::ALL
            .iter()
            .position(|s| *s == ChipStat::Sync)
            .unwrap();
        totals.0[sync_idx] = sync_pts;
        let expected_cone = sync_aim_cone_rad(&totals);
        if sync_pts == 50 {
            assert!((expected_cone.to_degrees() - 1.0).abs() < 1e-4);
        } else {
            assert_eq!(expected_cone, 0.0);
        }
        let mut aliens = Aliens::default();
        let mut alien = Alien::conduit();
        alien.totals = totals;
        aliens.0.insert(0, alien);
        app.world.insert_resource(aliens);
        app.world
            .entity_mut(v_entity)
            .insert((DriverInput(0), WeaponControl::default()));

        {
            let mut wcfg = app
                .world
                .resource_mut::<fate_game::weapons::WeaponsConfig>();
            wcfg.weapons.shared.spread_min_deg = 0.0;
            wcfg.weapons.shared.spread_max_deg = 0.0;
            let mut arms = app.world.resource_mut::<Armaments>();
            arms.0.get_mut(&v_entity).unwrap().mounts[0]
                .profile
                .projectile = ProjectileModel::Hitscan;
        }

        let eye = cfg.reference_eye(v_pos, v_rot);
        let fwd = (v_rot * Vec3::NEG_Z).normalize();
        let right = (v_rot * Vec3::X).normalize();
        // Place a small target 80 m ahead, 0.8 degrees off the reticle ray
        // (lateral offset = 80 * tan(0.8 deg) ≈ 1.117 m, box half = 0.10 m).
        let dist = 80.0f32;
        let off_m = dist * libm::tanf(0.8_f32.to_radians());
        let target_pos = eye + fwd * dist + right * off_m;
        let enemy = app
            .world
            .spawn(Hitbox {
                pos: target_pos,
                rot: Quat::IDENTITY,
                obb: Obb {
                    centre: (0.0, 0.0, 0.0),
                    half: (0.10, 0.10, 0.10),
                },
            })
            .id();

        let aim_point = eye + fwd * dist;
        for step in 0..45 {
            let (pos, rot) = {
                let p = app.world.resource::<Physics>();
                let vs = app.world.resource::<Vehicles>();
                let st = p.world.body_state(vs.0[0].assembly.root);
                (st.pos, st.rot)
            };
            let (yaw, pitch, range) = cfg.encode_aim_input(pos, rot, aim_point);
            let f = InputFrame {
                brake: 255,
                buttons: if step >= 20 { BUTTON_FIRE } else { 0 },
                aim_yaw: yaw,
                aim_pitch: pitch,
                aim_range: range,
                ..Default::default()
            };
            app.world.insert_resource(CurrentInputs(vec![f]));
            app.step_ticks(1);
            let msgs = app.world.resource::<Messages<TargetHit>>();
            if msgs
                .iter_current_update_messages()
                .any(|e| e.target == enemy)
            {
                return true;
            }
        }
        false
    }

    assert!(
        run_with_sync(50),
        "Sync 50 (1 deg cone) must snap and hit target 0.8 deg off reticle"
    );
    assert!(
        !run_with_sync(0),
        "0 Sync chips (0 deg cone) must miss target 0.8 deg off reticle"
    );
}
