//! Backend conformance tests from spec 06a §3. Every test is generic over
//! [`PhysicsWorld`], so a new backend (Jolt, FATE-14) adds one line to `backends!`.

use fate_sim::*;
use glam::{Quat, Vec3};

const CFG: StepConfig = StepConfig {
    dt: 1.0 / 60.0,
    substeps: 4,
    gravity: Vec3::new(0.0, -9.81, 0.0),
};

fn run<W: PhysicsWorld>(w: &mut W, ticks: u32) -> Vec<PhysicsEvent> {
    let mut ev = Vec::new();
    for _ in 0..ticks {
        w.step(&CFG, &mut ev);
    }
    ev
}

fn ground<W: PhysicsWorld>(w: &mut W) -> BodyHandle {
    let g = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, -0.5, 0.0),
        ..Default::default()
    });
    let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::new(50.0, 0.5, 50.0)));
    c.groups = CollisionGroups::new(groups::TERRAIN, groups::ALL);
    w.add_collider(g, &c);
    g
}

fn cube<W: PhysicsWorld>(w: &mut W, pos: Vec3, half: f32, mass: f32) -> BodyHandle {
    let b = w.add_body(&BodyDesc {
        pos,
        mass: Some(mass),
        ..Default::default()
    });
    w.add_collider(b, &ColliderDesc::new(Shape::Cuboid(Vec3::splat(half))));
    b
}

fn free_fall<W: PhysicsWorld>(mut w: W) {
    let b = cube(&mut w, Vec3::new(0.0, 100.0, 0.0), 0.5, 10.0);
    run(&mut w, 60);
    let fell = 100.0 - w.body_state(b).pos.y;
    assert!(
        (fell - 4.905).abs() <= 4.905 * 0.01,
        "fell {fell} m, expected 4.905 ±1%"
    );
}

fn revolute_limit_holds<W: PhysicsWorld>(mut w: W, multibody: bool) {
    // A fixed post with a horizontal bar hinged about Z, limited to ±0.3 rad.
    // Gravity tries to swing the bar down to -π/2.
    let post = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, 5.0, 0.0),
        ..Default::default()
    });
    let bar = w.add_body(&BodyDesc {
        pos: Vec3::new(1.0, 5.0, 0.0),
        mass: Some(10.0),
        ..Default::default()
    });
    w.add_collider(
        bar,
        &ColliderDesc::new(Shape::Cuboid(Vec3::new(1.0, 0.05, 0.05))),
    );
    let mut j = JointDesc::new(
        post,
        bar,
        Isometry::IDENTITY,
        Isometry::from_pos(Vec3::new(-1.0, 0.0, 0.0)),
        JointKind::Revolute {
            axis: Vec3::Z,
            limits: Some((-0.3, 0.3)),
        },
    );
    j.multibody = multibody;
    w.add_joint(&j);
    run(&mut w, 180);
    let s = w.body_state(bar);
    let (axis, angle) = s.rot.to_axis_angle();
    let signed = angle * axis.z.signum();
    assert!(
        (-0.32..=0.32).contains(&signed),
        "hinge angle {signed} outside limits"
    );
    // The bar must still hang off the hinge.
    let tip_anchor = s.pos + s.rot * Vec3::new(-1.0, 0.0, 0.0);
    assert!(
        tip_anchor.distance(Vec3::new(0.0, 5.0, 0.0)) < 0.02,
        "hinge drifted to {tip_anchor}"
    );
}

/// A 50 kg block hangs from a fixed joint. The joint carries ~50·9.81·dt_sub N·s per substep.
fn fixed_joint_breaks<W: PhysicsWorld>(
    mut w: W,
    threshold: f32,
) -> (Vec<PhysicsEvent>, JointHandle) {
    let anchor = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, 10.0, 0.0),
        ..Default::default()
    });
    let block = cube(&mut w, Vec3::new(0.0, 9.0, 0.0), 0.25, 50.0);
    let mut j = JointDesc::new(
        anchor,
        block,
        Isometry::IDENTITY,
        Isometry::from_pos(Vec3::new(0.0, 1.0, 0.0)),
        JointKind::Fixed,
    );
    j.break_impulse = Some(threshold);
    let jh = w.add_joint(&j);
    let ev = run(&mut w, 30);
    (ev, jh)
}

