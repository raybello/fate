//! FATE-31 acceptance (spec 06b §10): damage from contact impulses, part
//! loss, debris turning into salvage, wrecks and the events they send.

use bevy_ecs::message::Messages;
use fate_core::audio::{AudioEvent, AudioEventKind};
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{App, CurrentInputs, Tick};
use fate_game::damage::{self, PartBroken, PartDamaged, VehicleWrecked, WreckCause, Wrecked};
use fate_game::scavenge::{Pickup, PickupContents};
use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};
use fate_game::vehicle::{DebrisOf, DriverInput, PartHealth, Vehicles};
use fate_sim::vehicle::PartKind;

fn build(kind: PickupTestKind) -> (App, PickupTest) {
    let mut s = PickupTest(kind);
    let mut app = App::new();
    s.build(&mut app, 1);
    (app, s)
}

fn step(app: &mut App, s: &mut PickupTest, from: u32, to: u32) {
    for t in from..to {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
}

fn drain<M: bevy_ecs::message::Message>(app: &mut App) -> Vec<M> {
    app.world.resource_mut::<Messages<M>>().drain().collect()
}

fn health(app: &App, kind: PartKind) -> Vec<(bool, f32)> {
    let v = &app.world.resource::<Vehicles>().0[0];
    v.assembly
        .parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind == kind)
        .map(|(i, p)| {
            let h = app
                .world
                .get::<PartHealth>(v.parts[i])
                .map_or(0.0, |h| h.current);
            (p.attached, h)
        })
        .collect()
}

fn part_id_off(app: &App, id: &str) -> usize {
    let v = &app.world.resource::<Vehicles>().0[0];
    v.assembly
        .parts
        .iter()
        .filter(|p| p.part_id == id && !p.attached)
        .count()
}

/// 80 km/h into a wall: the hood and a fender break off, the frame
/// survives, the vehicle is not wrecked, and the events fire.
#[test]
fn crash_breaks_the_hood_and_a_fender_and_the_frame_survives() {
    let (mut app, mut s) = build(PickupTestKind::Crash);
    let n = s.default_ticks();
    step(&mut app, &mut s, 0, n);
    let frame = health(&app, PartKind::Frame)[0];
    let engine = health(&app, PartKind::Engine)[0];
    eprintln!(
        "crash: frame {:.0}, engine {:.0}, hood off {}, fenders off {}, tyres {:?}",
        frame.1,
        engine.1,
        part_id_off(&app, "panel.pickup_hood"),
        part_id_off(&app, "panel.pickup_fender"),
        health(&app, PartKind::Tire)
    );
    assert_eq!(
        part_id_off(&app, "panel.pickup_hood"),
        1,
        "the hood stayed on"
    );
    assert!(
        part_id_off(&app, "panel.pickup_fender") >= 1,
        "no fender came off"
    );
    assert!(frame.0 && frame.1 > 0.5 * 4000.0, "frame {frame:?}");
    assert!(engine.0 && engine.1 > 0.0, "engine {engine:?}");
    let v = app.world.resource::<Vehicles>().0[0].entity;
    assert!(
        app.world.get::<Wrecked>(v).is_none(),
        "wrecked by an 80 km/h crash"
    );

    let damaged = drain::<PartDamaged>(&mut app);
    let broken = drain::<PartBroken>(&mut app);
    let vfx = drain::<VfxEvent>(&mut app);
    let audio = drain::<AudioEvent>(&mut app);
    let count = |k: VfxKind| vfx.iter().filter(|e| e.kind == k).count();
    eprintln!(
        "events: {} damaged, {} broken ({} detached), sparks {}, part breaks {}, fire {}, audio part breaks {}",
        damaged.len(),
        broken.len(),
        broken.iter().filter(|b| b.detached).count(),
        count(VfxKind::Sparks),
        count(VfxKind::PartBreak),
        count(VfxKind::Fire),
        audio
            .iter()
            .filter(|a| a.kind == AudioEventKind::PartBreak)
            .count()
    );
    assert!(damaged.iter().any(|d| d.kind == PartKind::Frame));
    assert!(broken.iter().filter(|b| b.detached).count() >= 2);
    assert!(count(VfxKind::Sparks) >= 1);
    assert!(count(VfxKind::PartBreak) >= 2);
    assert!(
        audio
            .iter()
            .filter(|a| a.kind == AudioEventKind::PartBreak)
            .count()
            >= 2
    );
    assert!(vfx.iter().all(|e| (0.0..=1.0).contains(&e.intensity)));
}

