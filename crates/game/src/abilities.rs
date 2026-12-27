//! Alien lineages and their abilities (FATE-51, spec 07a §12).
//!
//! The alien has abilities, never weapons; weapons belong to vehicle mounts.
//! A lineage's numbers are `data/lineages/<id>.ron`; the core chips' stat
//! effects are `fate_meta::chips` (`data/core_chips.ron`). This module is
//! the pure rules: the lineage registry, each ability's state and
//! cooldowns, and the effect of a cast (Storm Host's hits and chains, the
//! EMP's stalls, the dash impulse). The systems that apply them to the
//! world come with part 2, once the Hollow drones (FATE-50) exist.
//!
//! Everything counts fixed ticks at [`fate_core::TICK_HZ`], so it is
//! deterministic and replays.

use std::sync::OnceLock;

use fate_meta::ChipStat;
use fate_meta::chips::{ChipTotals, CoreChipFile};
use glam::Vec3;
use serde::{Deserialize, Serialize};

/// Every lineage file, compiled in: (repo path, text).
pub const LINEAGE_FILES: &[(&str, &str)] = &[
    (
        "data/lineages/conduit.ron",
        include_str!("../../../data/lineages/conduit.ron"),
    ),
    (
        "data/lineages/drift.ron",
        include_str!("../../../data/lineages/drift.ron"),
    ),
    (
        "data/lineages/forge.ron",
        include_str!("../../../data/lineages/forge.ron"),
    ),
];

/// `data/core_chips.ron`, compiled in.
pub const CORE_CHIPS: &str = include_str!("../../../data/core_chips.ron");

/// Storm Host, the Super.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StormHostDef {
    /// How long it lasts, s.
    pub duration_s: f32,
    /// Seconds between strikes.
    pub interval_s: f32,
    /// Enemies struck per strike.
    pub max_targets: u8,
    /// Strike radius, m.
    pub radius_m: f32,
    /// Damage per strike.
    pub damage: f32,
    /// Chain radius from a struck enemy, m.
    pub chain_radius_m: f32,
    /// A chain's share of the strike's damage.
    pub chain_frac: f32,
    /// A full Super meter.
    pub meter_max: f32,
    /// Meter per hit point of damage dealt.
    pub meter_per_damage: f32,
    /// Meter per second of objective time.
    pub meter_per_objective_s: f32,
    /// Meter per second of drifting with the Drift Charger perk.
    pub meter_per_drift_s: f32,
    /// Power-cell energy per cast, kWh.
    pub energy_kwh: f32,
}

/// EMP burst, the Pulse.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EmpDef {
    /// Throw distance, m.
    pub throw_m: f32,
    /// Burst radius, m.
    pub radius_m: f32,
    /// Engines in range make no power for this long, s.
    pub engine_stall_s: f32,
    /// Drones in range are disabled for this long, s.
    pub drone_disable_s: f32,
    /// Base cooldown, s.
    pub cooldown_s: f32,
    /// Power-cell energy per cast, kWh.
    pub energy_kwh: f32,
}

/// Magnetic dash, the Surge.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DashDef {
    /// Lateral velocity change at the centre of mass, m/s.
    pub delta_v_mps: f32,
    /// Charges.
    pub charges: u8,
    /// Base cooldown per charge, s.
    pub cooldown_s: f32,
    /// Power-cell energy per dash, kWh.
    pub energy_kwh: f32,
}

/// One `data/lineages/<id>.ron`.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LineageFile {
    /// File version (1).
    pub version: u32,
    /// `lineage.<name>`.
    pub id: String,
    /// Shown name.
    pub name: String,
    /// Can be chosen now (only Conduit in Phase 2).
    pub selectable: bool,
    /// The Super.
    pub storm_host: StormHostDef,
    /// The Pulse.
    pub emp: EmpDef,
    /// The Surge.
    pub dash: DashDef,
    /// Two Trait slots, reserved for Phase 5.
    pub traits: Vec<Option<String>>,
}

