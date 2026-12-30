//! Light weapons (FATE-49, spec 07a §10): machine guns on vehicle weapon
//! mounts, their projectiles, and the hits they land on parts.
//!
//! - **Mounts.** A weapon part fitted at a vehicle's `ANCHOR_mount_*`
//!   ([`fate_sim::vehicle::WeaponMountDef`]) is a mount. Its turret yaws and
//!   pitches towards the aim at the mount size's turn speed, within its pitch
//!   limits (`data/weapons/mg.ron`).
//! - **Archetypes and perks.** A weapon part names an archetype, which fixes
//!   its base stats, and its rolled perks (`data/perks/weapons.ron`) shift
//!   them: [`resolve`] applies every perk's adds, then its multipliers.
//! - **Firing.** While fire is held, the active mount fires at its rate until
//!   the magazine empties (then reloads) or the heat passes its capacity
//!   (then locks for the overheat time).
//! - **Projectiles.** Each round is one ray segment a tick, `p += v Δt`, with
//!   gravity. It is tested against the static world by a raycast and against
//!   each other vehicle's part hit boxes (oriented boxes, never physics
//!   bodies); the first part it reaches takes the hit.
//! - **Hits.** The part takes `damage × falloff × (1 − mitigation)`, less the
//!   target's resistance, as a [`HitEvent`] the damage system applies
//!   (`crate::damage`). An attached armour panel is the first box a round
//!   meets, so it shields the frame, engine and cell behind it until it
//!   breaks off.

use std::collections::BTreeMap;

use bevy_ecs::message::{Message, MessageReader, MessageWriter, Messages};
use bevy_ecs::prelude::*;
use fate_core::audio::{AudioEvent, AudioEventKind};
use fate_core::presentation::Present;
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{App, CurrentInputs, Quat, Tick, Vec3};
use fate_sim::Shape;
use fate_sim::vehicle::{ArmourKind, MeshRef, MountSize, Obb, PartKind, PartLibrary, PrimShape};
use fate_sim::{CollisionGroups, Isometry, PhysicsWorld, QueryFilter, groups};
use serde::Deserialize;

use crate::damage::VehicleWrecked;
use crate::physics::Physics;
use crate::vehicle::{DriverInput, PartHealth, VehicleEntry, Vehicles};

/// `data/weapons/mg.ron`, embedded.
pub const MG: (&str, &str) = (
    "data/weapons/mg.ron",
    include_str!("../../../data/weapons/mg.ron"),
);
/// `data/perks/weapons.ron`, embedded.
pub const PERKS: (&str, &str) = (
    "data/perks/weapons.ron",
    include_str!("../../../data/perks/weapons.ron"),
);

/// Fire the active weapon (held).
pub const BUTTON_FIRE: u32 = 1 << 11;
/// Switch to the next fitted weapon (press).
pub const BUTTON_WEAPON_NEXT: u32 = 1 << 12;

/// A mount size's turret limits.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MountLimits {
    /// Turret yaw (and pitch) speed, degrees per second.
    pub yaw_deg_s: f32,
    /// Lowest pitch, degrees (negative is down).
    pub pitch_min_deg: f32,
    /// Highest pitch, degrees.
    pub pitch_max_deg: f32,
}

/// What every machine gun shares.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SharedStats {
    /// Muzzle speed, m/s.
    pub muzzle_mps: f32,
    /// Gravity on a round, g.
    pub gravity_g: f32,
    /// Rounds in a magazine.
    pub magazine: u32,
    /// Reload time, s.
    pub reload_s: f32,
    /// Heat added per shot.
    pub heat_per_shot: f32,
    /// Heat capacity: passing it overheats the gun.
    pub heat_capacity: f32,
    /// Heat shed per second.
    pub heat_dissipation_per_s: f32,
    /// How long the gun must go without firing before it starts to cool,
    /// s, so feathering the trigger does not shed heat at once.
    pub cool_delay_s: f32,
    /// How long an overheat locks the gun, s.
    pub overheat_lock_s: f32,
    /// Distance where damage starts to fall off, m.
    pub falloff_start_m: f32,
    /// Distance where it reaches `falloff_min`, m.
    pub falloff_end_m: f32,
    /// Share of full damage at and beyond `falloff_end_m`.
    pub falloff_min: f32,
    /// A round is dropped after flying this far, m.
    pub max_range_m: f32,
    /// One tracer drawn for this many rounds.
    pub tracer_every: u32,
    /// Stability out of 100 before perks.
    pub stability: f32,
    /// Range out of 100 before perks.
    pub range: f32,
    /// Spread cone half-angle at stability 0, degrees.
    pub spread_max_deg: f32,
    /// Spread cone half-angle at stability 100, degrees.
    pub spread_min_deg: f32,
}

/// How a weapon's rounds travel and converge (FATE-143).
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub enum ProjectileModel {
    /// Instant ray from the muzzle resolved on the tick it fires.
    Hitscan,
    /// Fast, straight round with zero gravity.
    Ray {
        /// Muzzle speed, m/s.
        speed: f32,
    },
    /// Ballistic round with gravity, optional drag, and optional rocket thrust.
    Ballistic {
        /// Launch speed, m/s.
        speed: f32,
        /// Gravity multiplier (`1.0` = 9.81 m/s²).
        gravity_scale: f32,
        /// Linear drag coefficient, 1/s (0 = none).
        #[serde(default)]
        drag: f32,
        /// Forward thrust acceleration while `age < burn_s`, m/s² (0 = none).
        #[serde(default)]
        thrust: f32,
        /// Rocket burn duration, s (0 = none).
        #[serde(default)]
        burn_s: f32,
    },
}

impl Default for ProjectileModel {
    fn default() -> Self {
        Self::Ballistic {
            speed: 900.0,
            gravity_scale: 1.0,
            drag: 0.0,
            thrust: 0.0,
            burn_s: 0.0,
        }
    }
}

impl ProjectileModel {
    /// Launch speed, m/s (`f32::INFINITY` for hitscan).
    pub fn speed(&self) -> f32 {
        match *self {
            Self::Hitscan => f32::INFINITY,
            Self::Ray { speed } | Self::Ballistic { speed, .. } => speed,
        }
    }
}

/// An archetype's base stats.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Archetype {
    /// Display name.
    pub name: String,
    /// Rounds per minute.
    pub rpm: f32,
    /// Damage per round.
    pub damage: f32,
    /// Reticle id in `data/reticles.ron` (FATE-143).
    #[serde(default)]
    pub reticle: String,
    /// Projectile flight model (FATE-143).
    #[serde(default)]
    pub projectile: ProjectileModel,
}

/// `data/weapons/mg.ron`.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct WeaponsDef {
    /// Format version (1).
    pub version: u32,
    /// Turret limits by mount size.
    pub mounts: BTreeMap<MountSize, MountLimits>,
    /// Stats every machine gun shares.
    pub shared: SharedStats,
    /// Archetypes by id (`mg.heavy`).
    pub archetypes: BTreeMap<String, Archetype>,
    /// The share of a hit's damage each armour stops.
    pub armour: BTreeMap<ArmourKind, f32>,
    /// Conditional perk effects by perk id (`data/perks/weapons.ron`).
    #[serde(default)]
    pub perk_hooks: BTreeMap<String, PerkHook>,
}

/// A stat a perk changes, named in `data/perks/weapons.ron` as
/// `fire_rate`, `damage`, `stability`, `range`, `magazine` or `reload_time`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WeaponStat {
    /// Rounds per minute.
    FireRate,
    /// Damage per round.
    Damage,
    /// Stability (spread).
    Stability,
    /// Range (falloff distances).
    Range,
    /// Magazine size.
    Magazine,
    /// Reload time.
    ReloadTime,
}

impl WeaponStat {
    /// The stat named `s` in the perk file.
    pub fn parse(s: &str) -> Option<Self> {
        Some(match s {
            "fire_rate" => Self::FireRate,
            "damage" => Self::Damage,
            "stability" => Self::Stability,
            "range" => Self::Range,
            "magazine" => Self::Magazine,
            "reload_time" => Self::ReloadTime,
            _ => return None,
        })
    }
}

/// How a modifier applies (the loot perk format, FATE-44).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Deserialize)]
pub enum ModOp {
    /// Added to the base.
    Add,
    /// Multiplies the result, after every add.
    Mul,
}

/// One stat change.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct StatMod {
    /// The stat (see [`WeaponStat::parse`]).
    pub stat: String,
    /// Add or Mul.
    pub op: ModOp,
    /// The amount.
    pub value: f32,
}

/// A perk that acts only when its condition holds. The parameters live in
/// `data/weapons/mg.ron` (`perk_hooks`), keyed by perk id.
#[derive(Clone, Copy, Debug, PartialEq, Deserialize)]
pub enum PerkHook {
    /// More damage while the shooter's vehicle is faster than `kmh`.
    SpeedAbove {
        /// Speed, km/h.
        kmh: f32,
        /// Damage multiplier.
        damage_mul: f32,
    },
    /// A kill refills this share of the magazine.
    KillRefill {
        /// Share of a full magazine.
        magazine_frac: f32,
    },
    /// Damage resistance for the vehicle carrying the weapon while another
    /// vehicle of its team is within `radius_m`.
    NearAlly {
        /// Distance, m.
        radius_m: f32,
        /// Share of incoming damage stopped.
        resistance: f32,
    },
}