/// FATE-122: the 80 km/h crash leaves its dents on the panels' skin, within
/// 2 cm of the render surface (they were recorded at the contact point, up
/// to about a metre off), and a panel that breaks off keeps its dents.
#[test]
fn crash_dents_sit_on_the_panel_skin_and_ride_on_debris() {
    use fate_game::damage::{DentMap, project_to_surface};
    use fate_game::vehicle::PartSlot;
    let (mut app, mut s) = build(PickupTestKind::Crash);
    let n = s.default_ticks();
    step(&mut app, &mut s, 0, n);
    let mut q = app
        .world
        .query::<(bevy_ecs::entity::Entity, &DentMap, &PartSlot)>();
    let v = &app.world.resource::<Vehicles>().0[0];
    let mut gaps = Vec::new();
    let mut on_debris = 0;
    for (e, map, slot) in q.iter(&app.world) {
        let part = &v.assembly.parts[slot.index];
        assert_eq!(part.kind, PartKind::Panel, "{}", part.part_id);
        for d in map.dents.iter().filter(|d| d.depth > 0.0) {
            let gap = d
                .pos
                .distance(project_to_surface(&part.render_shapes, d.pos));
            gaps.push((gap, part.part_id.clone()));
            if app.world.get::<DebrisOf>(e).is_some() {
                on_debris += 1;
            }
        }
    }
    gaps.sort_by(|a, b| a.0.total_cmp(&b.0));
    let at = |f: f32| gaps[((gaps.len() - 1) as f32 * f) as usize].0;
    eprintln!(
        "crash dents: {} ({} on debris), gap to the skin median {:.3} m, p90 {:.3} m, max {:.3} m ({})",
        gaps.len(),
        on_debris,
        at(0.5),
        at(0.9),
        at(1.0),
        gaps.last().map_or("", |g| g.1.as_str())
    );
    assert!(gaps.len() >= 3, "only {} dents", gaps.len());
    assert!(on_debris >= 1, "no dents on the panels that broke off");
    assert!(at(1.0) <= 0.02, "a dent sits {:.3} m off the skin", at(1.0));
}

/// A 30 m drop onto rock wrecks the vehicle: the landing destroys the tyres.
#[test]
fn a_30_m_drop_onto_rock_wrecks_the_vehicle() {
    let (mut app, mut s) = build(PickupTestKind::Drop30);
    let n = s.default_ticks();
    step(&mut app, &mut s, 0, n);
    let v = &app.world.resource::<Vehicles>().0[0];
    let e = v.entity;
    let punctured = v.tires.iter().filter(|t| t.state.punctured).count();
    let w = app.world.get::<Wrecked>(e).copied();
    eprintln!(
        "drop30: {w:?}, punctured {punctured}, tyres {:?}",
        health(&app, PartKind::Tire)
    );
    let w = w.expect("not wrecked");
    // FATE-46: tyres are no longer vital; the frame takes the landing share
    // too, so a drop of 20 m or more is a frame wreck.
    assert_eq!(w.cause, WreckCause::Frame, "{w:?}");
    assert_eq!(punctured, 4);
    let wrecks = drain::<VehicleWrecked>(&mut app);
    assert_eq!(wrecks.len(), 1);
    let vfx = drain::<VfxEvent>(&mut app);
    assert!(vfx.iter().any(|e| e.kind == VfxKind::Explosion));
    assert!(
        vfx.iter()
            .any(|e| e.kind == VfxKind::Wreck && e.attach.is_some())
    );
}

/// Debris lies for exactly 20 s, then turns into salvage worth 30 % of the
/// part's material bill.
#[test]
fn debris_turns_into_salvage_after_20_s() {
    let (mut app, mut s) = build(PickupTestKind::Crash);
    // Drive until the first part comes off.
    let mut t = 0;
    let off = loop {
        step(&mut app, &mut s, t, t + 1);
        t += 1;
        let b = drain::<PartBroken>(&mut app);
        if let Some(b) = b.into_iter().find(|b| b.detached) {
            break b;
        }
        assert!(t < 1200, "nothing came off");
    };
    let life = (damage::DamageRules::builtin().debris_life_s * 60.0) as u32;
    step(&mut app, &mut s, t, t + life - 1);
    assert!(
        app.world.get::<DebrisOf>(off.part).is_some(),
        "gone before 20 s"
    );
    step(&mut app, &mut s, t + life - 1, t + life + 1);
    assert!(
        app.world.get_entity(off.part).is_err(),
        "still debris after 20 s"
    );
    let mut q = app.world.query::<&Pickup>();
    let steel: u32 = q
        .iter(&app.world)
        .filter_map(|p| match &p.contents {
            PickupContents::Material { id, grams } if id == "mat.scrap_steel" => Some(*grams),
            _ => None,
        })
        .sum();
    eprintln!(
        "salvage: {steel} g of scrap steel from the first {:?}",
        off.kind
    );
    // A 25 kg panel: 25 × 850 g/kg × 30 %.
    assert!(steel >= 6375, "{steel} g");
}

