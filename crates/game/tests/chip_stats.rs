//! FATE-53 (spec 07a §12): the core chip stats with no sim caller before,
//! each shown with and without the chip at the spec's numbers:
//!
//! - Integrity: the driven vehicle takes stat × 0.25 % less damage;
//! - Sync: the steering rate rises by stat × 0.15 %;
//! - Overclock: heat dissipates and the reload runs stat × 0.3 % faster.
//!
//! The chips are set on the sim's alien directly; `alien_chips.rs` covers
//! loading them from the store.

use bevy_ecs::message::Messages;
use fate_core::{App, CurrentInputs, InputFrame, Tick};
use fate_game::ability_systems::{self, Alien, Aliens};
use fate_game::scenarios;
use fate_game::vehicle::{ControlState, DriverInput, PartHealth, Vehicles};
use fate_game::weapons::{self, Armaments, HitEvent};
use fate_meta::ChipStat;
use fate_meta::chips::ChipTotals;

fn totals(stat: ChipStat, points: u8) -> ChipTotals {
    let mut t = ChipTotals::default();
    let i = ChipStat::ALL.iter().position(|s| *s == stat).unwrap();
    t.0[i] = points;
    t
}

fn build(id: &str) -> (App, Box<dyn scenarios::Scenario>) {
    let mut s = scenarios::make(id).expect("registered");
    let mut app = App::new();
    s.build(&mut app, 1);
    (app, s)
}

/// Gives player 0's alien `t`.
fn chip(app: &mut App, t: ChipTotals) {
    let mut aliens = app.world.get_resource_or_insert_with(Aliens::default);
    aliens.0.entry(0).or_insert_with(Alien::conduit).totals = t;
}

fn player_vehicle(app: &mut App) -> bevy_ecs::entity::Entity {
    let mut q = app
        .world
        .query::<(bevy_ecs::entity::Entity, &DriverInput)>();
    q.iter(&app.world)
        .find(|(_, d)| d.0 == 0)
        .map(|(e, _)| e)
        .expect("player 0 drives")
}

/// The frame's health lost to one 100-damage hit on the player's frame.
fn frame_loss(chips: Option<ChipTotals>) -> f32 {
    let (mut app, _) = build("test.abilities.dash");
    if let Some(t) = chips {
        chip(&mut app, t);
    }
    app.step_ticks(2);
    let v = player_vehicle(&mut app);
    let (part, part_entity) = {
        let vs = app.world.resource::<Vehicles>();
        let e = vs.0.iter().find(|x| x.entity == v).unwrap();
        let i = e
            .assembly
            .parts
            .iter()
            .position(|p| p.kind == fate_sim::vehicle::PartKind::Frame)
            .unwrap();
        (i, e.parts[i])
    };
    let before = app.world.get::<PartHealth>(part_entity).unwrap().current;
    app.world
        .resource_mut::<Messages<HitEvent>>()
        .write(HitEvent {
            shooter: v,
            target_vehicle: v,
            part,
            damage: 100.0,
            pos: fate_core::Vec3::ZERO,
            tick: 2,
        });
    app.step_ticks(1);
    before - app.world.get::<PartHealth>(part_entity).unwrap().current
}

#[test]
fn integrity_takes_a_quarter_percent_per_point_off_the_damage() {
    let plain = frame_loss(None);
    assert!((plain - 100.0).abs() < 1e-3, "no chip: {plain}");
    // 40 points: 40 × 0.25 % = 10 % off.
    let forty = frame_loss(Some(totals(ChipStat::Integrity, 40)));
    assert!((forty - 90.0).abs() < 1e-3, "Integrity 40: {forty}");
    // 100 points would be 25 %, the cap.
    let full = frame_loss(Some(totals(ChipStat::Integrity, 100)));
    assert!((full - 75.0).abs() < 1e-3, "Integrity 100: {full}");
}

/// The steering command after `ticks` of full right lock from centre.
fn steer_after(chips: Option<ChipTotals>, ticks: u32) -> f32 {
    let (mut app, _) = build("test.abilities.dash");
    if let Some(t) = chips {
        chip(&mut app, t);
    }
    let full = InputFrame {
        steer: 127,
        ..InputFrame::default()
    };
    for _ in 0..ticks {
        app.world.insert_resource(CurrentInputs(vec![full]));
        app.step_ticks(1);
    }
    let v = player_vehicle(&mut app);
    app.world.get::<ControlState>(v).unwrap().steer_cmd.abs()
}

