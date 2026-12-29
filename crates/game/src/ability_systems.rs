//! The alien's abilities in play (FATE-51 part 2, spec 07a §12): the rules
//! in [`crate::abilities`] wired into the sim.
//!
//! - **The alien carries its abilities.** [`Aliens`] holds, per player, the
//!   lineage, the summed chip stats and the [`AbilityState`] (cooldowns,
//!   dash charges, the Super meter), so a vehicle swap or a possession keeps
//!   them. The vehicle the player drives (its [`DriverInput`]) is where they
//!   act.
//! - **Inputs.** [`BUTTON_PULSE`], [`BUTTON_SURGE`] and [`BUTTON_SUPER`] in
//!   the input frame; a cast fires on the press, not while held.
//! - **The power cell.** Each cast spends its kWh from the vehicle's cell
//!   (the drivetrain's charge, FATE-97's charge system); below the limp
//!   threshold (10% of capacity, `data/power.ron`) the cell is in Limp mode
//!   and every ability is refused ([`cell_of`], [`set_charge`]).
//! - **EMP burst (Pulse).** Bursts `throw_m` ahead of the vehicle: other
//!   vehicles within `radius_m` get an [`EngineStall`], drones are disabled
//!   (`DroneHit::disable_ticks`).
//! - **Magnetic dash (Surge).** Adds `delta_v_mps` to every attached body of
//!   the vehicle, sideways toward the steering (straight ahead when the wheel
//!   is centred).
//! - **Storm Host (the Super).** Needs a full meter; for `duration_s` it
//!   strikes every `interval_s`: [`crate::abilities::storm_host_strike`] on
//!   the drones near the vehicle, the damage through
//!   [`crate::ai::HollowHits`], credited to the vehicle.
//! - **The meter** fills with the damage the player's vehicle deals (rounds
//!   on vehicles and drones), `meter_per_damage` per point, scaled by
//!   Resonance.
//!
//! [`AbilityLog`] records casts, refusals and strikes for the tests and the
//! HUD; [`fate_core::vfx::VfxEvent`]s show them.

use std::collections::BTreeMap;

use bevy_ecs::message::Messages;
use bevy_ecs::prelude::*;
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{App, CurrentInputs, Tick, Vec3};
use fate_meta::chips::ChipTotals;
use fate_sim::PhysicsWorld;

use crate::abilities::{self, AbilitySlot, AbilityState, Cell, EmpEffect, Lineage, Refusal};
use crate::physics::Physics;
use crate::vehicle::{DriverInput, EngineStall, VehicleEntry, Vehicles};

/// `InputFrame::buttons` bit: the Pulse ability (Conduit: EMP burst).
pub const BUTTON_PULSE: u32 = 1 << 13;
/// `InputFrame::buttons` bit: the Surge ability (Conduit: Magnetic dash).
pub const BUTTON_SURGE: u32 = 1 << 14;
/// `InputFrame::buttons` bit: the Super (Conduit: Storm Host).
pub const BUTTON_SUPER: u32 = 1 << 15;

/// One player's alien.
#[derive(Clone, Debug, PartialEq)]
pub struct Alien {
    /// Lineage id (`lineage.conduit`).
    pub lineage: String,
    /// The four chips' summed stats.
    pub totals: ChipTotals,
    /// Cooldowns, charges and the meter.
    pub state: AbilityState,
    /// Last tick's buttons, for presses.
    pub prev_buttons: u32,
}

impl Alien {
    /// A Conduit alien with no chips, the Phase 2 default until the account
    /// supplies its lineage and chips.
    pub fn conduit() -> Self {
        Self {
            lineage: "lineage.conduit".into(),
            totals: ChipTotals::default(),
            state: AbilityState::default(),
            prev_buttons: 0,
        }
    }

    /// Its lineage.
    pub fn lineage(&self) -> Option<&'static dyn Lineage> {
        abilities::lineage(&self.lineage)
    }
}

/// Every player's alien, by player index (the [`DriverInput`] number). A
/// player with no entry gets [`Alien::conduit`] on their first tick.
#[derive(Resource, Default, Debug, Clone)]
pub struct Aliens(pub BTreeMap<usize, Alien>);