/// A destroyed engine gives no torque; a destroyed gearbox holds its gear.
#[test]
fn a_dead_engine_and_a_stuck_gearbox_stop_working() {
    let (mut app, mut s) = build(PickupTestKind::Accel);
    damage::install(&mut app);
    // Three seconds at full throttle, then the gearbox dies.
    step(&mut app, &mut s, 0, 210);
    let set = |app: &mut App, kind: PartKind| {
        let v = &app.world.resource::<Vehicles>().0[0];
        let i = v
            .assembly
            .parts
            .iter()
            .position(|p| p.kind == kind)
            .unwrap();
        let e = v.parts[i];
        app.world.get_mut::<PartHealth>(e).unwrap().current = 0.0;
    };
    set(&mut app, PartKind::Transmission);
    step(&mut app, &mut s, 210, 211);
    let gear = |app: &App| app.world.resource::<Vehicles>().0[0].drive_telemetry.gear;
    let g0 = gear(&app);
    step(&mut app, &mut s, 211, 1200);
    assert!(app.world.resource::<Vehicles>().0[0].effects.gear_stuck);
    assert_eq!(gear(&app), g0, "the stuck gearbox shifted");
    // Then the engine: no wheel torque at full throttle.
    set(&mut app, PartKind::Engine);
    step(&mut app, &mut s, 1200, 1260);
    let v = &app.world.resource::<Vehicles>().0[0];
    assert!(v.effects.engine_dead);
    let torque: f32 = v.wheel_torque.iter().map(|t| t.max(0.0)).sum();
    assert!(torque < 1.0, "a dead engine drives {torque} N·m");
    let vfx = drain::<VfxEvent>(&mut app);
    assert!(
        vfx.iter()
            .any(|e| e.kind == VfxKind::Fire && e.attach.is_some())
    );
}

/// Where wrecks are free, the player's wrecked vehicle is replaced at camp
/// by a fresh stock one once the spark ends.
#[test]
fn a_wreck_respawns_the_player_at_camp() {
    let (mut app, mut s) = build(PickupTestKind::Drop30);
    app.world.insert_resource(damage::WreckRespawn {
        camp: fate_sim::Isometry::from_pos(fate_core::Vec3::new(10.0, 0.05, 0.0)),
        vehicle: "vehicle.pickup_4x4_art".into(),
        mode: damage::WreckMode::Free,
    });
    // The spark nobody steers times out after 15 s; then the vehicle comes.
    step(&mut app, &mut s, 0, 1200);
    let vs = &app.world.resource::<Vehicles>().0;
    assert_eq!(vs.len(), 2, "no fresh vehicle");
    let (wreck, fresh) = (vs[0].entity, vs[1].entity);
    assert!(app.world.get::<DriverInput>(wreck).is_none());
    assert!(app.world.get::<DriverInput>(fresh).is_some());
    assert!(app.world.get::<Wrecked>(wreck).is_some_and(|w| w.respawned));
    assert!(
        app.world.get::<fate_game::garage::Finish>(fresh).is_none(),
        "free mode gave the loaner"
    );
}