#[test]
fn sync_raises_the_steering_rate_by_0_15_percent_per_point() {
    // Six ticks is well short of full lock, so the command moves at the rate
    // every tick.
    let plain = steer_after(None, 6);
    let synced = steer_after(Some(totals(ChipStat::Sync, 60)), 6);
    assert!(plain > 0.0, "it steers");
    // 60 points: 60 × 0.15 % = 9 % faster.
    let ratio = synced / plain;
    assert!((ratio - 1.09).abs() < 1e-3, "Sync 60: ratio {ratio}");
}

#[test]
fn sync_aim_cone_is_0_02_degrees_per_point() {
    let cone = ability_systems::sync_aim_cone_rad(&totals(ChipStat::Sync, 50));
    assert!((cone.to_degrees() - 1.0).abs() < 1e-4, "Sync 50: {cone}");
}

/// Player 0's first weapon in test.weapons.mg, firing from tick 0: the tick
/// its first overheat lock ends, its heat then, and the heat when it began.
fn mg_lock(chips: Option<ChipTotals>) -> (f32, f32) {
    let (mut app, mut s) = build("test.weapons.mg");
    if let Some(t) = chips {
        chip(&mut app, t);
    }
    let v = player_vehicle(&mut app);
    let mount = |app: &App| {
        app.world
            .resource::<Armaments>()
            .0
            .get(&v)
            .map(|a| a.mounts[0].clone())
    };
    let mut at_lock = None;
    for t in 0..3_000u32 {
        app.world.insert_resource(CurrentInputs(s.inputs(Tick(t))));
        app.step_ticks(1);
        let Some(m) = mount(&app) else { continue };
        match at_lock {
            None if m.lock_left > 0.0 => at_lock = Some(m.heat),
            Some(h) if m.lock_left <= 0.0 => return (h, m.heat),
            _ => {}
        }
    }
    panic!("the gun never overheated and recovered")
}

#[test]
fn overclock_speeds_heat_dissipation_by_0_3_percent_per_point() {
    let cfg = weapons::WeaponsConfig::builtin();
    let s = &cfg.weapons.shared;
    // Over the 2 s lock the gun sheds 25/s × 2 s plainly, and 15 % more with
    // Overclock 50 (50 × 0.3 %).
    let (h0, h1) = mg_lock(None);
    let plain = h0 - h1;
    let (k0, k1) = mg_lock(Some(totals(ChipStat::Overclock, 50)));
    let over = k0 - k1;
    let want = s.heat_dissipation_per_s * s.overheat_lock_s;
    assert!(
        (plain - want).abs() < 1.0,
        "plain: shed {plain}, want {want}"
    );
    assert!(
        (over / plain - 1.15).abs() < 0.01,
        "Overclock 50: {over} vs {plain}"
    );
}

#[test]
fn overclock_speeds_the_reload_by_0_3_percent_per_point() {
    let cfg = weapons::WeaponsConfig::builtin();
    let s = &cfg.weapons.shared;
    let profile = weapons::resolve(cfg, "mg.heavy", &[]).expect("heavy MG");
    let reload_ticks = |overclock: Option<f32>| {
        let mut m = weapons::Mount {
            anchor: "ANCHOR_mount_hood".into(),
            label: "HOOD L".into(),
            size: fate_sim::vehicle::MountSize::Light,
            part: 0,
            profile: profile.clone(),
            yaw: 0.0,
            pitch: 0.0,
            pivot: fate_core::Vec3::ZERO,
            muzzle: fate_core::Vec3::NEG_Z,
            rounds: 0,
            reload_left: profile.reload_s,
            heat: 0.0,
            lock_left: 0.0,
            cooldown: 0.0,
            fired: 0,
            idle_s: 0.0,
            aligned: true,
            blocked: false,
            shortfall_m: 0.0,
            barrel_dir: fate_core::Vec3::NEG_Z,
            muzzle_world: fate_core::Vec3::ZERO,
        };
        let mut n = 0u32;
        while m.reload_left > 0.0 {
            m.step_overclocked(s, false, 1.0 / 60.0, overclock);
            n += 1;
        }
        n
    };
    let plain = reload_ticks(None);
    let k = fate_game::abilities::chips().overclock_mult(&totals(ChipStat::Overclock, 50));
    let over = reload_ticks(Some(k));
    // The reload's ticks at 60 Hz, and with Overclock 50 (50 × 0.3 % =
    // 1.15) that many over 1.15.
    let want = (profile.reload_s * 60.0).round() as u32;
    // One tick of slack: 1/60 s steps do not sum exactly in f32.
    assert!(
        plain.abs_diff(want) <= 1,
        "{} s at 60 Hz: {plain} ticks",
        profile.reload_s
    );
    assert!((k - 1.15).abs() < 1e-6, "Overclock 50: x{k}");
    let want_over = (want as f32 / 1.15).ceil() as u32;
    assert!(
        over.abs_diff(want_over) <= 1,
        "Overclock 50: {over} ticks, want {want_over}"
    );
}