/// Player `player`'s summed chip stats, only when their alien has chips
/// (FATE-53). The systems that apply Integrity, Sync and Overclock act only
/// on `Some`, so a chipless alien (every headless scene and golden) keeps
/// their exact arithmetic.
pub fn chips_of(aliens: Option<&Aliens>, player: usize) -> Option<ChipTotals> {
    let t = aliens?.0.get(&player)?.totals;
    (t != ChipTotals::default()).then_some(t)
}

/// Sync's aim-assist cone half-angle, rad (07a §12: stat × 0.02°). The one
/// hook aiming calls; nothing aims with assist yet (FATE-143).
pub fn sync_aim_cone_rad(t: &ChipTotals) -> f32 {
    abilities::chips().aim_cone_deg(t).to_radians()
}

/// What happened, for the tests and the HUD.
#[derive(Resource, Default, Debug, Clone, PartialEq)]
pub struct AbilityLog {
    /// Casts: (tick, player, slot).
    pub casts: Vec<(u64, usize, AbilitySlot)>,
    /// Refusals: (tick, player, slot, why).
    pub refusals: Vec<(u64, usize, AbilitySlot, Refusal)>,
    /// Storm Host strikes: (tick, hits).
    pub strikes: Vec<(u64, usize)>,
    /// Storm Host damage dealt.
    pub storm_damage: f32,
}

/// The power cell of `v`, as abilities see it: the drivetrain's charge, and
/// Limp mode below the limp threshold (FATE-97: 10% of capacity). `None`
/// for a vehicle with no cell.
pub fn cell_of(v: &VehicleEntry) -> Option<Cell> {
    let (def, dt) = v.drivetrain.as_ref()?;
    (def.battery.capacity_kwh > 0.0).then_some(Cell {
        charge_kwh: dt.charge_kwh,
        limp: def.power.limping(dt.charge_frac(def)),
    })
}

/// Writes a cast's spend back to the cell.
pub fn set_charge(v: &mut VehicleEntry, charge_kwh: f32) {
    if let Some((_, dt)) = v.drivetrain.as_mut() {
        dt.charge_kwh = charge_kwh.max(0.0);
    }
}

/// The ability bar's fills, 0 to 1, at `tick`: Pulse (the EMP's cooldown
/// run down), Surge (dash charges ready, plus the next one's progress) and
/// the Super meter. An ability the cell cannot pay for (Limp, or too little
/// charge) shows empty.
pub fn hud_charges(alien: &Alien, cell: Option<Cell>, tick: u64) -> (f32, f32, f32) {
    let Some(l) = alien.lineage() else {
        return (0.0, 0.0, 0.0);
    };
    let d = l.def();
    let s = &alien.state;
    let can = |kwh: f32| cell.is_some_and(|c| !c.limp && c.charge_kwh >= kwh);
    let pulse_cd = abilities::cooldown_ticks(
        d.emp.cooldown_s,
        alien.totals.get(fate_meta::ChipStat::Pulse),
    )
    .max(1);
    let pulse = if can(d.emp.energy_kwh) {
        1.0 - (s.pulse_ready.saturating_sub(tick) as f32 / pulse_cd as f32).min(1.0)
    } else {
        0.0
    };
    let surge_cd = abilities::cooldown_ticks(
        d.dash.cooldown_s,
        alien.totals.get(fate_meta::ChipStat::Surge),
    )
    .max(1);
    let ready = s.surge_charges(l, tick) as f32;
    let next = s
        .surge_back
        .iter()
        .filter(|t| **t > tick)
        .min()
        .map_or(0.0, |t| {
            1.0 - ((*t - tick) as f32 / surge_cd as f32).min(1.0)
        });
    let charges = d.dash.charges.max(1) as f32;
    let surge = if can(d.dash.energy_kwh) {
        ((ready + if ready < charges { next } else { 0.0 }) / charges).min(1.0)
    } else {
        0.0
    };
    let meter = (s.meter / d.storm_host.meter_max.max(1.0)).clamp(0.0, 1.0);
    (pulse, surge, meter)
}