/// Where wrecks are permanent (FATE-46), the player gets the scrap loaner
/// once the spark ends, the wreck can't be driven, and its husk leaves the
/// world after 120 s while its fallen parts stay as debris.
#[test]
fn a_permanent_wreck_gives_the_loaner_and_its_husk_leaves() {
    let (mut app, mut s) = build(PickupTestKind::Drop30);
    app.world.insert_resource(damage::WreckRespawn {
        camp: fate_sim::Isometry::from_pos(fate_core::Vec3::new(10.0, 0.05, 0.0)),
        vehicle: "vehicle.pickup_4x4_art".into(),
        mode: damage::WreckMode::Permanent,
    });
    step(&mut app, &mut s, 0, 200);
    let wreck = app.world.resource::<Vehicles>().0[0].entity;
    let w = *app.world.get::<Wrecked>(wreck).expect("wrecked");
    let events = drain::<damage::WreckEvent>(&mut app);
    assert_eq!(events.len(), 1);
    let ev = &events[0];
    assert_eq!((ev.vehicle, ev.cause), (wreck, WreckCause::Frame));
    // Every tyre went to 0: they lost all 1000; the frame too.
    assert_eq!(
        ev.part_damage
            .iter()
            .filter(|(a, _)| a.starts_with("ANCHOR_wheel"))
            .map(|(_, d)| *d)
            .collect::<Vec<_>>(),
        vec![1000; 4]
    );
    // Not drivable: full throttle gives no controller input.
    let c = *app
        .world
        .get::<fate_game::vehicle::VehicleController>(wreck)
        .expect("controller");
    assert_eq!(c, fate_game::vehicle::VehicleController::default());
    // The loaner once the spark ends (the owner's rule): nobody steers it,
    // so it times out 15 s after it appeared, the tick after the wreck.
    let due = w.tick + 1 + 15 * 60;
    step(&mut app, &mut s, 200, due - 10);
    assert_eq!(
        app.world.resource::<Vehicles>().0.len(),
        1,
        "the loaner came early"
    );
    step(&mut app, &mut s, due - 10, due + 2);
    let vs = &app.world.resource::<Vehicles>().0;
    assert_eq!(vs.len(), 2, "no loaner");
    let loaner = vs[1].entity;
    assert!(
        app.world.get::<fate_game::garage::Finish>(loaner).is_some(),
        "not the loaner"
    );
    assert!(app.world.get::<DriverInput>(loaner).is_some());
    assert!(app.world.get::<DriverInput>(wreck).is_none());
    // 120 s after the wreck the husk is gone; the loaner stays (now first).
    let gone = w.tick + 120 * 60;
    step(&mut app, &mut s, due + 2, gone + 2);
    let vs = &app.world.resource::<Vehicles>().0;
    assert_eq!(vs.len(), 1, "husk still there");
    assert_eq!(vs[0].entity, loaner);
    assert!(app.world.get_entity(wreck).is_err());
}

/// The damage systems cost at most 0.05 ms per vehicle per tick (release):
/// 30 art pickups, each with a hard frame contact every tick.
#[test]
#[cfg_attr(debug_assertions, ignore = "timing needs a release build")]
fn damage_costs_under_50_us_per_vehicle_per_tick() {
    use fate_game::physics::{self, Physics};
    use fate_sim::{Isometry, PhysicsEvent, PhysicsWorld};
    let mut app = App::new();
    physics::install(&mut app);
    fate_game::vehicle::install(&mut app);
    damage::install(&mut app);
    let def = fate_game::content::vehicle("vehicle.pickup_4x4_art").unwrap();
    let lib = fate_game::garage::library();
    for k in 0..30 {
        let at = Isometry::from_pos(fate_core::Vec3::new(
            (k % 6) as f32 * 6.0,
            0.5,
            (k / 6) as f32 * 8.0,
        ));
        fate_game::vehicle::spawn_vehicle(&mut app, &def, lib, at).unwrap();
    }
    app.step_ticks(1);
    let contacts: Vec<PhysicsEvent> = {
        let p = app.world.resource::<Physics>();
        app.world
            .resource::<Vehicles>()
            .0
            .iter()
            .map(|v| {
                let f = v
                    .assembly
                    .parts
                    .iter()
                    .find(|p| p.kind == PartKind::Frame)
                    .unwrap();
                PhysicsEvent::Contact {
                    a: f.colliders[0],
                    b: f.colliders[0],
                    impulse: 1_600.0,
                    point: p.world.body_state(f.body).pos,
                }
            })
            .collect()
    };
    app.world.resource_mut::<Physics>().events = contacts;
    let mut sched = damage::timing_schedule();
    sched.run(&mut app.world);
    let runs = 300;
    let t0 = std::time::Instant::now();
    for _ in 0..runs {
        sched.run(&mut app.world);
    }
    let per = t0.elapsed().as_secs_f64() * 1e3 / (runs as f64 * 30.0);
    eprintln!(
        "damage: {:.4} ms per vehicle per tick (30 vehicles, a contact each)",
        per
    );
    assert!(per <= 0.05, "{per} ms per vehicle per tick");
}