/// One perk, in the loot perk format (FATE-44: `fate_meta::loot::PerkDef`).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerkDef {
    /// The perk id (`perk.weapon.overpressure_rounds`).
    pub id: String,
    /// Display name.
    pub name: String,
    /// Weight within its column, for loot rolls.
    pub weight: u32,
    /// Stat changes that always apply.
    #[serde(default)]
    pub mods: Vec<StatMod>,
    /// Tags; a perk with a hook in `mg.ron` is tagged for it.
    #[serde(default)]
    pub tags: Vec<String>,
}

/// One perk column.
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerkColumn {
    /// The column's name (`barrel`, `feed`, `trait_1`, `trait_2`, `origin`).
    pub name: String,
    /// Its options.
    pub perks: Vec<PerkDef>,
}

/// `data/perks/weapons.ron`, the loot perk pool format (FATE-44).
#[derive(Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PerksDef {
    /// Format version (1).
    pub version: u32,
    /// The weapon part ids or globs the pool applies to.
    pub applies_to: Vec<String>,
    /// The fixed perk every Common carries (no effect).
    pub stock: PerkDef,
    /// The columns, in roll order.
    pub columns: Vec<PerkColumn>,
}

impl PerksDef {
    /// The perk `id` and the columns that offer it.
    pub fn find(&self, id: &str) -> Option<(&PerkDef, Vec<usize>)> {
        let mut def = None;
        let mut cols = Vec::new();
        for (i, c) in self.columns.iter().enumerate() {
            if let Some(p) = c.perks.iter().find(|p| p.id == id) {
                def.get_or_insert(p);
                cols.push(i);
            }
        }
        def.map(|d| (d, cols))
    }
}

/// Both weapon files, checked.
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct WeaponsConfig {
    /// The machine guns.
    pub weapons: WeaponsDef,
    /// The perks.
    pub perks: PerksDef,
}

impl WeaponsConfig {
    /// Parses and checks the two files.
    pub fn parse(weapons: &str, perks: &str) -> Result<Self, String> {
        let w: WeaponsDef = ron::from_str(weapons).map_err(|e| format!("{}: {e}", MG.0))?;
        let p: PerksDef = ron::from_str(perks).map_err(|e| format!("{}: {e}", PERKS.0))?;
        if w.version != 1 || p.version != 1 {
            return Err("weapons and perks files must be version 1".into());
        }
        let s = &w.shared;
        if s.muzzle_mps <= 0.0
            || s.magazine == 0
            || s.heat_capacity <= 0.0
            || s.falloff_end_m <= s.falloff_start_m
            || !(0.0..=1.0).contains(&s.falloff_min)
            || s.tracer_every == 0
        {
            return Err(format!("{}: shared stats out of range", MG.0));
        }
        for size in [MountSize::Light, MountSize::Medium, MountSize::Heavy] {
            if !w.mounts.contains_key(&size) {
                return Err(format!("{}: no turret limits for {size:?} mounts", MG.0));
            }
        }
        for (id, a) in &w.archetypes {
            if a.rpm <= 0.0 || a.damage <= 0.0 {
                return Err(format!("{}: archetype {id} needs rpm and damage", MG.0));
            }
        }
        for (k, m) in &w.armour {
            if !(0.0..1.0).contains(m) {
                return Err(format!("{}: armour {k:?} mitigation {m} not in 0..1", MG.0));
            }
        }
        for c in &p.columns {
            for perk in &c.perks {
                if let Some(m) = perk
                    .mods
                    .iter()
                    .find(|m| WeaponStat::parse(&m.stat).is_none())
                {
                    return Err(format!(
                        "{}: {} changes unknown stat {}",
                        PERKS.0, perk.id, m.stat
                    ));
                }
            }
        }
        for id in w.perk_hooks.keys() {
            if p.find(id).is_none() {
                return Err(format!("{}: hook for unknown perk {id}", MG.0));
            }
        }
        Ok(Self {
            weapons: w,
            perks: p,
        })
    }

    /// The embedded data.
    pub fn builtin() -> &'static Self {
        static C: std::sync::OnceLock<WeaponsConfig> = std::sync::OnceLock::new();
        C.get_or_init(|| Self::parse(MG.1, PERKS.1).expect("embedded weapon data"))
    }

    /// The mitigation of `armour`, 0 for none.
    pub fn mitigation(&self, armour: Option<ArmourKind>) -> f32 {
        armour
            .and_then(|a| self.weapons.armour.get(&a).copied())
            .unwrap_or(0.0)
    }
}

/// A weapon's stats once its perks are applied (the always-on ones).
#[derive(Clone, Debug, PartialEq)]
pub struct WeaponProfile {
    /// Archetype id.
    pub archetype: String,
    /// Rounds per minute.
    pub rpm: f32,
    /// Damage per round.
    pub damage: f32,
    /// Stability out of 100.
    pub stability: f32,
    /// Range out of 100.
    pub range: f32,
    /// Rounds in a magazine.
    pub magazine: u32,
    /// Reload, s.
    pub reload_s: f32,
    /// Reticle id in `data/reticles.ron` (FATE-143).
    pub reticle: String,
    /// Projectile flight model (FATE-143).
    pub projectile: ProjectileModel,
    /// The perks' conditional effects.
    pub hooks: Vec<PerkHook>,
}

impl WeaponProfile {
    /// Seconds between rounds.
    pub fn interval_s(&self) -> f32 {
        60.0 / self.rpm
    }

    /// The falloff distances after range: `(start, end)`, m.
    pub fn falloff_m(&self, s: &SharedStats) -> (f32, f32) {
        let k = 1.0 + (self.range - 50.0) / 100.0;
        (s.falloff_start_m * k, s.falloff_end_m * k)
    }

    /// The share of full damage at `distance` m.
    pub fn falloff(&self, s: &SharedStats, distance: f32) -> f32 {
        let (a, b) = self.falloff_m(s);
        if distance <= a {
            1.0
        } else if distance >= b {
            s.falloff_min
        } else {
            1.0 - (1.0 - s.falloff_min) * (distance - a) / (b - a)
        }
    }

    /// The spread cone half-angle, rad.
    pub fn spread_rad(&self, s: &SharedStats) -> f32 {
        let t = (self.stability / 100.0).clamp(0.0, 1.0);
        (s.spread_max_deg + (s.spread_min_deg - s.spread_max_deg) * t).to_radians()
    }
}

/// The weapon `archetype` with `perks` rolled: every perk's adds, then its
/// multipliers. Unknown ids are errors.
pub fn resolve(
    cfg: &WeaponsConfig,
    archetype: &str,
    perks: &[String],
) -> Result<WeaponProfile, String> {
    let a = cfg
        .weapons
        .archetypes
        .get(archetype)
        .ok_or_else(|| format!("unknown weapon archetype {archetype}"))?;
    let s = &cfg.weapons.shared;
    let mut stats = [
        a.rpm,
        a.damage,
        s.stability,
        s.range,
        s.magazine as f32,
        s.reload_s,
    ];
    let idx = |st: WeaponStat| match st {
        WeaponStat::FireRate => 0,
        WeaponStat::Damage => 1,
        WeaponStat::Stability => 2,
        WeaponStat::Range => 3,
        WeaponStat::Magazine => 4,
        WeaponStat::ReloadTime => 5,
    };
    // Each perk takes a free column that offers it (a trait is offered by
    // both trait columns); the stock perk takes none and does nothing.
    let mut defs = Vec::new();
    let mut taken = vec![false; cfg.perks.columns.len()];
    for id in perks {
        if *id == cfg.perks.stock.id {
            continue;
        }
        let (p, cols) = cfg
            .perks
            .find(id)
            .ok_or_else(|| format!("unknown weapon perk {id}"))?;
        if defs.iter().any(|d: &&PerkDef| d.id == p.id) {
            return Err(format!("perk {id} twice"));
        }
        let free = cols
            .into_iter()
            .find(|&c| !taken[c])
            .ok_or_else(|| format!("no free column for perk {id}"))?;
        taken[free] = true;
        defs.push(p);
    }
    for p in &defs {
        for m in p.mods.iter().filter(|m| m.op == ModOp::Add) {
            if let Some(st) = WeaponStat::parse(&m.stat) {
                stats[idx(st)] += m.value;
            }
        }
    }
    for p in &defs {
        for m in p.mods.iter().filter(|m| m.op == ModOp::Mul) {
            if let Some(st) = WeaponStat::parse(&m.stat) {
                stats[idx(st)] *= m.value;
            }
        }
    }
    let projectile = a.projectile;
    let reticle = if a.reticle.is_empty() {
        "mg_balanced".to_string()
    } else {
        a.reticle.clone()
    };
    Ok(WeaponProfile {
        archetype: archetype.into(),
        rpm: stats[0].max(1.0),
        damage: stats[1].max(0.0),
        stability: stats[2].clamp(0.0, 100.0),
        range: stats[3].clamp(0.0, 100.0),
        magazine: stats[4].round().max(1.0) as u32,
        reload_s: stats[5].max(0.0),
        reticle,
        projectile,
        hooks: defs
            .iter()
            .filter_map(|p| cfg.weapons.perk_hooks.get(&p.id).copied())
            .collect(),
    })
}