fn pressed(now: u32, prev: u32, bit: u32) -> bool {
    now & bit != 0 && prev & bit == 0
}

/// Casts on presses, applies the dash and the EMP, and strikes for an
/// active Storm Host. Before the physics step, after the controls are read.
#[allow(clippy::too_many_arguments)] // Bevy system: one parameter per resource.
pub fn cast_abilities(
    mut commands: Commands,
    tick: Res<Tick>,
    inputs: Option<Res<CurrentInputs>>,
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    drivers: Query<(Entity, &DriverInput, &crate::vehicle::VehicleController)>,
    drones: Query<(Entity, &crate::ai::Drone)>,
    mut aliens: ResMut<Aliens>,
    mut log: ResMut<AbilityLog>,
    hollow_hits: Option<ResMut<crate::ai::HollowHits>>,
    vfx: Option<ResMut<Messages<VfxEvent>>>,
) {
    let Some(mut vehicles) = vehicles else { return };
    let now = tick.0 as u64;
    let mut hollow_hits = hollow_hits;
    let mut vfx = vfx;
    let mut fx =
        |kind: VfxKind, pos: Vec3, normal: Vec3, intensity: f32, attach: Option<Entity>| {
            if let Some(m) = vfx.as_mut() {
                m.write(VfxEvent {
                    kind,
                    pos,
                    normal,
                    intensity,
                    attach,
                    tick: tick.0,
                });
            }
        };
    // Drones in entity order, for strikes and bursts.
    let mut drone_list: Vec<(Entity, Vec3)> = drones.iter().map(|(e, d)| (e, d.pos)).collect();
    drone_list.sort_unstable_by_key(|(e, _)| *e);
    let drone_ids: Vec<(u64, Vec3)> = drone_list.iter().map(|(e, p)| (e.to_bits(), *p)).collect();
    let by_id = |id: u64| {
        drone_list
            .iter()
            .find(|(e, _)| e.to_bits() == id)
            .map(|x| x.0)
    };
    // Drivers in player order.
    let mut players: Vec<(usize, Entity, f32)> =
        drivers.iter().map(|(e, d, c)| (d.0, e, c.steer)).collect();
    players.sort_unstable_by_key(|x| (x.0, x.1));
    for (player, entity, steer) in players {
        let Some(vi) = vehicles.0.iter().position(|v| v.entity == entity) else {
            continue;
        };
        if !p.world.body_exists(vehicles.0[vi].assembly.root) {
            continue;
        }
        let alien = aliens.0.entry(player).or_insert_with(Alien::conduit);
        let Some(l) = alien.lineage() else { continue };
        let buttons = inputs
            .as_ref()
            .and_then(|i| i.0.get(player))
            .map_or(0, |f| f.buttons);
        let prev = std::mem::replace(&mut alien.prev_buttons, buttons);
        let root = p.world.body_state(vehicles.0[vi].assembly.root);
        let forward = root.rot * Vec3::NEG_Z;
        let right = root.rot * Vec3::X;
        let mut cell = cell_of(&vehicles.0[vi]).unwrap_or(Cell {
            charge_kwh: 0.0,
            limp: false,
        });
        let start_charge = cell.charge_kwh;
        let note = |log: &mut AbilityLog, slot: AbilitySlot, r: Result<(), Refusal>| match r {
            Ok(()) => {
                log.casts.push((now, player, slot));
                true
            }
            Err(why) => {
                log.refusals.push((now, player, slot, why));
                false
            }
        };

        if pressed(buttons, prev, BUTTON_PULSE) {
            let r = alien.state.cast_pulse(l, now, &alien.totals, &mut cell);
            if note(&mut log, AbilitySlot::Pulse, r) {
                let centre = root.pos
                    + Vec3::new(forward.x, 0.0, forward.z).normalize_or_zero()
                        * l.def().emp.throw_m;
                let others: Vec<(u64, Vec3)> = vehicles
                    .0
                    .iter()
                    .filter(|v| v.entity != entity && p.world.body_exists(v.assembly.root))
                    .map(|v| (v.entity.to_bits(), p.world.body_state(v.assembly.root).pos))
                    .collect();
                for (id, effect) in abilities::emp_burst(l, centre, &others, &drone_ids) {
                    match effect {
                        EmpEffect::EngineStall(t) => {
                            if let Some(v) = vehicles.0.iter().find(|v| v.entity.to_bits() == id) {
                                commands.entity(v.entity).insert(EngineStall {
                                    until_tick: (now + t) as u32,
                                });
                            }
                        }
                        EmpEffect::DroneDisabled(t) => {
                            if let (Some(e), Some(h)) = (by_id(id), hollow_hits.as_mut()) {
                                h.0.push(crate::ai::DroneHit {
                                    drone: e,
                                    damage: 0.0,
                                    by: Some(entity),
                                    disable_ticks: t as u32,
                                });
                            }
                        }
                    }
                }
                fx(VfxKind::EmpBurst, centre, Vec3::Y, 1.0, None);
            }
        }

        if pressed(buttons, prev, BUTTON_SURGE) {
            let r = alien.state.cast_surge(l, now, &alien.totals, &mut cell);
            if note(&mut log, AbilitySlot::Surge, r) {
                // Sideways toward the steering; straight ahead when centred.
                let dir = if steer.abs() > 0.1 {
                    right * steer.signum()
                } else {
                    forward
                };
                let mass = vehicles.0[vi].assembly.attached_mass().max(1.0);
                let dv = abilities::dash_impulse(l, mass, dir) / mass;
                for part in vehicles.0[vi]
                    .assembly
                    .parts
                    .iter()
                    .filter(|pt| pt.attached)
                {
                    if !p.world.body_exists(part.body) {
                        continue;
                    }
                    let mut s = p.world.body_state(part.body);
                    s.lin_vel += dv;
                    s.sleeping = false;
                    p.world.set_body_state(part.body, &s);
                }
                fx(
                    VfxKind::Dash,
                    root.pos,
                    dv.normalize_or_zero(),
                    1.0,
                    Some(entity),
                );
            }
        }

        if pressed(buttons, prev, BUTTON_SUPER) {
            let r = alien.state.cast_super(l, now, &mut cell);
            if note(&mut log, AbilitySlot::Super, r) {
                fx(VfxKind::StormHostAura, root.pos, Vec3::Y, 1.0, Some(entity));
            }
        }

        if alien.state.strike_due(l, now) {
            let hits = abilities::storm_host_strike(l, root.pos, &drone_ids);
            log.strikes.push((now, hits.len()));
            for h in &hits {
                let Some(e) = by_id(h.target) else { continue };
                log.storm_damage += h.damage;
                if let Some(hh) = hollow_hits.as_mut() {
                    hh.0.push(crate::ai::DroneHit {
                        drone: e,
                        damage: h.damage,
                        by: Some(entity),
                        disable_ticks: 0,
                    });
                }
                if let Some(&(_, at)) = drone_list.iter().find(|(x, _)| *x == e) {
                    fx(
                        VfxKind::StormStrike,
                        at,
                        Vec3::Y,
                        h.damage / l.def().storm_host.damage,
                        None,
                    );
                }
            }
        }
        // The aura ends with the Super.
        if alien.state.super_until.is_some_and(|t| t == now) {
            fx(VfxKind::Stop, root.pos, Vec3::Y, 0.0, Some(entity));
        }

        if cell.charge_kwh != start_charge {
            set_charge(&mut vehicles.0[vi], cell.charge_kwh);
        }
    }
}