impl LineageFile {
    /// Parses and checks a lineage file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let f: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if f.version != 1 {
            return Err(format!("{}: version {}", f.id, f.version));
        }
        let s = &f.storm_host;
        if s.interval_s <= 0.0
            || s.duration_s < s.interval_s
            || s.max_targets == 0
            || s.meter_max <= 0.0
        {
            return Err(format!("{}: storm_host timing", f.id));
        }
        if f.traits.len() != 2 {
            return Err(format!("{}: two Trait slots", f.id));
        }
        if f.dash.charges == 0 {
            return Err(format!("{}: dash needs a charge", f.id));
        }
        Ok(f)
    }
}

/// An ability slot. The Trait slots are reserved for Phase 5.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum AbilitySlot {
    /// The Super.
    Super,
    /// The Pulse ability.
    Pulse,
    /// The Surge ability.
    Surge,
    /// Trait 1 (Phase 5).
    Trait1,
    /// Trait 2 (Phase 5).
    Trait2,
}

/// A lineage: its data and its ability slots.
pub trait Lineage: Send + Sync {
    /// The data.
    fn def(&self) -> &LineageFile;
    /// The slots it fills.
    fn slots(&self) -> &[AbilitySlot] {
        &[AbilitySlot::Super, AbilitySlot::Pulse, AbilitySlot::Surge]
    }
}

/// Conduit: lightning. Storm Host, EMP burst, Magnetic dash.
pub struct Conduit(LineageFile);

impl Lineage for Conduit {
    fn def(&self) -> &LineageFile {
        &self.0
    }
}

/// A Phase 5 lineage, present so its id resolves, not selectable.
pub struct Stub(LineageFile);

impl Lineage for Stub {
    fn def(&self) -> &LineageFile {
        &self.0
    }
    fn slots(&self) -> &[AbilitySlot] {
        &[]
    }
}

/// Every lineage, by id.
pub fn registry() -> &'static [Box<dyn Lineage>] {
    static LIB: OnceLock<Vec<Box<dyn Lineage>>> = OnceLock::new();
    LIB.get_or_init(|| {
        LINEAGE_FILES
            .iter()
            .map(|(p, t)| {
                let f = LineageFile::parse(t).unwrap_or_else(|e| panic!("{p}: {e}"));
                if f.id == "lineage.conduit" {
                    Box::new(Conduit(f)) as Box<dyn Lineage>
                } else {
                    Box::new(Stub(f)) as Box<dyn Lineage>
                }
            })
            .collect()
    })
}

/// A lineage by id.
pub fn lineage(id: &str) -> Option<&'static dyn Lineage> {
    registry()
        .iter()
        .find(|l| l.def().id == id)
        .map(|b| b.as_ref())
}

/// The compiled-in core chip rules.
pub fn chips() -> &'static CoreChipFile {
    static C: OnceLock<CoreChipFile> = OnceLock::new();
    C.get_or_init(|| CoreChipFile::parse(CORE_CHIPS).expect("data/core_chips.ron"))
}

/// Seconds to fixed ticks, rounded.
pub fn ticks(s: f32) -> u64 {
    (s * fate_core::TICK_HZ as f32).round().max(0.0) as u64
}

/// The power cell, as abilities see it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Cell {
    /// Charge left, kWh.
    pub charge_kwh: f32,
    /// Limp mode: abilities are disabled.
    pub limp: bool,
}

/// Why a cast was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Still cooling down (or no dash charge).
    Cooldown,
    /// The Super meter is not full.
    MeterNotFull,
    /// The Super is already active.
    Active,
    /// The cell is in Limp mode.
    Limp,
    /// The cell has too little charge.
    NoCharge,
    /// The lineage has no such ability.
    NoAbility,
}

/// One player's ability state, carried with the alien (not the vehicle).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct AbilityState {
    /// The Super meter.
    pub meter: f32,
    /// Storm Host is active until this tick.
    pub super_until: Option<u64>,
    /// The next Storm Host strike.
    pub next_strike: u64,
    /// The EMP is ready from this tick.
    pub pulse_ready: u64,
    /// When each spent dash charge comes back.
    pub surge_back: Vec<u64>,
}