/// One fitted weapon on a vehicle and its live state.
#[derive(Clone, Debug, PartialEq)]
pub struct Mount {
    /// The mount's anchor, `ANCHOR_mount_hood`.
    pub anchor: String,
    /// HUD label, `HOOD L`.
    pub label: String,
    /// The mount's size.
    pub size: MountSize,
    /// Index of the weapon part in the vehicle's assembly.
    pub part: usize,
    /// The weapon's stats.
    pub profile: WeaponProfile,
    /// Turret yaw relative to the mount, rad (positive turns right).
    pub yaw: f32,
    /// Barrel pitch relative to the mount, rad (positive is up).
    pub pitch: f32,
    /// Mount-local pivot the barrel pitches about, m.
    pub pivot: Vec3,
    /// Barrel-local muzzle, from the pivot, m.
    pub muzzle: Vec3,
    /// Rounds left in the magazine.
    pub rounds: u32,
    /// Reload time left, s (0 when not reloading).
    pub reload_left: f32,
    /// Heat.
    pub heat: f32,
    /// Overheat lock left, s.
    pub lock_left: f32,
    /// Time until the next round may fire, s.
    pub cooldown: f32,
    /// Rounds fired, for the tracer cadence.
    pub fired: u32,
    /// Time since the last round, s (the cooling delay counts it).
    pub idle_s: f32,
    /// Whether the barrel is aligned with the current firing solution (FATE-143).
    pub aligned: bool,
    /// Whether the firing solution was clamped by mount limits (FATE-143).
    pub blocked: bool,
    /// Ballistic shortfall in metres when the target is out of range (FATE-143).
    pub shortfall_m: f32,
    /// Barrel's actual world forward direction on the last tick (FATE-143).
    pub barrel_dir: Vec3,
    /// Barrel's actual world muzzle position on the last tick (FATE-143).
    pub muzzle_world: Vec3,
}

impl Mount {
    /// Whether it can fire this tick.
    pub fn ready(&self) -> bool {
        self.rounds > 0 && self.reload_left <= 0.0 && self.lock_left <= 0.0
    }

    /// Advances the timers by `dt` and fires as many rounds as the rate
    /// allows while `firing`; returns how many.
    /// The gun cools only while it is not firing: during an overheat lock,
    /// and once it has gone `cool_delay_s` without a round (trigger up or
    /// reloading). At the spec's rates a gun that cooled while firing could
    /// never overheat (Rapid adds 15 × 1.2 = 18 heat/s against 25/s), and
    /// the delay keeps feathering the trigger from shedding heat at once.
    pub fn step(&mut self, s: &SharedStats, firing: bool, dt: f32) -> u32 {
        self.step_overclocked(s, firing, dt, None)
    }

    /// [`Mount::step`] with Overclock (FATE-53, 07a §12): heat dissipates
    /// and the reload runs `overclock` times as fast (1 + stat × 0.3%).
    /// `None` keeps the plain arithmetic.
    pub fn step_overclocked(
        &mut self,
        s: &SharedStats,
        firing: bool,
        dt: f32,
        overclock: Option<f32>,
    ) -> u32 {
        self.idle_s += dt;
        let (dissipation, reload_dt) = match overclock {
            Some(k) => (s.heat_dissipation_per_s * k, dt * k),
            None => (s.heat_dissipation_per_s, dt),
        };
        if self.lock_left > 0.0 || self.idle_s > s.cool_delay_s + 1e-6 {
            self.heat = (self.heat - dissipation * dt).max(0.0);
        }
        if self.lock_left > 0.0 {
            self.lock_left = (self.lock_left - dt).max(0.0);
        }
        if self.reload_left > 0.0 {
            self.reload_left -= reload_dt;
            if self.reload_left <= 0.0 {
                self.reload_left = 0.0;
                self.rounds = self.profile.magazine;
            }
        }
        self.cooldown -= dt;
        let mut shots = 0;
        if firing {
            while self.cooldown <= 0.0 && self.ready() {
                shots += 1;
                self.rounds -= 1;
                self.fired += 1;
                self.cooldown += self.profile.interval_s();
                self.heat += s.heat_per_shot;
                if self.heat > s.heat_capacity {
                    self.lock_left = s.overheat_lock_s;
                }
                if self.rounds == 0 {
                    self.reload_left = self.profile.reload_s;
                }
            }
        }
        if shots > 0 {
            self.idle_s = 0.0;
        }
        // Idle or blocked, the gun is ready again at once, not in a burst.
        if !firing || !self.ready() {
            self.cooldown = self.cooldown.max(0.0);
        }
        shots
    }
}

/// A vehicle's weapons.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Armament {
    /// Fitted weapons in mount order.
    pub mounts: Vec<Mount>,
    /// The mount fire and the HUD use.
    pub active: usize,
    /// Its team, for perks that act near allies (`None`: no allies).
    pub team: Option<u8>,
}

/// Every vehicle's armament.
#[derive(Resource, Default)]
pub struct Armaments(pub BTreeMap<Entity, Armament>);

/// What a vehicle's weapons are told to do this tick.
#[derive(Component, Clone, Copy, Debug, Default, PartialEq)]
pub struct WeaponControl {
    /// Fire the active weapon.
    pub fire: bool,
    /// Switch to the next weapon (edge).
    pub next: bool,
    /// World aim direction (unit); zero keeps the turret where it is.
    pub aim: Vec3,
    /// Aim point range from the vehicle's deterministic reference eye, m
    /// (`None` = direction-only legacy behaviour, FATE-143).
    pub aim_range_m: Option<f32>,
}

/// A vehicle's team (FATE-49: Convoy-Born counts team mates as allies).
#[derive(Component, Clone, Copy, Debug, PartialEq, Eq)]
pub struct Team(pub u8);

/// One round in flight.
#[derive(Clone, Debug, PartialEq)]
pub struct Projectile {
    /// Position, floating-origin local, m.
    pub pos: Vec3,
    /// Velocity, m/s.
    pub vel: Vec3,
    /// The vehicle that fired it.
    pub shooter: Entity,
    /// Damage before falloff and armour.
    pub damage: f32,
    /// Falloff distances, m.
    pub falloff: (f32, f32),
    /// Distance flown, m.
    pub travelled: f32,
    /// Drawn as a tracer.
    pub tracer: bool,
    /// Flight model (FATE-143).
    pub model: ProjectileModel,
    /// Seconds since launch, for rocket burn time (FATE-143).
    pub age: f32,
    /// Lag compensation (FATE-59, servers only): the tick of
    /// [`crate::lag_comp::LagHistory`] this flight segment is judged
    /// against, the shooter's view time plus the ticks flown. `None`: the
    /// vehicles as they are now.
    pub rewind: Option<u32>,
}

/// Rounds in flight.
#[derive(Resource, Default)]
pub struct Projectiles(pub Vec<Projectile>);

/// A part hit by a round (FATE-49): the damage system applies `damage` to
/// `part` of `target_vehicle`; FATE-59 will send it over the net.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct HitEvent {
    /// The vehicle that fired.
    pub shooter: Entity,
    /// The vehicle hit.
    pub target_vehicle: Entity,
    /// Index of the part hit in the target's assembly.
    pub part: usize,
    /// Damage after falloff, armour and resistance.
    pub damage: f32,
    /// Where it hit, floating-origin local.
    pub pos: Vec3,
    /// The tick.
    pub tick: u32,
}

/// A target that is not a vehicle (FATE-50: the Hollow drones): a box at a
/// world pose, kept current by its owner. Rounds that meet it write a
/// [`TargetHit`] instead of a [`HitEvent`].
#[derive(Component, Copy, Clone, Debug, PartialEq)]
pub struct Hitbox {
    /// World position of the box's frame.
    pub pos: Vec3,
    /// World rotation of the box's frame.
    pub rot: Quat,
    /// The box in that frame.
    pub obb: Obb,
}

/// A round hit a [`Hitbox`] target. The owner applies the damage.
#[derive(Message, Copy, Clone, Debug, PartialEq)]
pub struct TargetHit {
    /// The vehicle that fired.
    pub shooter: Entity,
    /// The entity with the [`Hitbox`].
    pub target: Entity,
    /// Damage after falloff (no armour: the owner applies its own).
    pub damage: f32,
    /// Where it hit, floating-origin local.
    pub pos: Vec3,
    /// The tick.
    pub tick: u32,
}

/// Who last hit each vehicle, for kill credit: (shooter, tick).
#[derive(Resource, Default)]
pub struct LastHits(pub BTreeMap<Entity, (Entity, u32)>);

/// Hits within this many ticks of a wreck earn the kill.
pub const KILL_CREDIT_TICKS: u32 = 300;