fn breakable_joint<W: PhysicsWorld>(make: impl Fn() -> W) {
    let per_substep = 50.0 * 9.81 * CFG.dt / CFG.substeps as f32; // ≈ 2.04 N·s
    // Well above the load: holds.
    let (ev, _) = fixed_joint_breaks(make(), per_substep * 3.0);
    assert!(ev.is_empty(), "joint broke under its threshold: {ev:?}");
    // Below the load: breaks once, emits JointBroken with the impulse.
    let (ev, j) = fixed_joint_breaks(make(), per_substep * 0.5);
    let broken: Vec<_> = ev
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::JointBroken { joint, impulse } => Some((*joint, *impulse)),
            _ => None,
        })
        .collect();
    assert_eq!(broken.len(), 1, "events: {ev:?}");
    assert_eq!(broken[0].0, j);
    assert!(broken[0].1 > per_substep * 0.5);
}

fn breakable_joint_is_removed<W: PhysicsWorld>(mut w: W) {
    let anchor = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(0.0, 10.0, 0.0),
        ..Default::default()
    });
    let block = cube(&mut w, Vec3::new(0.0, 9.0, 0.0), 0.25, 50.0);
    let mut j = JointDesc::new(
        anchor,
        block,
        Isometry::IDENTITY,
        Isometry::from_pos(Vec3::new(0.0, 1.0, 0.0)),
        JointKind::Fixed,
    );
    j.break_impulse = Some(0.5);
    let jh = w.add_joint(&j);
    run(&mut w, 60);
    assert!(!w.joint_exists(jh));
    // Once broken the block free-falls.
    assert!(w.body_state(block).pos.y < 8.0);
}

/// A small pile of jointed, contacting bodies to exercise the solver.
fn scene<W: PhysicsWorld>(w: &mut W) -> Vec<BodyHandle> {
    ground(w);
    let mut out = Vec::new();
    for i in 0..4 {
        for k in 0..3 {
            out.push(cube(
                w,
                Vec3::new(
                    i as f32 * 0.7 - 1.0,
                    0.5 + k as f32 * 0.55,
                    (i % 2) as f32 * 0.1,
                ),
                0.25,
                5.0 + i as f32,
            ));
        }
    }
    // A pendulum chain with a spring and a motorised wheel.
    let top = w.add_body(&BodyDesc {
        kind: BodyKind::Fixed,
        pos: Vec3::new(5.0, 4.0, 0.0),
        ..Default::default()
    });
    let arm = cube(w, Vec3::new(5.5, 4.0, 0.0), 0.1, 3.0);
    let mut ja = JointDesc::new(
        top,
        arm,
        Isometry::IDENTITY,
        Isometry::from_pos(Vec3::new(-0.5, 0.0, 0.0)),
        JointKind::Spherical,
    );
    // Exercise the reduced-coordinate path in snapshots and determinism.
    ja.multibody = true;
    w.add_joint(&ja);
    let wheel = w.add_body(&BodyDesc {
        pos: Vec3::new(6.0, 4.0, 0.0),
        rot: Quat::from_rotation_z(std::f32::consts::FRAC_PI_2),
        ..Default::default()
    });
    w.add_collider(
        wheel,
        &ColliderDesc::new(Shape::Cylinder {
            half_h: 0.1,
            r: 0.3,
        }),
    );
    let mut jw = JointDesc::new(
        arm,
        wheel,
        Isometry::from_pos(Vec3::new(0.5, 0.0, 0.0)),
        Isometry::IDENTITY,
        JointKind::Revolute {
            axis: Vec3::X,
            limits: None,
        },
    );
    jw.motor = Some(Motor {
        target_vel: 10.0,
        max_force: 50.0,
    });
    w.add_joint(&jw);
    let bob = cube(w, Vec3::new(5.0, 2.5, 0.0), 0.2, 4.0);
    w.add_joint(&JointDesc::new(
        top,
        bob,
        Isometry::IDENTITY,
        Isometry::IDENTITY,
        JointKind::Spring {
            rest: 1.2,
            stiffness: 400.0,
            damping: 20.0,
        },
    ));
    out.extend([arm, wheel, bob]);
    out
}

fn snapshot_restore<W: PhysicsWorld>(make: impl Fn() -> W) {
    let mut a = make();
    scene(&mut a);
    run(&mut a, 30);
    let snap = a.snapshot();
    let h0 = a.state_hash();

    // Restoring into a fresh world reproduces the hash exactly...
    let mut b = make();
    b.restore(&snap);
    assert_eq!(b.state_hash(), h0);

    // ...and keeps simulating identically.
    run(&mut a, 60);
    run(&mut b, 60);
    assert_eq!(a.state_hash(), b.state_hash());

    // Rewinding the original works too.
    a.restore(&snap);
    assert_eq!(a.state_hash(), h0);
}