/// The cooldown of an ability in ticks: `base x (1 - 0.5 x stat / 100)`.
pub fn cooldown_ticks(base_s: f32, stat_points: u8) -> u64 {
    ticks(base_s * chips().cooldown_mult(stat_points))
}

fn spend(cell: &mut Cell, kwh: f32) -> Result<(), Refusal> {
    if cell.limp {
        return Err(Refusal::Limp);
    }
    if cell.charge_kwh < kwh {
        return Err(Refusal::NoCharge);
    }
    cell.charge_kwh -= kwh;
    Ok(())
}

impl AbilityState {
    /// Adds Super meter, scaled by Resonance, up to full.
    pub fn charge(&mut self, l: &dyn Lineage, points: f32, totals: &ChipTotals) {
        let max = l.def().storm_host.meter_max;
        self.meter = (self.meter + points * chips().super_rate(totals)).min(max);
    }

    /// Dash charges ready at `tick`.
    pub fn surge_charges(&self, l: &dyn Lineage, tick: u64) -> u8 {
        let spent = self.surge_back.iter().filter(|t| **t > tick).count() as u8;
        l.def().dash.charges.saturating_sub(spent)
    }

    /// Casts the Super: needs a full meter and the energy.
    pub fn cast_super(
        &mut self,
        l: &dyn Lineage,
        tick: u64,
        cell: &mut Cell,
    ) -> Result<(), Refusal> {
        if !l.slots().contains(&AbilitySlot::Super) {
            return Err(Refusal::NoAbility);
        }
        let d = &l.def().storm_host;
        if self.super_until.is_some_and(|t| t > tick) {
            return Err(Refusal::Active);
        }
        if self.meter < d.meter_max {
            return Err(Refusal::MeterNotFull);
        }
        spend(cell, d.energy_kwh)?;
        self.meter = 0.0;
        self.super_until = Some(tick + ticks(d.duration_s));
        self.next_strike = tick;
        Ok(())
    }

    /// Whether Storm Host strikes on this tick (then schedules the next).
    pub fn strike_due(&mut self, l: &dyn Lineage, tick: u64) -> bool {
        match self.super_until {
            Some(until) if tick < until && tick >= self.next_strike => {
                self.next_strike = tick + ticks(l.def().storm_host.interval_s);
                true
            }
            _ => false,
        }
    }

    /// Casts the EMP, starting its cooldown (cut by the Pulse stat).
    pub fn cast_pulse(
        &mut self,
        l: &dyn Lineage,
        tick: u64,
        totals: &ChipTotals,
        cell: &mut Cell,
    ) -> Result<(), Refusal> {
        if !l.slots().contains(&AbilitySlot::Pulse) {
            return Err(Refusal::NoAbility);
        }
        if tick < self.pulse_ready {
            return Err(Refusal::Cooldown);
        }
        let d = &l.def().emp;
        spend(cell, d.energy_kwh)?;
        self.pulse_ready = tick + cooldown_ticks(d.cooldown_s, totals.get(ChipStat::Pulse));
        Ok(())
    }

    /// Dashes, spending a charge that returns after the cooldown (cut by the
    /// Surge stat).
    pub fn cast_surge(
        &mut self,
        l: &dyn Lineage,
        tick: u64,
        totals: &ChipTotals,
        cell: &mut Cell,
    ) -> Result<(), Refusal> {
        if !l.slots().contains(&AbilitySlot::Surge) {
            return Err(Refusal::NoAbility);
        }
        if self.surge_charges(l, tick) == 0 {
            return Err(Refusal::Cooldown);
        }
        let d = &l.def().dash;
        spend(cell, d.energy_kwh)?;
        self.surge_back.retain(|t| *t > tick);
        // Charges recharge one after another.
        let start = self
            .surge_back
            .iter()
            .copied()
            .max()
            .unwrap_or(tick)
            .max(tick);
        self.surge_back
            .push(start + cooldown_ticks(d.cooldown_s, totals.get(ChipStat::Surge)));
        Ok(())
    }
}