/// The part-local hit box of each part of `entry`: its data's, or the box
/// around its collision (or render) shapes, or around its data primitives
/// for a hidden part. Parts with none of these have none.
pub fn hitboxes(entry: &VehicleEntry, lib: &PartLibrary) -> Vec<Option<Obb>> {
    entry
        .assembly
        .parts
        .iter()
        .map(|p| {
            let def = lib.part(&p.part_id);
            if let Some(h) = def.and_then(|d| d.hitbox) {
                return Some(h);
            }
            let shapes = if p.shapes.is_empty() {
                &p.render_shapes
            } else {
                &p.shapes
            };
            let mut lo = Vec3::splat(f32::MAX);
            let mut hi = Vec3::splat(f32::MIN);
            for (shape, iso) in shapes {
                for q in shape_points(shape) {
                    let w = iso.pos + iso.rot * q;
                    lo = lo.min(w);
                    hi = hi.max(w);
                }
            }
            // A hidden part (engine, battery, ...) has no shapes while
            // attached: its data primitives give the box.
            if shapes.is_empty()
                && let Some(d) = def
            {
                let prims: Vec<(PrimShape, Vec3)> = match d.mesh_ref() {
                    MeshRef::Prim(sh) => vec![(sh, Vec3::ZERO)],
                    MeshRef::Compound => d
                        .prims
                        .iter()
                        .map(|q| (q.shape.clone(), Vec3::from(q.at)))
                        .collect(),
                    _ => Vec::new(),
                };
                for (sh, at) in prims {
                    let h = match sh {
                        PrimShape::Box(x, y, z) => Vec3::new(x, y, z),
                        PrimShape::Cylinder(r, hw) => Vec3::new(hw, r, r),
                        PrimShape::Ball(r) => Vec3::splat(r),
                    };
                    lo = lo.min(at - h);
                    hi = hi.max(at + h);
                }
            }
            (lo.x <= hi.x).then(|| Obb {
                centre: ((lo + hi) * 0.5).into(),
                half: ((hi - lo) * 0.5).max(Vec3::splat(0.02)).into(),
            })
        })
        .collect()
}

fn shape_points(s: &Shape) -> Vec<Vec3> {
    let corners = |h: Vec3| {
        (0..8)
            .map(|i| {
                Vec3::new(
                    if i & 1 == 0 { -h.x } else { h.x },
                    if i & 2 == 0 { -h.y } else { h.y },
                    if i & 4 == 0 { -h.z } else { h.z },
                )
            })
            .collect::<Vec<_>>()
    };
    match s {
        Shape::Ball(r) => corners(Vec3::splat(*r)),
        Shape::Cuboid(h) => corners(*h),
        Shape::Capsule { half_h, r } => corners(Vec3::new(*r, half_h + r, *r)),
        Shape::Cylinder { half_h, r } => corners(Vec3::new(*r, *half_h, *r)),
        Shape::ConvexHull(pts) => pts.clone(),
        #[allow(unreachable_patterns)]
        _ => Vec::new(),
    }
}

/// Where a segment from `a` to `b` enters a box at `pos`, `rot` with local
/// `obb`: the fraction along it, or `None`.
pub fn segment_obb(a: Vec3, b: Vec3, pos: Vec3, rot: Quat, obb: &Obb) -> Option<f32> {
    segment_obb_span(a, b, pos, rot, obb).map(|(t0, _)| t0)
}

/// Where a segment enters and leaves a box (fractions along it, clipped to
/// the segment), or `None`.
pub fn segment_obb_span(a: Vec3, b: Vec3, pos: Vec3, rot: Quat, obb: &Obb) -> Option<(f32, f32)> {
    let inv = rot.inverse();
    let c = Vec3::from(obb.centre);
    let h = Vec3::from(obb.half);
    let o = inv * (a - pos) - c;
    let d = inv * (b - a);
    let (mut t0, mut t1) = (0.0f32, 1.0f32);
    for k in 0..3 {
        let (oo, dd, hh) = (o[k], d[k], h[k]);
        if dd.abs() < 1e-9 {
            if oo.abs() > hh {
                return None;
            }
        } else {
            let (mut ta, mut tb) = ((-hh - oo) / dd, (hh - oo) / dd);
            if ta > tb {
                std::mem::swap(&mut ta, &mut tb);
            }
            t0 = t0.max(ta);
            t1 = t1.min(tb);
            if t0 > t1 {
                return None;
            }
        }
    }
    Some((t0, t1))
}

/// How a part takes a round (spec 07a §10).
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum HitClass {
    /// The frame: its box is the whole hull, so it takes a round only when
    /// nothing inside the hull lies on the round's path.
    Frame,
    /// Behind the armour: the engine, battery (the cell) and core chip.
    Shielded,
    /// A body panel or armour part.
    Shield,
    /// Anything else (tyres, the bed, weapons).
    Other,
}

impl HitClass {
    /// The class of a part of `kind` made from `def`.
    pub fn of(kind: PartKind, def: Option<&fate_sim::vehicle::PartDef>) -> Self {
        match kind {
            PartKind::Frame => Self::Frame,
            PartKind::Engine | PartKind::Battery | PartKind::CoreChip => Self::Shielded,
            _ if kind == PartKind::Panel || def.is_some_and(|d| d.armour.is_some()) => Self::Shield,
            _ => Self::Other,
        }
    }
}

/// Of the parts a segment crosses, `(entry, exit, part)`, the one it hits:
///
/// 1. the nearest part that is not the frame: armour and shielded parts
///    met before the round leaves the frame's box, other parts met before
///    it enters it (all parts when the frame is not on the path); else the
///    frame;
/// 2. if that part is shielded and a shield is entered before the round
///    leaves it, the nearest such shield instead.
pub fn pick_hit(
    crossed: &[(f32, f32, usize)],
    class: impl Fn(usize) -> HitClass,
) -> Option<(f32, usize)> {
    let nearest = |f: &dyn Fn(&(f32, f32, usize)) -> bool| {
        crossed
            .iter()
            .filter(|c| f(c))
            .min_by(|a, b| a.0.total_cmp(&b.0).then(a.2.cmp(&b.2)))
            .copied()
    };
    let frame = nearest(&|c| class(c.2) == HitClass::Frame);
    let inner = nearest(&|c| match (class(c.2), frame) {
        (HitClass::Frame, _) => false,
        (_, None) => true,
        // Armour and what it shields sit inside the hull ...
        (HitClass::Shield | HitClass::Shielded, Some(f)) => c.0 <= f.1,
        // ... anything else only counts met before it.
        (HitClass::Other, Some(f)) => c.0 <= f.0,
    });
    let (t0, t1, pi) = match (inner, frame) {
        (Some(i), _) => i,
        (None, Some(f)) => return Some((f.0, f.2)),
        (None, None) => return None,
    };
    if class(pi) == HitClass::Shielded
        && let Some(s) = nearest(&|c| class(c.2) == HitClass::Shield && c.0 <= t1)
    {
        return Some((s.0, s.2));
    }
    // The hit lands where the round enters the part's box.
    Some((t0, pi))
}

/// The world direction for an input frame's aim angles: yaw 0 faces −Z and
/// turns right, pitch is up.
pub fn aim_dir(aim_yaw: i16, aim_pitch: i16) -> Vec3 {
    let k = std::f32::consts::TAU / 65536.0;
    let (y, p) = (f32::from(aim_yaw) * k, f32::from(aim_pitch) * k);
    Vec3::new(
        libm::sinf(y) * libm::cosf(p),
        libm::sinf(p),
        -libm::cosf(y) * libm::cosf(p),
    )
}

/// The aim angles that point along `dir` (the inverse of [`aim_dir`]).
pub fn aim_angles(dir: Vec3) -> (i16, i16) {
    let k = 65536.0 / std::f32::consts::TAU;
    let yaw = libm::atan2f(dir.x, -dir.z);
    let pitch = libm::atan2f(dir.y, (dir.x * dir.x + dir.z * dir.z).sqrt());
    (
        (yaw * k).round() as i32 as i16,
        (pitch * k).round() as i32 as i16,
    )
}

/// Builds the armament of vehicles that have none yet, from their fitted
/// weapon parts.
fn arm_vehicles(
    cfg: Res<WeaponsConfig>,
    vehicles: Option<Res<Vehicles>>,
    mut armaments: ResMut<Armaments>,
    mut hitbox_cache: ResMut<Hitboxes>,
    teams: Query<&Team>,
) {
    let Some(vehicles) = vehicles else { return };
    let lib = crate::garage::library();
    armaments
        .0
        .retain(|e, _| vehicles.0.iter().any(|v| v.entity == *e));
    hitbox_cache
        .0
        .retain(|e, _| vehicles.0.iter().any(|v| v.entity == *e));
    for v in &vehicles.0 {
        hitbox_cache
            .0
            .entry(v.entity)
            .or_insert_with(|| VehicleBoxes::new(v, lib));
        if armaments.0.contains_key(&v.entity) {
            continue;
        }
        let mut arm = Armament {
            team: teams.get(v.entity).ok().map(|t| t.0),
            ..Default::default()
        };
        for m in &v.weapon_mounts {
            let Some((part, stats)) = v.assembly.parts.iter().enumerate().find_map(|(i, p)| {
                (p.anchor.as_deref() == Some(m.anchor.as_str()))
                    .then(|| {
                        lib.part(&p.part_id)
                            .and_then(|d| d.weapon())
                            .map(|w| (i, w))
                    })
                    .flatten()
            }) else {
                continue;
            };
            let Ok(profile) = resolve(&cfg, &stats.archetype, &stats.perks) else {
                continue;
            };
            arm.mounts.push(Mount {
                anchor: m.anchor.clone(),
                label: m.label.clone(),
                size: m.size,
                part,
                rounds: profile.magazine,
                profile,
                yaw: 0.0,
                pitch: 0.0,
                pivot: Vec3::from(stats.pitch_pivot_m),
                muzzle: Vec3::from(stats.muzzle_m),
                reload_left: 0.0,
                heat: 0.0,
                lock_left: 0.0,
                cooldown: 0.0,
                fired: 0,
                idle_s: 0.0,
                aligned: true,
                blocked: false,
                shortfall_m: 0.0,
                barrel_dir: Vec3::NEG_Z,
                muzzle_world: Vec3::ZERO,
            });
        }
        armaments.0.insert(v.entity, arm);
    }
}