/// How a drop is disturbed in [`drop_sweep`].
#[derive(Copy, Clone, Debug)]
enum Nudge {
    None,
    /// Sideways offset of the whole pickup, m.
    Offset(f32),
    /// Pitch, degrees (nose down positive).
    Pitch(f32),
    /// Roll, degrees.
    Roll(f32),
    /// The aero drag applied 1 cm off the frame origin, sideways (the
    /// FATE-104 drag-point move): a couple of 0.01 m × drag.
    DragOffset,
    /// A steady sideways force on the frame, N.
    Side(f32),
}

/// Drops `vehicle` (the art pickup when `None`) from `height` m onto rock
/// with `nudge`; returns the wreck tick (if any), the tyres' health after the
/// run as a share of their full health, and the landing's share of the
/// running gear's health (from the fastest downward speed before it).
fn drop_with(vehicle: Option<&str>, height: f32, nudge: Nudge) -> (Option<u32>, Vec<f32>, f32) {
    use fate_core::{Quat, Vec3};
    use fate_game::physics::Physics;
    use fate_sim::PhysicsWorld;
    let mut s = PickupTest(PickupTestKind::Drop30);
    let mut app = App::new();
    let def = vehicle.map(|id| fate_game::content::vehicle(id).expect("vehicle"));
    s.build_with(&mut app, 1, None, def);
    {
        let bodies: Vec<_> = app.world.resource::<Vehicles>().0[0]
            .assembly
            .parts
            .iter()
            .map(|p| p.body)
            .collect();
        let root = app.world.resource::<Vehicles>().0[0].assembly.root;
        let mut p = app.world.resource_mut::<Physics>();
        let c = p.world.body_state(root).pos;
        let (rot, shift) = match nudge {
            Nudge::Offset(x) => (Quat::IDENTITY, Vec3::new(x, 0.0, 0.0)),
            Nudge::Pitch(d) => (Quat::from_rotation_x(-d.to_radians()), Vec3::ZERO),
            Nudge::Roll(d) => (Quat::from_rotation_z(d.to_radians()), Vec3::ZERO),
            _ => (Quat::IDENTITY, Vec3::ZERO),
        };
        let down = Vec3::new(0.0, height - 30.0, 0.0);
        for b in bodies {
            let mut st = p.world.body_state(b);
            st.pos = c + down + shift + rot * (st.pos - c);
            st.rot = rot * st.rot;
            p.world.set_body_state(b, &st);
        }
    }
    let n = s.default_ticks();
    let mut wrecked = None;
    let mut fall = 0.0f32;
    for t in 0..n {
        {
            let v = &app.world.resource::<Vehicles>().0[0];
            let (root, aero, mass) = (v.assembly.root, v.aero.clone(), v.assembly.attached_mass());
            let mut p = app.world.resource_mut::<Physics>();
            let st = p.world.body_state(root);
            fall = fall.max(-st.lin_vel.y);
            match nudge {
                Nudge::DragOffset => {
                    let speed = st.lin_vel.length();
                    if let Some(a) = aero
                        && speed > 0.1
                    {
                        let drag = 0.5 * a.air_density * a.cd_a_m2 * speed * speed
                            + a.rolling * mass * 9.81;
                        let arm = st.rot * Vec3::new(0.01, 0.0, 0.0);
                        p.world
                            .apply_torque(root, arm.cross(-st.lin_vel / speed * drag));
                    }
                }
                Nudge::Side(f) => p.world.apply_force_at(root, Vec3::new(f, 0.0, 0.0), st.pos),
                _ => {}
            }
        }
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        let e = app.world.resource::<Vehicles>().0[0].entity;
        if wrecked.is_none() && app.world.get::<Wrecked>(e).is_some() {
            wrecked = Some(t);
        }
    }
    let v = &app.world.resource::<Vehicles>().0[0];
    let tyres = v
        .assembly
        .parts
        .iter()
        .enumerate()
        .filter(|(_, p)| p.kind == PartKind::Tire)
        .map(|(i, p)| {
            app.world
                .get::<PartHealth>(v.parts[i])
                .map_or(0.0, |h| h.current)
                / p.max_health
        })
        .collect();
    let r = app.world.resource::<damage::DamageRules>();
    let h = fall * fall / (2.0 * 9.81);
    let landing = (h - r.landing_safe_m).max(0.0) / (r.landing_destroy_m - r.landing_safe_m)
        * r.underbody_share;
    (wrecked, tyres, landing)
}