/// A world saved between removing jointed bodies and the next step: the
/// removal's island edits are part of the snapshot, so the restored world
/// steps on as the original does (FATE-62: a late joiner's world, captured
/// on the tick a husk was cleared away, broke Rapier's island bookkeeping).
fn snapshot_after_removals<W: PhysicsWorld>(make: impl Fn() -> W) {
    for multibody in [false, true] {
        let mut a = make();
        let bodies = scene(&mut a);
        // The two lower cubes of the first stack, joined: removed below while
        // the top one, in their island, stays.
        let mut j = JointDesc::new(
            bodies[0],
            bodies[1],
            Isometry::from_pos(Vec3::new(0.0, 0.275, 0.0)),
            Isometry::from_pos(Vec3::new(0.0, -0.275, 0.0)),
            JointKind::Fixed,
        );
        j.multibody = multibody;
        a.add_joint(&j);
        run(&mut a, 30);
        a.remove_body(bodies[0]);
        a.remove_body(bodies[1]);
        let snap = a.snapshot();
        let mut b = make();
        b.restore(&snap);
        run(&mut a, 60);
        run(&mut b, 60);
        assert_eq!(a.state_hash(), b.state_hash(), "multibody {multibody}");
    }
}

fn two_runs_same_hash<W: PhysicsWorld>(make: impl Fn() -> W) {
    let go = || {
        let mut w = make();
        let bodies = scene(&mut w);
        let mut hashes = Vec::new();
        let mut ev = Vec::new();
        for t in 0..240u32 {
            // Deterministic scripted input.
            let b = bodies[(t as usize) % bodies.len()];
            w.apply_force_at(
                b,
                Vec3::new(30.0, 0.0, 10.0),
                w.body_state(b).pos + Vec3::Y * 0.1,
            );
            w.step(&CFG, &mut ev);
            if t % 60 == 59 {
                hashes.push(w.state_hash());
            }
        }
        hashes
    };
    let a = go();
    let b = go();
    assert_eq!(a, b);
    // And the scene actually moved.
    assert_eq!(a.len(), 4);
    assert_ne!(a[0], a[3]);
}

/// Whatever a ray hits lies in the body's box, wherever the body went.
fn body_bounds_hold_every_hit<W: PhysicsWorld>(mut w: W) {
    let b = cube(&mut w, Vec3::new(0.0, 3.0, 0.0), 0.5, 10.0);
    w.add_collider(b, &ColliderDesc::new(Shape::Ball(0.9)));
    let mut s = w.body_state(b);
    s.lin_vel = Vec3::new(4.0, 2.0, -1.0);
    s.ang_vel = Vec3::new(3.0, 1.0, 2.0);
    w.set_body_state(b, &s);
    for _ in 0..20 {
        run(&mut w, 1);
        let Some((lo, hi)) = w.body_bounds(b) else {
            return; // the backend does not say
        };
        let at = w.body_state(b).pos;
        for from in [Vec3::X, Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z, Vec3::ONE] {
            let hit = w
                .raycast(at + from * 5.0, -from, 20.0, QueryFilter::default())
                .expect("aimed at it");
            let slack = Vec3::splat(1e-3);
            assert!(hit.point.cmpge(lo - slack).all() && hit.point.cmple(hi + slack).all());
        }
        assert!((hi - lo).max_element() < 3.0, "no larger than it need be");
    }
}

fn raycast_hits_ground<W: PhysicsWorld>(mut w: W) {
    let g = ground(&mut w);
    let car = cube(&mut w, Vec3::new(0.0, 3.0, 0.0), 0.5, 10.0);
    // Queries see the world as of the last step.
    w.step(
        &StepConfig {
            gravity: Vec3::ZERO,
            ..CFG
        },
        &mut Vec::new(),
    );
    // Ray straight down from inside the cube: excluding the cube finds the ground.
    let filter = QueryFilter {
        exclude_body: Some(car),
        ..Default::default()
    };
    let hit = w
        .raycast(Vec3::new(0.0, 3.0, 0.0), -Vec3::Y, 10.0, filter)
        .expect("ray hit");
    assert_eq!(hit.body, g);
    assert!((hit.toi - 3.0).abs() < 1e-3);
    assert!(hit.normal.dot(Vec3::Y) > 0.99);
    // Filtering out TERRAIN misses it.
    let only_cargo = QueryFilter {
        groups: CollisionGroups::new(groups::ALL, groups::CARGO),
        exclude_body: Some(car),
        ..Default::default()
    };
    assert!(
        w.raycast(Vec3::new(0.0, 3.0, 0.0), -Vec3::Y, 10.0, only_cargo)
            .is_none()
    );
    // Shape cast a ball down onto the ground.
    let sh = w
        .shape_cast(
            &Shape::Ball(0.5),
            Vec3::new(4.0, 5.0, 0.0),
            Quat::IDENTITY,
            -Vec3::Y,
            10.0,
            QueryFilter::default(),
        )
        .expect("shape hit");
    assert_eq!(sh.body, g);
    assert!((sh.toi - 4.5).abs() < 1e-2, "toi {}", sh.toi);
}