/// A vehicle's part hit boxes with their hit classes, and the radius
/// around its root that holds them all (the broad phase).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct VehicleBoxes {
    /// By part index: the part-local box and how the part takes a round.
    pub parts: Vec<Option<(Obb, HitClass)>>,
    /// Bounding radius about the root body, m, with room for suspension
    /// travel.
    pub radius: f32,
}

impl VehicleBoxes {
    /// The boxes of `entry`.
    pub fn new(entry: &VehicleEntry, lib: &PartLibrary) -> Self {
        let a = &entry.assembly;
        let root = a.parts.first().map_or(Isometry::IDENTITY, |r| r.pose_vs);
        let mut radius = 0.0f32;
        let parts = hitboxes(entry, lib)
            .into_iter()
            .zip(&a.parts)
            .map(|(b, part)| {
                let b = b?;
                let c = part.pose_vs.pos + part.pose_vs.rot * Vec3::from(b.centre);
                radius = radius.max(c.distance(root.pos) + Vec3::from(b.half).length());
                Some((b, HitClass::of(part.kind, lib.part(&part.part_id))))
            })
            .collect();
        Self {
            parts,
            radius: radius + 0.5,
        }
    }
}

/// Part hit boxes by vehicle.
#[derive(Resource, Default)]
pub struct Hitboxes(pub BTreeMap<Entity, VehicleBoxes>);

/// Fire and aim from the driver's input frame. Public so scenarios can
/// order an aim script after it (FATE-50's `test.hollow.gunfight`).
pub fn read_weapon_input(
    inputs: Option<Res<CurrentInputs>>,
    mut q: Query<(&DriverInput, &mut WeaponControl)>,
    mut last: Local<BTreeMap<usize, u32>>,
) {
    let Some(inputs) = inputs else { return };
    for (d, mut c) in &mut q {
        let Some(f) = inputs.0.get(d.0) else { continue };
        let prev = last.insert(d.0, f.buttons).unwrap_or(0);
        *c = WeaponControl {
            fire: f.buttons & BUTTON_FIRE != 0,
            next: f.buttons & BUTTON_WEAPON_NEXT != 0 && prev & BUTTON_WEAPON_NEXT == 0,
            aim: aim_dir(f.aim_yaw, f.aim_pitch),
            aim_range_m: f.aim_range_m(),
        };
    }
}

/// Slews turrets, steps the guns and spawns rounds. Public for ordering.
#[allow(clippy::too_many_arguments)]
pub fn fire_weapons(
    cfg: Res<WeaponsConfig>,
    tick: Res<Tick>,
    p: Res<Physics>,
    vehicles: Option<Res<Vehicles>>,
    mut armaments: ResMut<Armaments>,
    mut projectiles: ResMut<Projectiles>,
    controls: Query<(&WeaponControl, Option<&DriverInput>)>,
    aliens: Option<Res<crate::ability_systems::Aliens>>,
    enemy_hitboxes: Query<(Entity, &Hitbox, Option<&crate::ai::Drone>)>,
    mut vfx: Present<VfxEvent>,
    mut audio: Present<AudioEvent>,
    mut rng: Local<u64>,
    rewind: Option<Res<crate::lag_comp::LagRewind>>,
) {
    let Some(vehicles) = vehicles else { return };
    let s = &cfg.weapons.shared;
    let dt = p.cfg.dt;
    let aim_cfg = crate::aim::AimConfig::builtin();
    for v in &vehicles.0 {
        let Some(arm) = armaments.0.get_mut(&v.entity) else {
            continue;
        };
        if arm.mounts.is_empty() || !p.world.body_exists(v.assembly.root) {
            continue;
        }
        let (c, driver) = controls
            .get(v.entity)
            .map(|(c, d)| (*c, d.map(|x| x.0)))
            .unwrap_or_default();
        let overclock = driver
            .and_then(|d| crate::ability_systems::chips_of(aliens.as_deref(), d))
            .map(|t| crate::abilities::chips().overclock_mult(&t));
        if c.next {
            arm.active = (arm.active + 1) % arm.mounts.len();
        }
        let active = arm.active.min(arm.mounts.len() - 1);
        let frame = p.world.body_state(v.assembly.root);
        // Reconstruct the deterministic aim point from (aim_dir, aim_range_m)
        // when aim_range > 0; range 0 stays direction-only for legacy replays.
        let mut aim_point = c.aim_range_m.and_then(|range| {
            let dir = c.aim.try_normalize()?;
            let eye = aim_cfg.reference_eye(frame.pos, frame.rot);
            Some(eye + dir * range)
        });
        // Sync core-chip aim-assist cone (FATE-143 addendum): when the alien
        // has Sync > 0 and an aim point is active, snap deterministically to
        // the nearest point on a visible enemy within the cone.
        if let (Some(pt), Some(player_idx), Some(aliens_res)) =
            (aim_point, driver, aliens.as_deref())
            && let Some(alien) = aliens_res.0.get(&player_idx)
        {
            let cone = crate::ability_systems::sync_aim_cone_rad(&alien.totals);
            if cone > 0.0
                && let Some(dir) = c.aim.try_normalize()
            {
                let eye = aim_cfg.reference_eye(frame.pos, frame.rot);
                let living = enemy_hitboxes
                    .iter()
                    .filter(|(_, _, d)| d.is_none_or(|dr| dr.hp > 0.0))
                    .map(|(e, h, _)| (e, h));
                if let Some((snapped, _)) = crate::aim::apply_sync_aim_assist(
                    &p,
                    eye,
                    dir,
                    aim_cfg.aim_max_m.max(pt.distance(eye)),
                    cone,
                    living,
                ) {
                    aim_point = Some(snapped);
                }
            }
        }
        for (k, m) in arm.mounts.iter_mut().enumerate() {
            let part = &v.assembly.parts[m.part];
            if !part.attached || !p.world.body_exists(part.body) {
                continue;
            }
            let body = p.world.body_state(part.body);
            let lim = cfg.weapons.mounts[&m.size];
            // Compute the converged firing solution from this mount's muzzle
            // when an aim point is present, else use the direction directly.
            let mut desired_dir = c.aim;
            let mut shortfall_m = 0.0f32;
            if let Some(pt) = aim_point {
                let cur_turret = body.rot * Quat::from_rotation_y(-m.yaw);
                let cur_barrel = cur_turret * Quat::from_rotation_x(m.pitch);
                let cur_muzzle = body.pos + cur_turret * m.pivot + cur_barrel * m.muzzle;
                let sol =
                    crate::aim::solve_firing_solution(cur_muzzle, pt, m.profile.projectile, dt);
                desired_dir = sol.dir;
                shortfall_m = sol.shortfall_m;
            }
            // Slew towards the converged solution, mount-local.
            let mut blocked = false;
            if desired_dir.length_squared() > 0.5 {
                let local = body.rot.inverse() * desired_dir;
                let want_yaw = libm::atan2f(local.x, -local.z);
                let raw_pitch =
                    libm::atan2f(local.y, (local.x * local.x + local.z * local.z).sqrt());
                let pitch_min = lim.pitch_min_deg.to_radians();
                let pitch_max = lim.pitch_max_deg.to_radians();
                let want_pitch = raw_pitch.clamp(pitch_min, pitch_max);
                blocked = (raw_pitch - want_pitch).abs() > 1e-4;
                let step = lim.yaw_deg_s.to_radians() * dt;
                let mut dy = want_yaw - m.yaw;
                while dy > std::f32::consts::PI {
                    dy -= std::f32::consts::TAU;
                }
                while dy < -std::f32::consts::PI {
                    dy += std::f32::consts::TAU;
                }
                m.yaw += dy.clamp(-step, step);
                m.pitch += (want_pitch - m.pitch).clamp(-step, step);
            }
            let turret = body.rot * Quat::from_rotation_y(-m.yaw);
            let barrel = turret * Quat::from_rotation_x(m.pitch);
            let muzzle = body.pos + turret * m.pivot + barrel * m.muzzle;
            let fwd = barrel * Vec3::NEG_Z;
            m.barrel_dir = fwd;
            m.muzzle_world = muzzle;
            m.blocked = blocked;
            m.shortfall_m = shortfall_m;
            m.aligned = desired_dir.length_squared() <= 0.5
                || fwd.dot(desired_dir.normalize_or_zero()) >= 0.9998; // ~1.1 deg

            let shots = m.step_overclocked(s, c.fire && k == active, dt, overclock);
            if shots == 0 {
                continue;
            }
            let spread = m.profile.spread_rad(s);
            let mut momentum = 1.0;
            for h in &m.profile.hooks {
                if let PerkHook::SpeedAbove { kmh, damage_mul } = h
                    && frame.lin_vel.length() * 3.6 > *kmh
                {
                    momentum *= damage_mul;
                }
            }
            for i in 0..shots {
                // A deterministic cone: two uniform draws from the tick and
                // the round count (no shared stream, so order cannot drift).
                *rng = rng
                    .wrapping_add(u64::from(tick.0) << 20)
                    .wrapping_add(u64::from(m.fired + i))
                    .wrapping_mul(0x9E37_79B9_7F4A_7C15);
                let u = ((*rng >> 40) as f32) / (1u32 << 24) as f32;
                let w = (((*rng >> 16) & 0xFF_FFFF) as f32) / (1u32 << 24) as f32;
                let (ang, r) = (u * std::f32::consts::TAU, w.sqrt() * spread);
                let side = barrel * Vec3::X;
                let up = barrel * Vec3::Y;
                // Rounds always leave along the barrel's actual direction.
                let dir = (fwd + (side * libm::cosf(ang) + up * libm::sinf(ang)) * libm::tanf(r))
                    .normalize();
                let n = m.fired - shots + i + 1;
                let vel = match m.profile.projectile {
                    ProjectileModel::Hitscan => dir,
                    ProjectileModel::Ray { speed } | ProjectileModel::Ballistic { speed, .. } => {
                        dir * speed + frame.lin_vel
                    }
                };
                projectiles.0.push(Projectile {
                    pos: muzzle,
                    vel,
                    shooter: v.entity,
                    damage: m.profile.damage * momentum,
                    falloff: m.profile.falloff_m(s),
                    travelled: 0.0,
                    tracer: n % s.tracer_every == 0,
                    model: m.profile.projectile,
                    age: 0.0,
                    rewind: rewind.as_ref().and_then(|r| r.0.get(&v.entity).copied()),
                });
            }
            vfx.write(VfxEvent {
                kind: VfxKind::MuzzleFlash,
                pos: muzzle,
                normal: fwd,
                intensity: (m.profile.damage / 40.0).clamp(0.0, 1.0),
                attach: None,
                tick: tick.0,
            });
            audio.write(AudioEvent {
                kind: AudioEventKind::Gunshot,
                pos: muzzle,
                intensity: (m.profile.damage / 40.0).clamp(0.0, 1.0),
                tick: tick.0,
            });
        }
    }
}