/// One Storm Host hit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// The enemy struck.
    pub target: u64,
    /// Damage.
    pub damage: f32,
    /// The enemy this hit chained from, for a chain.
    pub chained_from: Option<u64>,
}

/// One Storm Host strike: the nearest `max_targets` enemies within
/// `radius_m` of the caster each take `damage`, and each strike chains once
/// to the nearest other enemy within `chain_radius_m` of it for
/// `chain_frac` of the damage. No enemy is hit twice in one strike. Ties
/// break by id, so the result is deterministic.
pub fn storm_host_strike(l: &dyn Lineage, caster: Vec3, enemies: &[(u64, Vec3)]) -> Vec<Hit> {
    let d = &l.def().storm_host;
    let mut near: Vec<(f32, u64, Vec3)> = enemies
        .iter()
        .map(|&(id, p)| (p.distance_squared(caster), id, p))
        .filter(|x| x.0 <= d.radius_m * d.radius_m)
        .collect();
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    near.truncate(d.max_targets as usize);
    let mut hit: Vec<u64> = near.iter().map(|x| x.1).collect();
    let mut out: Vec<Hit> = near
        .iter()
        .map(|x| Hit {
            target: x.1,
            damage: d.damage,
            chained_from: None,
        })
        .collect();
    for &(_, from, p) in &near {
        let mut cands: Vec<(f32, u64)> = enemies
            .iter()
            .filter(|(id, _)| !hit.contains(id))
            .map(|&(id, q)| (q.distance_squared(p), id))
            .filter(|x| x.0 <= d.chain_radius_m * d.chain_radius_m)
            .collect();
        cands.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
        if let Some(&(_, to)) = cands.first() {
            hit.push(to);
            out.push(Hit {
                target: to,
                damage: d.damage * d.chain_frac,
                chained_from: Some(from),
            });
        }
    }
    out
}

/// What an EMP does to one thing in range.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EmpEffect {
    /// A vehicle's engine makes no power for this many ticks.
    EngineStall(u64),
    /// A drone is disabled for this many ticks.
    DroneDisabled(u64),
}

/// What an EMP bursting at `centre` does to the vehicles and drones there.
pub fn emp_burst(
    l: &dyn Lineage,
    centre: Vec3,
    vehicles: &[(u64, Vec3)],
    drones: &[(u64, Vec3)],
) -> Vec<(u64, EmpEffect)> {
    let d = &l.def().emp;
    let r2 = d.radius_m * d.radius_m;
    let mut out: Vec<(u64, EmpEffect)> = vehicles
        .iter()
        .filter(|(_, p)| p.distance_squared(centre) <= r2)
        .map(|(id, _)| (*id, EmpEffect::EngineStall(ticks(d.engine_stall_s))))
        .collect();
    out.extend(
        drones
            .iter()
            .filter(|(_, p)| p.distance_squared(centre) <= r2)
            .map(|(id, _)| (*id, EmpEffect::DroneDisabled(ticks(d.drone_disable_s)))),
    );
    out
}

/// The dash impulse, N·s, at the centre of mass: `mass x delta_v` along the
/// lateral direction (flattened, unit length).
pub fn dash_impulse(l: &dyn Lineage, mass_kg: f32, lateral: Vec3) -> Vec3 {
    let dir = Vec3::new(lateral.x, 0.0, lateral.z).normalize_or_zero();
    dir * mass_kg * l.def().dash.delta_v_mps
}