fn contact_events<W: PhysicsWorld>(mut w: W) {
    ground(&mut w);
    let b = w.add_body(&BodyDesc {
        pos: Vec3::new(0.0, 3.0, 0.0),
        mass: Some(20.0),
        ..Default::default()
    });
    let mut c = ColliderDesc::new(Shape::Cuboid(Vec3::splat(0.25)));
    c.contact_event_impulse = Some(5.0);
    let ch = w.add_collider(b, &c);
    let ev = run(&mut w, 60);
    let hits: Vec<_> = ev
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::Contact {
                a,
                b,
                impulse,
                point,
            } => Some((*a, *b, *impulse, *point)),
            _ => None,
        })
        .collect();
    assert!(!hits.is_empty(), "no contact event for a 20 kg landing");
    let (a, bb, imp, p) = hits[0];
    assert!(a == ch || bb == ch);
    assert!(imp > 5.0);
    assert!(p.y.abs() < 0.1, "contact point {p}");
}

fn remove_body_cleans_up<W: PhysicsWorld>(mut w: W) {
    let a = cube(&mut w, Vec3::new(0.0, 5.0, 0.0), 0.5, 1.0);
    let b = cube(&mut w, Vec3::new(2.0, 5.0, 0.0), 0.5, 1.0);
    let j = w.add_joint(&JointDesc::new(
        a,
        b,
        Isometry::IDENTITY,
        Isometry::from_pos(Vec3::new(-2.0, 0.0, 0.0)),
        JointKind::Fixed,
    ));
    w.remove_body(a);
    assert!(!w.body_exists(a));
    assert!(!w.joint_exists(j));
    assert!(w.body_exists(b));
    // Handles are not reused.
    let c = cube(&mut w, Vec3::ZERO, 0.5, 1.0);
    assert_eq!(c, BodyHandle(2));
    run(&mut w, 5);
}

fn mass_and_inertia<W: PhysicsWorld>(mut w: W) {
    // Same shape, inertia_scale 4 spins up 4x slower under the same torque.
    let mk = |w: &mut W, x: f32, scale: f32| {
        let b = w.add_body(&BodyDesc {
            pos: Vec3::new(x, 0.0, 0.0),
            mass: Some(12.0),
            inertia_scale: scale,
            ..Default::default()
        });
        w.add_collider(b, &ColliderDesc::new(Shape::Ball(0.12)));
        b
    };
    let a = mk(&mut w, 0.0, 1.0);
    let b = mk(&mut w, 5.0, 4.0);
    let cfg = StepConfig {
        gravity: Vec3::ZERO,
        ..CFG
    };
    w.apply_torque(a, Vec3::Y);
    w.apply_torque(b, Vec3::Y);
    w.step(&cfg, &mut Vec::new());
    let (wa, wb) = (w.body_state(a).ang_vel.y, w.body_state(b).ang_vel.y);
    assert!(wa > 0.0);
    assert!((wa / wb - 4.0).abs() < 0.05, "ratio {}", wa / wb);
    // Forces last one step only.
    w.step(&cfg, &mut Vec::new());
    assert!((w.body_state(a).ang_vel.y - wa).abs() < 1e-4);
}