/// Fills each player's Super meter with the damage their vehicle dealt this
/// tick: rounds on vehicles (`HitEvent`) and on drones (`TargetHit`).
pub fn charge_meters(
    vehicles: Option<Res<Vehicles>>,
    drivers: Query<&DriverInput>,
    mut aliens: ResMut<Aliens>,
    hits: Option<ResMut<Messages<crate::weapons::HitEvent>>>,
    target_hits: Option<ResMut<Messages<crate::weapons::TargetHit>>>,
    mut hit_cursor: Local<bevy_ecs::message::MessageCursor<crate::weapons::HitEvent>>,
    mut target_cursor: Local<bevy_ecs::message::MessageCursor<crate::weapons::TargetHit>>,
) {
    let Some(vehicles) = vehicles else { return };
    let mut dealt: BTreeMap<usize, f32> = BTreeMap::new();
    let player_of = |e: Entity| {
        vehicles
            .0
            .iter()
            .any(|v| v.entity == e)
            .then(|| drivers.get(e).ok().map(|d| d.0))
            .flatten()
    };
    if let Some(m) = hits.as_ref() {
        for h in hit_cursor.read(m) {
            if let Some(pl) = player_of(h.shooter) {
                *dealt.entry(pl).or_default() += h.damage;
            }
        }
    }
    if let Some(m) = target_hits.as_ref() {
        for h in target_cursor.read(m) {
            if let Some(pl) = player_of(h.shooter) {
                *dealt.entry(pl).or_default() += h.damage;
            }
        }
    }
    for (pl, dmg) in dealt {
        let alien = aliens.0.entry(pl).or_insert_with(Alien::conduit);
        if let Some(l) = alien.lineage() {
            let points = dmg * l.def().storm_host.meter_per_damage;
            let totals = alien.totals;
            alien.state.charge(l, points, &totals);
        }
    }
}