/// A 30 m drop wrecks the pickup however it lands: a couple of centimetres
/// of offset, a few degrees of pitch or roll, or the drag point 1 cm off
/// (FATE-113). A 10 m drop does not, and a 0.5 m drop does nothing. The semi
/// tractor and the city bus, ten times as heavy, the same (the landing
/// counts the height fallen, not the energy).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn a_30_m_drop_wrecks_however_it_lands_and_10_m_does_not() {
    let pickup = [
        Nudge::None,
        Nudge::Offset(0.02),
        Nudge::Offset(-0.02),
        Nudge::Pitch(5.0),
        Nudge::Pitch(-5.0),
        Nudge::Roll(5.0),
        Nudge::Roll(-5.0),
        Nudge::DragOffset,
        Nudge::Side(4.0),
    ];
    let mut cases: Vec<(Option<&str>, Nudge)> = pickup.iter().map(|&n| (None, n)).collect();
    for id in ["vehicle.semi_tractor", "vehicle.city_bus"] {
        cases.push((Some(id), Nudge::None));
        cases.push((Some(id), Nudge::Roll(5.0)));
    }
    for &(id, nudge) in &cases {
        let name = id.unwrap_or("pickup");
        let (w, tyres, landing) = drop_with(id, 30.0, nudge);
        eprintln!(
            "drop sweep: {name} 30 m, {nudge:?}: wrecked at {w:?}, tyres {tyres:.2?}, landing {landing:.2} of health"
        );
        assert!(
            w.is_some(),
            "{name} 30 m, {nudge:?}: not wrecked, tyres {tyres:?}"
        );
        // A clear margin: the landing alone takes 1.3 times the health.
        assert!(landing > 1.3, "{name} 30 m, {nudge:?}: landing {landing}");
    }
    for &(id, nudge) in &cases {
        if !matches!(nudge, Nudge::None | Nudge::Roll(_) | Nudge::Pitch(_)) {
            continue;
        }
        let name = id.unwrap_or("pickup");
        for (height, keep) in [(10.0, 0.5), (0.5, 0.999)] {
            let (w, tyres, landing) = drop_with(id, height, nudge);
            eprintln!(
                "drop sweep: {name} {height} m, {nudge:?}: wrecked at {w:?}, tyres {tyres:.2?}, landing {landing:.2} of health"
            );
            assert!(
                w.is_none(),
                "{name} {height} m, {nudge:?}: wrecked, tyres {tyres:?}"
            );
            assert!(
                tyres.iter().all(|&t| t > keep),
                "{name} {height} m, {nudge:?}: tyres {tyres:?}"
            );
        }
    }
}

/// The bump course at 90 km/h (the hump, the 10 cm kerb, the washboard and
/// the potholes) with the damage model on: no vehicle loses any health,
/// heavy or light (FATE-113: the landing rule counts the height fallen).
#[test]
#[cfg_attr(debug_assertions, ignore = "release only")]
fn the_bump_course_at_90_km_h_does_no_damage() {
    let ids = [
        None,
        Some("vehicle.sedan"),
        Some("vehicle.police_sedan"),
        Some("vehicle.panel_van"),
        Some("vehicle.ambulance"),
        Some("vehicle.armoured_van"),
        Some("vehicle.armoured_car"),
        Some("vehicle.cab_truck"),
        Some("vehicle.box_truck"),
        Some("vehicle.city_bus"),
        Some("vehicle.semi_tractor"),
        Some("vehicle.crane_k51"),
    ];
    for id in ids {
        let mut s = PickupTest(PickupTestKind::Bumps90);
        let mut app = App::new();
        let def = id.map(|i| fate_game::content::vehicle(i).expect("vehicle"));
        s.build_with(&mut app, 1, None, def);
        damage::install(&mut app);
        // The crane is slow off the line: give it time to finish the course.
        let ticks = if id == Some("vehicle.crane_k51") {
            3600
        } else {
            s.default_ticks()
        };
        step(&mut app, &mut s, 0, ticks);
        let v = &app.world.resource::<Vehicles>().0[0];
        let hurt: Vec<(String, f32)> = v
            .assembly
            .parts
            .iter()
            .enumerate()
            .filter_map(|(i, p)| {
                let h = app.world.get::<PartHealth>(v.parts[i])?.current;
                (h < p.max_health).then(|| (format!("{}{}", p.part_id, p.suffix), h / p.max_health))
            })
            .collect();
        let name = id.unwrap_or("pickup");
        eprintln!(
            "bump course with damage: {name}: {} parts hurt {hurt:.2?}",
            hurt.len()
        );
        assert!(hurt.is_empty(), "{name}: {hurt:?}");
    }
}