/// Damage after the Integrity resistance.
pub fn resisted(damage: f32, totals: &ChipTotals) -> f32 {
    damage * (1.0 - chips().resistance(totals))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn conduit() -> &'static dyn Lineage {
        lineage("lineage.conduit").expect("conduit")
    }

    fn totals(stats: &[(ChipStat, u8)]) -> ChipTotals {
        chips().sum([stats])
    }

    fn cell() -> Cell {
        Cell {
            charge_kwh: 20.0,
            limp: false,
        }
    }

    #[test]
    fn every_lineage_file_is_listed_and_parses() {
        let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/../../data/lineages");
        let mut on_disk: Vec<String> = std::fs::read_dir(dir)
            .expect("data/lineages")
            .flatten()
            .map(|e| format!("data/lineages/{}", e.file_name().to_string_lossy()))
            .collect();
        on_disk.sort();
        let listed: Vec<String> = LINEAGE_FILES.iter().map(|(p, _)| p.to_string()).collect();
        assert_eq!(on_disk, listed);
        assert_eq!(registry().len(), 3);
        assert!(
            registry().iter().filter(|l| l.def().selectable).count() == 1,
            "only Conduit is selectable"
        );
        assert!(lineage("lineage.forge").expect("forge").slots().is_empty());
    }

    #[test]
    fn cooldowns_follow_07a() {
        // base x (1 - 0.5 x stat / 100): EMP 30 s, dash 12 s.
        assert_eq!(cooldown_ticks(30.0, 0), 1800);
        assert_eq!(cooldown_ticks(30.0, 50), 1350);
        assert_eq!(cooldown_ticks(30.0, 100), 900);
        assert_eq!(
            cooldown_ticks(30.0, 255),
            900,
            "points beyond the cap do nothing"
        );
        let l = conduit();
        let mut s = AbilityState::default();
        let t = totals(&[(ChipStat::Pulse, 100)]);
        let mut c = cell();
        s.cast_pulse(l, 100, &t, &mut c).expect("first EMP");
        assert_eq!(s.pulse_ready, 1000);
        assert_eq!(s.cast_pulse(l, 999, &t, &mut c), Err(Refusal::Cooldown));
        s.cast_pulse(l, 1000, &t, &mut c).expect("ready again");
        assert!((c.charge_kwh - 19.0).abs() < 1e-5, "two EMPs cost 1 kWh");
    }

    #[test]
    fn each_stat_caps_at_100_across_the_four_chips() {
        let t = chips().sum([
            &[(ChipStat::Surge, 40u8)][..],
            &[(ChipStat::Surge, 40)][..],
            &[(ChipStat::Surge, 40)][..],
            &[(ChipStat::Integrity, 68)][..],
        ]);
        assert_eq!(t.get(ChipStat::Surge), 100);
        assert_eq!(t.get(ChipStat::Integrity), 68);
        assert!(
            (resisted(100.0, &t) - 83.0).abs() < 1e-4,
            "68 Integrity resists 17 %"
        );
    }

    #[test]
    fn two_dash_charges_recharge_in_turn() {
        let l = conduit();
        let mut s = AbilityState::default();
        let t = ChipTotals::default();
        let mut c = cell();
        s.cast_surge(l, 0, &t, &mut c).expect("charge 1");
        s.cast_surge(l, 1, &t, &mut c).expect("charge 2");
        assert_eq!(s.cast_surge(l, 2, &t, &mut c), Err(Refusal::Cooldown));
        assert_eq!(
            s.surge_charges(l, 720),
            1,
            "the first charge is back after 12 s"
        );
        assert_eq!(s.surge_charges(l, 1440), 2, "the second follows it");
    }

    #[test]
    fn storm_host_never_hits_one_enemy_twice_in_a_strike() {
        let l = conduit();
        // A tight group: every chain has several candidates.
        let enemies: Vec<(u64, Vec3)> = (0..8)
            .map(|i| (i, Vec3::new(5.0 + i as f32 * 0.5, 0.0, (i % 3) as f32)))
            .collect();
        let hits = storm_host_strike(l, Vec3::ZERO, &enemies);
        let mut seen = std::collections::BTreeSet::new();
        for h in &hits {
            assert!(seen.insert(h.target), "{} hit twice", h.target);
        }
        assert_eq!(hits.iter().filter(|h| h.chained_from.is_none()).count(), 4);
        assert_eq!(hits.iter().filter(|h| h.chained_from.is_some()).count(), 4);
        assert!(
            hits.iter()
                .all(|h| h.damage == if h.chained_from.is_some() { 17.5 } else { 35.0 })
        );
        // Out of range, nothing.
        assert!(storm_host_strike(l, Vec3::new(100.0, 0.0, 0.0), &enemies).is_empty());
    }

    #[test]
    fn storm_host_kills_four_grouped_skitters() {
        // 07a §11: Skitters have 60 HP. Four within 10 m of each other take
        // a strike each every 0.5 s.
        let l = conduit();
        let mut hp = [60.0f32; 4];
        let pos = [
            Vec3::new(10.0, 0.0, 0.0),
            Vec3::new(12.0, 0.0, 3.0),
            Vec3::new(14.0, 0.0, -2.0),
            Vec3::new(11.0, 0.0, 6.0),
        ];
        let mut s = AbilityState {
            meter: 1000.0,
            ..Default::default()
        };
        let mut c = cell();
        s.cast_super(l, 0, &mut c).expect("super");
        let mut killed_at = None;
        for tick in 0..ticks(10.0) {
            if s.strike_due(l, tick) {
                let alive: Vec<(u64, Vec3)> = (0..4)
                    .filter(|i| hp[*i] > 0.0)
                    .map(|i| (i as u64, pos[i]))
                    .collect();
                for h in storm_host_strike(l, Vec3::ZERO, &alive) {
                    hp[h.target as usize] -= h.damage;
                }
            }
            if killed_at.is_none() && hp.iter().all(|h| *h <= 0.0) {
                killed_at = Some(tick);
            }
        }
        assert_eq!(killed_at, Some(30), "two strikes 0.5 s apart kill all four");
    }

    #[test]
    fn emp_stalls_engines_for_exactly_150_ticks() {
        let l = conduit();
        let fx = emp_burst(
            l,
            Vec3::ZERO,
            &[
                (1, Vec3::new(11.0, 0.0, 0.0)),
                (2, Vec3::new(13.0, 0.0, 0.0)),
            ],
            &[(9, Vec3::new(0.0, 0.0, 5.0))],
        );
        assert_eq!(
            fx,
            vec![
                (1, EmpEffect::EngineStall(150)),
                (9, EmpEffect::DroneDisabled(180))
            ]
        );
    }

    #[test]
    fn limp_mode_and_an_empty_cell_disable_abilities() {
        let l = conduit();
        let mut s = AbilityState {
            meter: 1000.0,
            ..Default::default()
        };
        let t = ChipTotals::default();
        assert_eq!(
            s.cast_super(
                l,
                0,
                &mut Cell {
                    charge_kwh: 20.0,
                    limp: true
                }
            ),
            Err(Refusal::Limp)
        );
        assert_eq!(
            s.cast_super(
                l,
                0,
                &mut Cell {
                    charge_kwh: 1.0,
                    limp: false
                }
            ),
            Err(Refusal::NoCharge)
        );
        assert_eq!(
            s.cast_pulse(
                l,
                0,
                &t,
                &mut Cell {
                    charge_kwh: 20.0,
                    limp: true
                }
            ),
            Err(Refusal::Limp)
        );
        let mut s2 = AbilityState::default();
        assert_eq!(s2.cast_super(l, 0, &mut cell()), Err(Refusal::MeterNotFull));
    }

    #[test]
    fn resonance_speeds_the_super_meter() {
        let l = conduit();
        let mut a = AbilityState::default();
        let mut b = AbilityState::default();
        a.charge(l, 100.0, &ChipTotals::default());
        b.charge(l, 100.0, &totals(&[(ChipStat::Resonance, 50)]));
        assert_eq!(a.meter, 100.0);
        assert_eq!(b.meter, 150.0);
        b.charge(l, 10_000.0, &ChipTotals::default());
        assert_eq!(b.meter, 1000.0, "the meter stops at full");
    }

    #[test]
    fn the_dash_is_mass_times_delta_v_sideways() {
        let i = dash_impulse(conduit(), 1800.0, Vec3::new(3.0, 5.0, 4.0));
        assert!((i.length() - 1800.0 * 9.0).abs() < 1e-2);
        assert_eq!(i.y, 0.0);
    }
}