/// Moves every round one segment and resolves what it hits.
#[allow(clippy::too_many_arguments)]
pub fn fly_projectiles(
    cfg: Res<WeaponsConfig>,
    tick: Res<Tick>,
    p: Res<Physics>,
    vehicles: Option<Res<Vehicles>>,
    armaments: Res<Armaments>,
    boxes: Res<Hitboxes>,
    mut projectiles: ResMut<Projectiles>,
    mut hits: MessageWriter<HitEvent>,
    mut vfx: Present<VfxEvent>,
    mut last: ResMut<LastHits>,
    health: Query<&PartHealth>,
    hitboxes: Query<(Entity, &Hitbox)>,
    mut target_hits: MessageWriter<TargetHit>,
    history: Option<Res<crate::lag_comp::LagHistory>>,
    origin: Option<Res<fate_core::WorldOrigin>>,
) {
    let Some(vehicles) = vehicles else { return };
    let s = &cfg.weapons.shared;
    let dt = p.cfg.dt;
    let lib = crate::garage::library();
    if projectiles.0.is_empty() {
        return;
    }
    let now_origin = origin.as_deref().copied().unwrap_or_default();
    // Once a tick: each vehicle's bounding sphere for the broad phase and
    // its live, intact parts with their world boxes and hit classes.
    let targets: Vec<Target> = vehicles
        .0
        .iter()
        .enumerate()
        .filter(|(_, v)| p.world.body_exists(v.assembly.root))
        .filter_map(|(vi, v)| {
            let bx = boxes.0.get(&v.entity)?;
            let parts = v
                .assembly
                .parts
                .iter()
                .enumerate()
                .filter_map(|(pi, part)| {
                    let (obb, class) = bx.parts.get(pi).copied().flatten()?;
                    if !part.attached || !p.world.body_exists(part.body) {
                        return None;
                    }
                    // A destroyed part no longer stops a round.
                    if v.parts
                        .get(pi)
                        .and_then(|e| health.get(*e).ok())
                        .is_some_and(|h| h.current <= 0.0)
                    {
                        return None;
                    }
                    let st = p.world.body_state(part.body);
                    Some((pi, st.pos, st.rot, obb, class))
                })
                .collect();
            Some(Target {
                vi,
                entity: v.entity,
                centre: p.world.body_state(v.assembly.root).pos,
                radius: bx.radius,
                parts,
            })
        })
        .collect();
    // Lag compensation (FATE-59): the same targets as they were at each
    // history tick a round in flight is judged against. Built only on a
    // server with a history, and only for the ticks needed.
    let now_tick = tick.0;
    let mut rewound: BTreeMap<u32, Vec<Target>> = BTreeMap::new();
    if let Some(h) = history.as_deref() {
        for pr in &projectiles.0 {
            let Some(t) = pr.rewind.filter(|t| *t < now_tick) else {
                continue;
            };
            if rewound.contains_key(&t) {
                continue;
            }
            if let Some(frame) = h.at(t) {
                let built = targets
                    .iter()
                    .map(|tg| rewind_target(tg, &vehicles.0[tg.vi], frame, now_origin))
                    .collect();
                rewound.insert(t, built);
            }
        }
    }
    // Other targets (drones), in entity order so every run agrees.
    let mut others: Vec<(Entity, Hitbox)> = hitboxes.iter().map(|(e, h)| (e, *h)).collect();
    others.sort_unstable_by_key(|(e, _)| *e);
    let static_filter = QueryFilter {
        groups: CollisionGroups::new(groups::ALL, groups::TERRAIN),
        exclude_body: None,
        exclude_sensors: true,
        exclude_fixed: false,
    };
    let mut keep = Vec::with_capacity(projectiles.0.len());
    let mut crossed: Vec<(f32, f32, usize)> = Vec::new();
    let mut crossing: Vec<(usize, HitClass)> = Vec::new();
    for mut pr in std::mem::take(&mut projectiles.0) {
        let a = pr.pos;
        let (vel, b, hitscan) = match pr.model {
            ProjectileModel::Hitscan => {
                let dir = pr.vel.normalize_or_zero();
                (pr.vel, a + dir * s.max_range_m, true)
            }
            ProjectileModel::Ray { .. } => (pr.vel, a + pr.vel * dt, false),
            ProjectileModel::Ballistic {
                gravity_scale,
                drag,
                thrust,
                burn_s,
                ..
            } => {
                let mut acc = Vec3::new(0.0, -9.81 * gravity_scale, 0.0);
                if drag > 0.0 {
                    acc -= pr.vel * drag;
                }
                if thrust > 0.0 && pr.age < burn_s {
                    let spd = pr.vel.length();
                    if spd > 1e-4 {
                        acc += (pr.vel / spd) * thrust;
                    }
                }
                let vel = pr.vel + acc * dt;
                (vel, a + (pr.vel + vel) * 0.5 * dt, false)
            }
        };
        let seg = b - a;
        let len = seg.length();
        // The part the segment hits, nearest first, the armour shielding
        // what is behind it.
        let mut best: Option<(f32, usize, usize)> = None;
        let judged = pr.rewind.and_then(|t| rewound.get(&t)).unwrap_or(&targets);
        for tg in judged {
            if tg.entity == pr.shooter {
                continue;
            }
            // Segment against the sphere: the closest point.
            let t = ((tg.centre - a).dot(seg) / len.max(1e-6).powi(2)).clamp(0.0, 1.0);
            if (a + seg * t).distance_squared(tg.centre) > tg.radius * tg.radius {
                continue;
            }
            crossed.clear();
            crossing.clear();
            for &(pi, pos, rot, obb, class) in &tg.parts {
                if let Some((t0, t1)) = segment_obb_span(a, b, pos, rot, &obb) {
                    crossed.push((t0, t1, crossing.len()));
                    crossing.push((pi, class));
                }
            }
            let hit = pick_hit(&crossed, |k| crossing[k].1).map(|(t, k)| (t, crossing[k].0));
            let vi = tg.vi;
            if let Some((t, pi)) = hit
                && best.is_none_or(|(bt, _, _)| t < bt)
            {
                best = Some((t, vi, pi));
            }
        }
        // A drone nearer than any vehicle part takes the round.
        let other = others
            .iter()
            .filter_map(|(e, h)| segment_obb(a, b, h.pos, h.rot, &h.obb).map(|t| (t, *e)))
            .filter(|(t, _)| best.is_none_or(|(bt, _, _)| *t < bt))
            .min_by(|x, y| x.0.total_cmp(&y.0).then(x.1.cmp(&y.1)));
        // The static world, up to the part or drone (or the segment's end).
        let reach = other.map_or(best.map_or(len, |(t, _, _)| t * len), |(t, _)| t * len);
        let world = (len > 1e-6)
            .then(|| p.world.raycast(a, seg / len, reach, static_filter))
            .flatten();
        if let Some(h) = world {
            vfx.write(VfxEvent {
                kind: VfxKind::ImpactDust,
                pos: h.point,
                normal: h.normal,
                intensity: 0.2,
                attach: None,
                tick: tick.0,
            });
            continue;
        }
        if let Some((t, target)) = other {
            let at = a + seg * t;
            let distance = pr.travelled + len * t;
            let (fa, fb) = pr.falloff;
            let fall = if distance <= fa {
                1.0
            } else if distance >= fb {
                s.falloff_min
            } else {
                1.0 - (1.0 - s.falloff_min) * (distance - fa) / (fb - fa)
            };
            target_hits.write(TargetHit {
                shooter: pr.shooter,
                target,
                damage: pr.damage * fall,
                pos: at,
                tick: tick.0,
            });
            vfx.write(VfxEvent {
                kind: VfxKind::Sparks,
                pos: at,
                normal: -seg / len.max(1e-6),
                intensity: (pr.damage / 40.0).clamp(0.0, 1.0),
                attach: None,
                tick: tick.0,
            });
            continue;
        }
        if let Some((t, vi, pi)) = best {
            let v = &vehicles.0[vi];
            let at = a + seg * t;
            let distance = pr.travelled + len * t;
            let (fa, fb) = pr.falloff;
            let fall = if distance <= fa {
                1.0
            } else if distance >= fb {
                s.falloff_min
            } else {
                1.0 - (1.0 - s.falloff_min) * (distance - fa) / (fb - fa)
            };
            let armour = lib
                .part(&v.assembly.parts[pi].part_id)
                .and_then(|d| d.armour_kind());
            let mut damage = pr.damage * fall * (1.0 - cfg.mitigation(armour));
            damage *= 1.0 - resistance(&cfg, v.entity, &vehicles, &armaments, &p);
            hits.write(HitEvent {
                shooter: pr.shooter,
                target_vehicle: v.entity,
                part: pi,
                damage,
                pos: at,
                tick: tick.0,
            });
            last.0.insert(v.entity, (pr.shooter, tick.0));
            vfx.write(VfxEvent {
                kind: VfxKind::Sparks,
                pos: at,
                normal: -seg / len.max(1e-6),
                intensity: (damage / 40.0).clamp(0.0, 1.0),
                attach: None,
                tick: tick.0,
            });
            continue;
        }
        if !hitscan {
            pr.pos = b;
            pr.vel = vel;
            pr.travelled += len;
            pr.age += dt;
            // The next segment is judged a tick later in the shooter's view,
            // until that catches up with now.
            pr.rewind = pr.rewind.map(|t| t + 1).filter(|t| *t < now_tick);
            if pr.travelled < s.max_range_m {
                keep.push(pr);
            }
        }
    }
    projectiles.0 = keep;
}

