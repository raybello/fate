//! FATE-51 part 2 acceptance (spec 07a §12): Conduit's Storm Host kills
//! four grouped Skitters, the EMP stalls a vehicle and disables drones, the
//! dash has two charges, an empty cell refuses everything, every cast spends
//! its energy, and the meter fills with damage dealt.

use fate_core::{App, CurrentInputs, Tick};
use fate_game::abilities::{self, AbilitySlot, Refusal};
use fate_game::ability_systems::{AbilityLog, Aliens};
use fate_game::ai::HollowStats;
use fate_game::scenarios::{self, AbilityProbe, CAST_TICK};

fn build(id: &str) -> (App, Box<dyn scenarios::Scenario>) {
    let mut s = scenarios::make(id).expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    (app, s)
}

fn run(id: &str) -> App {
    let (mut app, mut s) = build(id);
    for t in 0..s.default_ticks() {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    app
}

fn conduit() -> &'static dyn abilities::Lineage {
    abilities::lineage("lineage.conduit").expect("conduit")
}

#[test]
fn storm_host_kills_four_grouped_skitters_and_spends_its_energy() {
    let app = run("test.abilities.storm_host");
    let log = app.world.resource::<AbilityLog>();
    let p = app.world.resource::<AbilityProbe>();
    let stats = app.world.resource::<HollowStats>();
    assert_eq!(log.casts, vec![(CAST_TICK as u64, 0, AbilitySlot::Super)]);
    assert_eq!(
        log.refusals,
        vec![(
            (CAST_TICK + 60) as u64,
            0,
            AbilitySlot::Super,
            Refusal::Active
        )]
    );
    assert_eq!(stats.killed, 4, "{stats:?}");
    assert_eq!(stats.rammed, 0);
    assert_eq!(*p.alive.last().unwrap(), 0);
    // Every Skitter falls within two strikes (35 damage, 60 HP), so in about
    // half a second of the cast.
    let dead = p.alive.iter().position(|n| *n == 0).unwrap() as u32;
    assert!(dead <= CAST_TICK + 31, "all dead at tick {dead}");
    let d = &conduit().def().storm_host;
    let spent = p.charge[CAST_TICK as usize - 1] - p.charge[CAST_TICK as usize];
    assert!((spent - d.energy_kwh).abs() < 1e-3, "spent {spent}");
    // The kills are the player's: they count in the solo claim.
    let ledger = app.world.resource::<fate_game::ai::HollowLedger>();
    assert_eq!(ledger.kills.values().sum::<u16>(), 4);
    assert_eq!(app.world.resource::<Aliens>().0[&0].state.meter, 0.0);
}

#[test]
fn the_emp_stalls_a_pickup_and_disables_skitters_then_cools_down() {
    let app = run("test.abilities.emp");
    let log = app.world.resource::<AbilityLog>();
    let p = app.world.resource::<AbilityProbe>();
    let d = &conduit().def().emp;
    assert_eq!(log.casts, vec![(CAST_TICK as u64, 0, AbilitySlot::Pulse)]);
    assert_eq!(
        log.refusals,
        vec![(
            (CAST_TICK + 60) as u64,
            0,
            AbilitySlot::Pulse,
            Refusal::Cooldown
        )]
    );
    assert_eq!(p.stalled_ticks as u64, abilities::ticks(d.engine_stall_s));
    assert_eq!(p.max_disabled, 3);
    let spent = p.charge[CAST_TICK as usize - 1] - p.charge[CAST_TICK as usize];
    assert!((spent - d.energy_kwh).abs() < 1e-3, "spent {spent}");
}

#[test]
fn the_dash_has_two_charges_and_moves_the_pickup_sideways() {
    let app = run("test.abilities.dash");
    let log = app.world.resource::<AbilityLog>();
    let p = app.world.resource::<AbilityProbe>();
    let casts: Vec<u64> = log.casts.iter().map(|c| c.0).collect();
    assert_eq!(casts, vec![120, 150]);
    assert_eq!(
        log.refusals,
        vec![(180, 0, AbilitySlot::Surge, Refusal::Cooldown)]
    );
    // The pickup drives toward −Z; the dash adds about delta_v to the right
    // (+X) within a tick or two (the tyres take some back).
    let dv = conduit().def().dash.delta_v_mps;
    let before = p.vel[119].x;
    let after = p.vel[121].x;
    assert!(after - before > 0.6 * dv, "lateral {before} -> {after}");
}

#[test]
fn an_empty_cell_refuses_every_ability() {
    let app = run("test.abilities.limp");
    let log = app.world.resource::<AbilityLog>();
    assert!(log.casts.is_empty());
    let why: Vec<(AbilitySlot, Refusal)> = log.refusals.iter().map(|r| (r.2, r.3)).collect();
    assert_eq!(
        why,
        vec![
            (AbilitySlot::Pulse, Refusal::Limp),
            (AbilitySlot::Surge, Refusal::Limp),
            (AbilitySlot::Super, Refusal::MeterNotFull),
        ]
    );
}

#[test]
fn damage_dealt_fills_the_meter() {
    let (mut app, _) = build("test.abilities.dash");
    let pickup = app.world.resource::<fate_game::vehicle::Vehicles>().0[0].entity;
    app.step_ticks(1);
    app.world
        .resource_mut::<bevy_ecs::message::Messages<fate_game::weapons::TargetHit>>()
        .write(fate_game::weapons::TargetHit {
            shooter: pickup,
            target: pickup,
            damage: 120.0,
            pos: fate_core::Vec3::ZERO,
            tick: 1,
        });
    app.step_ticks(1);
    let meter = app.world.resource::<Aliens>().0[&0].state.meter;
    let per = conduit().def().storm_host.meter_per_damage;
    assert!((meter - 120.0 * per).abs() < 1e-3, "meter {meter}");
}

#[test]
fn abilities_follow_the_alien_across_a_vehicle_swap() {
    use fate_game::ability_systems::BUTTON_SURGE;
    use fate_game::vehicle::{DriverInput, Vehicles};
    let (mut app, mut s) = build("test.abilities.dash");
    // One dash in the first pickup (the scenario presses at tick 120).
    for t in 0..125 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
    }
    assert_eq!(app.world.resource::<AbilityLog>().casts.len(), 1);
    // The alien moves to a second pickup.
    let first = app.world.resource::<Vehicles>().0[0].entity;
    let lib = fate_game::content::library().unwrap();
    let def = fate_game::content::vehicle(scenarios::PICKUP).unwrap();
    let second = fate_game::vehicle::spawn_vehicle(
        &mut app,
        &def,
        &lib,
        fate_sim::Isometry::from_pos(fate_core::Vec3::new(20.0, 0.02, 0.0)),
    )
    .unwrap();
    app.world.entity_mut(first).remove::<DriverInput>();
    app.world.entity_mut(second).insert(DriverInput(0));
    let press = |b: u32| {
        vec![fate_core::InputFrame {
            buttons: b,
            ..Default::default()
        }]
    };
    // The second charge works in the new vehicle; the third is refused: the
    // charges came with the alien.
    for (t, b) in [(130, BUTTON_SURGE), (131, 0), (140, BUTTON_SURGE), (141, 0)] {
        app.world.insert_resource(CurrentInputs(press(b)));
        app.step_ticks(1);
        let _ = t;
    }
    let log = app.world.resource::<AbilityLog>();
    assert_eq!(log.casts.len(), 2, "{:?}", log.casts);
    assert_eq!(log.refusals.len(), 1, "{:?}", log.refusals);
    assert_eq!(log.refusals[0].3, Refusal::Cooldown);
}