/// A body with a mass but no collider (the vehicle arms and hubs since
/// FATE-101) has a 1 m sphere's inertia, 0.4·m·0.5², times `inertia_scale`,
/// on every backend (FATE-114: Jolt used a 1 cm sphere's, which let the
/// suspension chain diverge).
fn colliderless_inertia<W: PhysicsWorld>(mut w: W) {
    let mk = |w: &mut W, x: f32, scale: f32| {
        w.add_body(&BodyDesc {
            pos: Vec3::new(x, 0.0, 0.0),
            mass: Some(40.0),
            inertia_scale: scale,
            ..Default::default()
        })
    };
    let a = mk(&mut w, 0.0, 1.0);
    let b = mk(&mut w, 5.0, 4.0);
    let cfg = StepConfig {
        gravity: Vec3::ZERO,
        ..CFG
    };
    w.apply_torque(a, Vec3::Y);
    w.apply_torque(b, Vec3::Y);
    w.step(&cfg, &mut Vec::new());
    // ω = τ·dt / I with I = 0.4 × 40 × 0.25 = 4 kg·m².
    let expect = CFG.dt / 4.0;
    let (wa, wb) = (w.body_state(a).ang_vel.y, w.body_state(b).ang_vel.y);
    assert!(
        (wa / expect - 1.0).abs() < 0.02,
        "ω {wa}, expected {expect}"
    );
    assert!((wa / wb - 4.0).abs() < 0.05, "ratio {}", wa / wb);
}

/// Shifting the origin moves every body by the same offset and changes nothing else:
/// a shifted run stays within float rounding of an unshifted one, and it is
/// deterministic.
fn shift_origin_moves_everything<W: PhysicsWorld>(make: impl Fn() -> W) {
    let offset = Vec3::new(16.0 * 4.0, 0.0, -16.0 * 64.0);
    let go = |shift: bool| {
        let mut w = make();
        let bodies = scene(&mut w);
        let mut ev = Vec::new();
        for t in 0..120u32 {
            if shift && t == 60 {
                let before: Vec<_> = bodies.iter().map(|&b| w.body_state(b)).collect();
                w.shift_origin(offset);
                for (&b, s0) in bodies.iter().zip(&before) {
                    let s1 = w.body_state(b);
                    assert!(
                        (s1.pos - (s0.pos - offset)).length() < 1e-3,
                        "body {b:?} not shifted"
                    );
                    assert_eq!(s1.lin_vel, s0.lin_vel);
                    assert_eq!(s1.sleeping, s0.sleeping);
                }
            }
            w.step(&CFG, &mut ev);
        }
        (
            bodies.iter().map(|&b| w.body_state(b)).collect::<Vec<_>>(),
            w.state_hash(),
        )
    };
    let (plain, _) = go(false);
    let (shifted, h1) = go(true);
    let (_, h2) = go(true);
    assert_eq!(h1, h2, "shifted runs must be deterministic");
    for (a, b) in plain.iter().zip(&shifted) {
        let d = (a.pos - (b.pos + offset)).length();
        assert!(d < 0.01, "shifted run diverged by {d} m");
    }
}

macro_rules! backends {
    ($($name:ident => $make:expr, contacts: $contacts:expr);* $(;)?) => {$(
        mod $name {
            use super::*;
            #[test] fn free_fall() { super::free_fall($make) }
            #[test] fn body_bounds_hold_every_hit() { super::body_bounds_hold_every_hit($make) }
            #[test] fn revolute_limit_holds() { super::revolute_limit_holds($make, false) }
            #[test] fn revolute_limit_holds_multibody() { super::revolute_limit_holds($make, true) }
            #[test] fn contact_events() {
                // Backends without post-solve contact impulses (Jolt) skip this.
                if $contacts { super::contact_events($make) }
            }
            #[test] fn fixed_joint_breaks_at_threshold() { super::breakable_joint(|| $make) }
            #[test] fn broken_joint_is_removed() { super::breakable_joint_is_removed($make) }
            #[test] fn snapshot_restore_same_hash() { super::snapshot_restore(|| $make) }
            #[test] fn snapshot_after_removals() { super::snapshot_after_removals(|| $make) }
            #[test] fn two_runs_same_hash() { super::two_runs_same_hash(|| $make) }
            #[test] fn raycast_and_shape_cast() { super::raycast_hits_ground($make) }
            #[test] fn remove_body_cleans_up() { super::remove_body_cleans_up($make) }
            #[test] fn mass_and_inertia() { super::mass_and_inertia($make) }
            #[test] fn colliderless_inertia() { super::colliderless_inertia($make) }
            #[test] fn shift_origin_moves_everything() { super::shift_origin_moves_everything(|| $make) }
        }
    )*};
}

#[cfg(feature = "rapier")]
backends! {
    rapier => RapierWorld::new(), contacts: true;
    rapier_internal_substeps => RapierWorld::with_options(RapierOptions { internal_substeps: true, ..Default::default() }), contacts: true;
}

#[cfg(feature = "jolt")]
backends! {
    jolt => JoltWorld::new(), contacts: false;
}