/// A vehicle as rounds see it: a bounding sphere for the broad phase, and its
/// live, intact parts with their world boxes and hit classes.
struct Target {
    vi: usize,
    entity: Entity,
    centre: Vec3,
    radius: f32,
    parts: Vec<(usize, Vec3, Quat, Obb, HitClass)>,
}

/// `now` (a target as it is) as it was in a history `frame`: the same parts
/// and boxes at their recorded poses. A vehicle the frame did not record
/// (spawned since, or below tier 1 then) is judged as it is now; a part
/// recorded as off is left out.
fn rewind_target(
    now: &Target,
    v: &VehicleEntry,
    frame: &crate::lag_comp::HistoryFrame,
    origin: fate_core::WorldOrigin,
) -> Target {
    let Some(root) = frame.part(v.entity, 0, origin) else {
        return Target {
            vi: now.vi,
            entity: now.entity,
            centre: now.centre,
            radius: now.radius,
            parts: now.parts.clone(),
        };
    };
    let parts = now
        .parts
        .iter()
        .filter_map(|&(pi, _, _, obb, class)| {
            let pose = frame.part(v.entity, pi, origin)?;
            Some((pi, pose.pos, pose.rot, obb, class))
        })
        .collect();
    Target {
        vi: now.vi,
        entity: now.entity,
        centre: root.pos,
        radius: now.radius,
        parts,
    }
}

/// The share of incoming damage `target` resists from its weapons' perks.
fn resistance(
    _cfg: &WeaponsConfig,
    target: Entity,
    vehicles: &Vehicles,
    armaments: &Armaments,
    p: &Physics,
) -> f32 {
    let Some(arm) = armaments.0.get(&target) else {
        return 0.0;
    };
    let Some(team) = arm.team else { return 0.0 };
    let Some(me) = vehicles.0.iter().find(|v| v.entity == target) else {
        return 0.0;
    };
    let here = p.world.body_state(me.assembly.root).pos;
    let mut res = 0.0f32;
    for m in &arm.mounts {
        for h in &m.profile.hooks {
            if let PerkHook::NearAlly {
                radius_m,
                resistance,
            } = h
            {
                let ally_near = vehicles.0.iter().any(|v| {
                    v.entity != target
                        && armaments.0.get(&v.entity).and_then(|a| a.team) == Some(team)
                        && p.world.body_exists(v.assembly.root)
                        && p.world.body_state(v.assembly.root).pos.distance(here) <= *radius_m
                });
                if ally_near {
                    res = res.max(*resistance);
                }
            }
        }
    }
    res
}

/// Kills refill the shooter's magazines (Scrap Feeder).
fn kill_credit(
    tick: Res<Tick>,
    mut wrecks: MessageReader<VehicleWrecked>,
    last: Res<LastHits>,
    mut armaments: ResMut<Armaments>,
) {
    for w in wrecks.read() {
        let Some(&(shooter, at)) = last.0.get(&w.vehicle) else {
            continue;
        };
        if tick.0.saturating_sub(at) > KILL_CREDIT_TICKS {
            continue;
        }
        let Some(arm) = armaments.0.get_mut(&shooter) else {
            continue;
        };
        for m in &mut arm.mounts {
            for h in m.profile.hooks.clone() {
                if let PerkHook::KillRefill { magazine_frac } = h {
                    let add = (m.profile.magazine as f32 * magazine_frac).round() as u32;
                    m.rounds = (m.rounds + add).min(m.profile.magazine);
                }
            }
        }
    }
}

/// The weapons' place in the fixed step: after physics, before damage.
#[derive(SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct WeaponsStep;

/// Registers the resources and messages and schedules the systems. Call
/// after [`crate::vehicle::install`] and [`crate::damage::install`].
pub fn install(app: &mut App) {
    if app.world.contains_resource::<WeaponsConfig>() {
        return;
    }
    app.world.insert_resource(WeaponsConfig::builtin().clone());
    app.world.init_resource::<Armaments>();
    app.world.init_resource::<Hitboxes>();
    app.world.init_resource::<Projectiles>();
    app.world.init_resource::<LastHits>();
    app.world.init_resource::<Messages<HitEvent>>();
    app.world.init_resource::<Messages<TargetHit>>();
    app.world.init_resource::<Messages<VehicleWrecked>>();
    fate_core::vfx::install(app);
    fate_core::audio::install(app);
    app.fixed.add_systems(
        (
            read_weapon_input,
            arm_vehicles,
            fire_weapons,
            fly_projectiles,
            kill_credit,
            bound_hits,
        )
            .chain()
            .in_set(WeaponsStep)
            .in_set(crate::physics::PostStep::Weapons)
            .in_set(fate_core::FixedUpdate),
    );
}