/// The abilities' set: casting before the physics step, the meter after the
/// weapons.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct AbilityStep;

/// The ability resources, without scheduling the systems (the bench runs
/// [`cast_abilities`] and [`charge_meters`] in its own schedule to time them).
pub fn init_resources(app: &mut App) {
    app.world.init_resource::<Aliens>();
    app.world.init_resource::<AbilityLog>();
    fate_core::vfx::install(app);
}

/// Adds the ability systems. Call after [`crate::vehicle::install`] (and
/// after [`crate::ai::install`] and [`crate::weapons::install`] when the
/// scene has drones or weapons).
pub fn install(app: &mut App) {
    init_resources(app);
    app.fixed.add_systems(
        (
            cast_abilities.in_set(crate::physics::PreStep::Override),
            charge_meters
                .in_set(crate::physics::PostStep::Weapons)
                .after(crate::weapons::WeaponsStep),
        )
            .in_set(AbilityStep)
            .in_set(fate_core::FixedUpdate),
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_bar_shows_cooldowns_charges_the_meter_and_limp() {
        let mut a = Alien::conduit();
        let cell = Cell {
            charge_kwh: 10.0,
            limp: false,
        };
        let full = Some(cell);
        assert_eq!(hud_charges(&a, full, 0), (1.0, 1.0, 0.0));
        let l = a.lineage().unwrap();
        let mut c = cell;
        a.state.cast_pulse(l, 0, &a.totals.clone(), &mut c).unwrap();
        a.state.cast_surge(l, 0, &a.totals.clone(), &mut c).unwrap();
        let (p, s, _) = hud_charges(&a, full, 0);
        assert_eq!(p, 0.0);
        assert!((s - 0.5).abs() < 1e-6, "{s}");
        let half = abilities::ticks(l.def().emp.cooldown_s) / 2;
        assert!((hud_charges(&a, full, half).0 - 0.5).abs() < 0.01);
        a.state.meter = l.def().storm_host.meter_max / 4.0;
        assert!((hud_charges(&a, full, 0).2 - 0.25).abs() < 1e-6);
        let limp = Some(Cell {
            charge_kwh: 0.0,
            limp: true,
        });
        let (p, s, m) = hud_charges(&Alien::conduit(), limp, 0);
        assert_eq!((p, s), (0.0, 0.0));
        assert_eq!(m, 0.0);
    }

    #[test]
    fn a_press_casts_once_and_holding_does_not_repeat() {
        assert!(pressed(BUTTON_PULSE, 0, BUTTON_PULSE));
        assert!(!pressed(BUTTON_PULSE, BUTTON_PULSE, BUTTON_PULSE));
        assert!(!pressed(0, BUTTON_PULSE, BUTTON_PULSE));
        // The bits do not overlap the other buttons.
        for b in [BUTTON_PULSE, BUTTON_SURGE, BUTTON_SUPER] {
            assert_eq!(b & crate::weapons::BUTTON_WEAPON_NEXT, 0);
            assert_eq!(b & crate::weapons::BUTTON_FIRE, 0);
        }
    }
}