/// Keeps unread hit events bounded in headless runs.
fn bound_hits(mut m: ResMut<Messages<HitEvent>>, mut t: ResMut<Messages<TargetHit>>) {
    if m.len() > 8192 {
        m.update();
    }
    if t.len() > 8192 {
        t.update();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cfg() -> &'static WeaponsConfig {
        WeaponsConfig::builtin()
    }

    fn mount(archetype: &str, perks: &[&str]) -> Mount {
        let perks: Vec<String> = perks.iter().map(|p| (*p).to_string()).collect();
        let profile = resolve(cfg(), archetype, &perks).expect("resolves");
        Mount {
            anchor: "ANCHOR_mount_hood".into(),
            label: "HOOD L".into(),
            size: MountSize::Light,
            part: 0,
            rounds: profile.magazine,
            profile,
            yaw: 0.0,
            pitch: 0.0,
            pivot: Vec3::ZERO,
            muzzle: Vec3::NEG_Z,
            reload_left: 0.0,
            heat: 0.0,
            lock_left: 0.0,
            cooldown: 0.0,
            fired: 0,
            idle_s: 0.0,
            aligned: true,
            blocked: false,
            shortfall_m: 0.0,
            barrel_dir: Vec3::NEG_Z,
            muzzle_world: Vec3::ZERO,
        }
    }

    const DT: f32 = 1.0 / 60.0;

    /// Rounds fired holding the trigger for `ticks`, with the heat lock
    /// off so only the rate counts.
    fn fired_in(m: &mut Mount, ticks: u32) -> u32 {
        let mut s = cfg().weapons.shared;
        s.heat_per_shot = 0.0;
        s.magazine = 10_000;
        m.rounds = 10_000;
        (0..ticks).map(|_| m.step(&s, true, DT)).sum()
    }

    #[test]
    fn archetypes_fire_at_their_rate_and_damage() {
        for (id, rpm, damage) in [
            ("mg.rapid", 900.0, 12.0),
            ("mg.balanced", 600.0, 18.0),
            ("mg.heavy", 360.0, 30.0),
        ] {
            let mut m = mount(id, &[]);
            assert_eq!((m.profile.rpm, m.profile.damage), (rpm, damage), "{id}");
            // One minute of fire: the first round at t = 0, then one per
            // interval; within a round of the rate.
            let n = fired_in(&mut m, 3600);
            assert!(
                (n as f32 - rpm).abs() <= 1.0,
                "{id}: {n} rounds in a minute, want {rpm}"
            );
        }
    }

    #[test]
    fn overpressure_heavy_is_288_rpm_at_39() {
        let m = mount("mg.heavy", &["perk.weapon.overpressure_rounds"]);
        assert_eq!(m.profile.rpm, 288.0);
        assert_eq!(m.profile.damage, 39.0);
        let mut m = m;
        let n = fired_in(&mut m, 3600);
        assert!((n as i32 - 288).abs() <= 1, "{n} rounds in a minute");
    }

    #[test]
    fn fluted_bore_trades_range_for_stability() {
        let s = &cfg().weapons.shared;
        let base = mount("mg.balanced", &[]).profile;
        let fluted = mount("mg.balanced", &["perk.weapon.fluted_bore"]).profile;
        assert_eq!(fluted.stability, base.stability + 10.0);
        assert_eq!(fluted.range, base.range - 5.0);
        assert!(fluted.spread_rad(s) < base.spread_rad(s));
        assert!(fluted.falloff_m(s).0 < base.falloff_m(s).0);
    }

    #[test]
    fn perk_columns_are_capped() {
        let two_feeds = vec!["perk.weapon.overpressure_rounds".to_string(); 2];
        assert!(resolve(cfg(), "mg.heavy", &two_feeds).is_err());
        let two_traits = [
            "perk.weapon.momentum_gunner".to_string(),
            "perk.weapon.scrap_feeder".to_string(),
        ];
        assert!(resolve(cfg(), "mg.heavy", &two_traits).is_ok());
        assert!(resolve(cfg(), "mg.heavy", &["perk.weapon.nope".to_string()]).is_err());
        assert!(resolve(cfg(), "mg.nope", &[]).is_err());
    }

    #[test]
    fn overheat_locks_for_two_seconds() {
        let s = &cfg().weapons.shared;
        let mut m = mount("mg.rapid", &[]);
        // Rapid overheats on round 84 (84 × 1.2 = 100.8 > 100), before its
        // 120-round magazine runs out.
        let mut fired = 0;
        let mut t = 0;
        while m.lock_left <= 0.0 {
            fired += m.step(s, true, DT);
            t += 1;
            assert!(t < 600, "never overheated");
        }
        assert_eq!(fired, 84);
        assert!(m.rounds > 0, "locked before the magazine ran out");
        // Locked: nothing for 2 s (120 ticks) with the trigger held ...
        let locked: u32 = (0..119).map(|_| m.step(s, true, DT)).sum();
        assert_eq!(locked, 0);
        assert!(m.lock_left > 0.0);
        // ... then it fires again.
        let after: u32 = (0..2).map(|_| m.step(s, true, DT)).sum();
        assert!(after > 0, "fires once the 2 s lock ends");
    }

    #[test]
    fn heat_cools_only_after_the_delay_off_the_trigger() {
        let s = &cfg().weapons.shared;
        let mut m = mount("mg.heavy", &[]);
        // Sustained fire (a round every 0.167 s, inside the 0.3 s delay)
        // never cools: 6 rounds in a second is 7.2 heat.
        for _ in 0..60 {
            m.step(s, true, DT);
        }
        assert!((m.heat - 7.2).abs() < 1e-4, "{}", m.heat);
        // One round, then the trigger up: no cooling for 0.3 s ...
        let mut m = mount("mg.heavy", &[]);
        assert_eq!(m.step(s, true, DT), 1);
        for _ in 0..17 {
            m.step(s, false, DT);
        }
        assert!((m.heat - 1.2).abs() < 1e-6, "{}", m.heat);
        // ... then 25 per second: two ticks past the delay shed 0.83.
        for _ in 0..3 {
            m.step(s, false, DT);
        }
        assert!(
            (m.heat - (1.2 - 2.0 * 25.0 * DT)).abs() < 1e-4,
            "{}",
            m.heat
        );
        for _ in 0..60 {
            m.step(s, false, DT);
        }
        assert_eq!(m.heat, 0.0);
    }

    #[test]
    fn a_lock_cools_at_once() {
        let s = &cfg().weapons.shared;
        let mut m = mount("mg.rapid", &[]);
        while m.lock_left <= 0.0 {
            m.step(s, true, DT);
        }
        let hot = m.heat;
        for _ in 0..120 {
            m.step(s, true, DT);
        }
        // 2 s of the lock at 25/s, trigger held throughout.
        assert!((m.heat - (hot - 50.0)).abs() < 0.5, "{hot} → {}", m.heat);
    }

    #[test]
    fn magazine_reloads_in_2_5_s() {
        let mut s = cfg().weapons.shared;
        s.heat_per_shot = 0.0;
        let mut m = mount("mg.rapid", &[]);
        let mut fired = 0;
        let mut t = 0;
        while m.rounds > 0 {
            fired += m.step(&s, true, DT);
            t += 1;
        }
        assert_eq!(fired, 120);
        let empty_at = t;
        while m.rounds == 0 {
            m.step(&s, true, DT);
            t += 1;
        }
        // 2.5 s = 150 ticks.
        assert!((149..=151).contains(&(t - empty_at)), "{}", t - empty_at);
    }

    #[test]
    fn damage_falls_off_from_120_to_250_m_to_half() {
        let s = &cfg().weapons.shared;
        let p = mount("mg.balanced", &[]).profile;
        assert_eq!(p.falloff(s, 0.0), 1.0);
        assert_eq!(p.falloff(s, 120.0), 1.0);
        assert!((p.falloff(s, 185.0) - 0.75).abs() < 1e-6);
        assert_eq!(p.falloff(s, 250.0), 0.5);
        assert_eq!(p.falloff(s, 400.0), 0.5);
    }

    #[test]
    fn armour_mitigates() {
        let c = cfg();
        assert_eq!(c.mitigation(None), 0.0);
        assert_eq!(c.mitigation(Some(ArmourKind::SheetSteel)), 0.20);
        assert_eq!(c.mitigation(Some(ArmourKind::Composite)), 0.35);
    }

    #[test]
    fn segment_enters_a_rotated_box() {
        let obb = Obb {
            centre: (0.0, 0.0, 0.0),
            half: (1.0, 1.0, 1.0),
        };
        let rot = Quat::from_rotation_y(std::f32::consts::FRAC_PI_4);
        let pos = Vec3::new(0.0, 0.0, -10.0);
        let t = segment_obb(Vec3::ZERO, Vec3::new(0.0, 0.0, -20.0), pos, rot, &obb).expect("hits");
        // A cube turned 45°: its corner faces us, √2 from its centre.
        assert!((t * 20.0 - (10.0 - std::f32::consts::SQRT_2)).abs() < 1e-4);
        assert!(
            segment_obb(
                Vec3::new(3.0, 0.0, 0.0),
                Vec3::new(3.0, 0.0, -20.0),
                pos,
                rot,
                &obb
            )
            .is_none()
        );
    }

    #[test]
    fn armour_shields_the_parts_behind_it() {
        use HitClass::*;
        // 0 frame, 1 panel, 2 engine, 3 tyre.
        let cls = |i: usize| [Frame, Shield, Shielded, Other][i];
        // The engine inside the hull, a panel in front of it: the panel.
        let c = [(0.10, 0.50, 0), (0.12, 0.14, 1), (0.20, 0.30, 2)];
        assert_eq!(pick_hit(&c, cls), Some((0.12, 1)));
        // No panel on the path: the engine, not the hull around it.
        let c = [(0.10, 0.50, 0), (0.20, 0.30, 2)];
        assert_eq!(pick_hit(&c, cls), Some((0.20, 2)));
        // A tyre inside the hull's box does not stop the round; the frame
        // takes it.
        let c = [(0.10, 0.50, 0), (0.20, 0.30, 3)];
        assert_eq!(pick_hit(&c, cls), Some((0.10, 0)));
        // A panel behind the engine still shields it (the round meets it
        // before leaving the engine's box) ...
        let c = [(0.10, 0.50, 0), (0.20, 0.30, 2), (0.25, 0.26, 1)];
        assert_eq!(pick_hit(&c, cls), Some((0.25, 1)));
        // ... but one past it does not.
        let c = [(0.10, 0.50, 0), (0.20, 0.30, 2), (0.40, 0.42, 1)];
        assert_eq!(pick_hit(&c, cls), Some((0.20, 2)));
        // Nothing inside the hull on the path: the frame.
        let c = [(0.10, 0.50, 0), (0.60, 0.70, 3)];
        assert_eq!(pick_hit(&c, cls), Some((0.10, 0)));
        // A tyre before the hull: the tyre.
        let c = [(0.05, 0.08, 3), (0.10, 0.50, 0)];
        assert_eq!(pick_hit(&c, cls), Some((0.05, 3)));
        assert_eq!(pick_hit(&[], cls), None);
    }

    #[test]
    fn aim_angles_round_trip() {
        for (y, p) in [(0i16, 0i16), (8192, 0), (-16384, 2000), (30000, -1500)] {
            let (y2, p2) = aim_angles(aim_dir(y, p));
            assert!((i32::from(y2) - i32::from(y)).abs() <= 1, "{y} {y2}");
            assert!((i32::from(p2) - i32::from(p)).abs() <= 1, "{p} {p2}");
        }
    }
}
