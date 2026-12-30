//! Damage and part loss (FATE-31, spec 06b §10).
//!
//! After the physics step, in `FixedPostUpdate`, [`apply_damage`] turns the
//! hard contacts on each vehicle into part damage:
//!
//! $$ D = k \cdot \max(0,\ J - J_0) $$
//!
//! The part whose collider was hit takes `D`; every other attached part
//! within `spread_m` takes `D · (1 − d / spread_m)`; a contact lower than the
//! wheel centres (the underbody bottoming out) also loads every tyre and
//! suspension part. Numbers are in `data/damage.ron`.
//!
//! A part at 0 health either falls off (a panel, utility or weapon mount on a
//! breakable joint) or stops working: no engine torque, a gearbox stuck in
//! gear, a punctured tyre, a battery with no ability energy. Broken-off parts
//! are debris for `debris_life_s`, then become salvage pickups worth
//! `salvage_fraction` of their material bill ([`age_debris`]). A vehicle is
//! [`Wrecked`] when its frame reaches 0 or `wreck_vital_count` vital parts are
//! destroyed; with a [`WreckRespawn`] the player gets a fresh vehicle at camp.
//!
//! Opt-in ([`install`]): scenes that want damage add it; until then the
//! FATE-23 impact rule ([`crate::vehicle::impact_breakage`]) breaks panels.
//! Damage writes [`PartDamaged`], [`PartBroken`] and [`VehicleWrecked`] for
//! the HUD, `VfxEvent`s for the client's effects and `AudioEvent`s for part
//! breaks. Nothing in the fixed step reads the messages back.

use std::collections::BTreeMap;
use std::sync::OnceLock;

use bevy_ecs::message::{Message, MessageReader, MessageWriter, Messages};
use bevy_ecs::prelude::*;
use fate_core::audio::{self, AudioEvent, AudioEventKind};
use fate_core::presentation::Present;
use fate_core::vfx::{self, VfxEvent, VfxKind};
use fate_core::{App, FixedPostUpdate, Tick, Vec3};
use fate_sim::vehicle::{PartKind, PartLibrary};
use fate_sim::{Isometry, PhysicsEvent, PhysicsWorld};
use serde::{Deserialize, Serialize};

use crate::physics::{BodyShapes, Physics, SimBody};
use crate::vehicle::{self, DebrisOf, DriverInput, PartHealth, PartSlot, Vehicles};

/// `data/damage.ron`, compiled in.
pub const DAMAGE: (&str, &str) = ("data/damage.ron", include_str!("../../../data/damage.ron"));

/// The damage rules (`data/damage.ron`). Its presence as a resource switches
/// the damage model on.
#[derive(Resource, Clone, Debug, PartialEq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DamageRules {
    /// Format version (1).
    pub version: u32,
    /// Contact impulse below which nothing is damaged, N·s per substep.
    pub threshold_ns: f32,
    /// Damage per N·s above the threshold.
    pub per_ns: f32,
    /// Radius around a contact within which other parts are damaged, m.
    pub spread_m: f32,
    /// Share of an underbody hit that every tyre and suspension part takes.
    pub underbody_share: f32,
    /// A landing starts at an underbody contact after this long without one,
    /// s (FATE-113).
    pub landing_gap_s: f32,
    /// Drop height a landing does no damage from, m: h = v² / 2g, with v
    /// the vehicle's downward speed just before the landing's first
    /// underbody contact. The same for every class, whatever its mass.
    pub landing_safe_m: f32,
    /// Drop height whose landing takes every tyre and suspension part's
    /// whole health (times `underbody_share`), m; linear in h in between.
    pub landing_destroy_m: f32,
    /// The part kinds a landing damages (FATE-46: the frame too, so a high
    /// drop wrecks the vehicle with tyres no longer vital).
    #[serde(default = "landing_kinds")]
    pub landing_kinds: Vec<PartKind>,
    /// Kinds that fall off at 0 health when their mount joint is breakable.
    pub detach_at_zero: Vec<PartKind>,
    /// Kinds that count towards a wreck when destroyed.
    pub vital: Vec<PartKind>,
    /// Destroyed vital parts that wreck the vehicle.
    pub wreck_vital_count: u32,
    /// Seconds from a wreck to the player's next vehicle (FATE-46: the
    /// scrap loaner where wrecks are permanent).
    pub loaner_after_s: f32,
    /// Seconds a wreck stays in the world as a husk before it despawns.
    pub husk_life_s: f32,
    /// When the next vehicle comes relative to the spark (FATE-46).
    pub loaner_mode: LoanerMode,
    /// The spark's longest flight, s.
    pub spark_max_s: f32,
    /// The spark's speed, m/s.
    pub spark_speed_mps: f32,
    /// What the spark can possess: within this distance, m.
    pub spark_range_m: f32,
    /// Seconds a broken-off part lies as debris.
    pub debris_life_s: f32,
    /// Share of the material bill a debris part gives as salvage.
    pub salvage_fraction: f32,
    /// Material bill by kind: (material id, grams per kg of part).
    pub bills: BTreeMap<PartKind, Vec<(String, f32)>>,
    /// Steam below this share of health (engine or cooling part).
    pub steam_below: f32,
    /// Smoke below this share of health (engine).
    pub smoke_below: f32,
}

fn landing_kinds() -> Vec<PartKind> {
    vec![PartKind::Tire, PartKind::Suspension]
}

impl DamageRules {
    /// Parses and validates the file.
    pub fn parse(text: &str) -> Result<Self, String> {
        let r: Self = ron::from_str(text).map_err(|e| e.to_string())?;
        if r.version != 1 {
            return Err(format!("unsupported version {}", r.version));
        }
        if !(r.threshold_ns >= 0.0 && r.per_ns > 0.0 && r.spread_m > 0.0) {
            return Err("threshold_ns ≥ 0, per_ns > 0 and spread_m > 0".into());
        }
        if !(r.debris_life_s > 0.0 && (0.0..=1.0).contains(&r.salvage_fraction)) {
            return Err("debris_life_s > 0 and salvage_fraction in 0..=1".into());
        }
        if !(r.smoke_below < r.steam_below && r.steam_below <= 1.0 && r.smoke_below > 0.0) {
            return Err("0 < smoke_below < steam_below ≤ 1".into());
        }
        if r.wreck_vital_count == 0 {
            return Err("wreck_vital_count must be at least 1".into());
        }
        if !(r.husk_life_s > 0.0 && r.loaner_after_s >= 0.0) {
            return Err("husk_life_s > 0 and loaner_after_s ≥ 0".into());
        }
        if !(r.spark_max_s > 0.0 && r.spark_speed_mps > 0.0 && r.spark_range_m > 0.0) {
            return Err("spark_max_s, spark_speed_mps and spark_range_m > 0".into());
        }
        Ok(r)
    }

    /// The compiled-in file.
    pub fn builtin() -> &'static Self {
        static R: OnceLock<DamageRules> = OnceLock::new();
        R.get_or_init(|| Self::parse(DAMAGE.1).expect("data/damage.ron"))
    }

    /// Damage from one contact of impulse `j`, N·s.
    pub fn damage(&self, j: f32) -> f32 {
        self.per_ns * (j - self.threshold_ns).max(0.0)
    }

    /// The share of a contact's damage a part `d` metres away takes.
    pub fn spread(&self, d: f32) -> f32 {
        (1.0 - d / self.spread_m).max(0.0)
    }

    /// Effect intensity for a contact (the agreed VFX rule): the impulse
    /// over the threshold per 10,000 N·s, 0 to 1.
    pub fn intensity(&self, j: f32) -> f32 {
        ((j - self.threshold_ns) / 10_000.0).clamp(0.0, 1.0)
    }

    /// The salvage a part of `kind` and `mass_kg` gives: (material, grams).
    pub fn salvage(&self, kind: PartKind, mass_kg: f32) -> Vec<(String, u32)> {
        let steel = [("mat.scrap_steel".to_string(), 1000.0)];
        let bill = self.bills.get(&kind).map_or(&steel[..], Vec::as_slice);
        bill.iter()
            .map(|(m, g_per_kg)| {
                let g = (g_per_kg * mass_kg * self.salvage_fraction).round() as u32;
                (m.clone(), g)
            })
            .filter(|(_, g)| *g > 0)
            .collect()
    }
}

/// A part took damage.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct PartDamaged {
    /// The vehicle.
    pub vehicle: Entity,
    /// The part entity.
    pub part: Entity,
    /// What the part is.
    pub kind: PartKind,
    /// Damage dealt.
    pub amount: f32,
    /// Health left.
    pub health: f32,
    /// The tick.
    pub tick: u32,
}

/// A part reached 0 health, or came off.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct PartBroken {
    /// The vehicle it belonged to.
    pub vehicle: Entity,
    /// The part entity.
    pub part: Entity,
    /// What the part is.
    pub kind: PartKind,
    /// It fell off (debris); otherwise it stopped working in place.
    pub detached: bool,
    /// The tick.
    pub tick: u32,
}

/// Why a vehicle was wrecked.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum WreckCause {
    /// The frame reached 0 health.
    Frame,
    /// This many vital parts were destroyed.
    Vital(u32),
}

/// A vehicle was wrecked.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct VehicleWrecked {
    /// The vehicle.
    pub vehicle: Entity,
    /// Why.
    pub cause: WreckCause,
    /// The tick.
    pub tick: u32,
}

/// A vehicle was wrecked, with what each of its parts lost (FATE-46, spec
/// 07a §5): the garage records it, and fate-meta's `record_wreck` takes the
/// same list. Written beside [`VehicleWrecked`].
#[derive(Message, Clone, Debug, PartialEq)]
pub struct WreckEvent {
    /// The vehicle entity (its `GarageId`, if any, names the garage vehicle).
    pub vehicle: Entity,
    /// Why.
    pub cause: WreckCause,
    /// Each mounted part by its mount anchor, and the condition it lost,
    /// 0 to 1000 (1000 = destroyed).
    pub part_damage: Vec<(String, u16)>,
    /// The tick.
    pub tick: u32,
}

/// When the player's next vehicle comes after a wreck, relative to the
/// spark (FATE-46; the owner's choice, in `data/damage.ron`).
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum LoanerMode {
    /// `loaner_after_s` after the wreck; a spark still flying ends then.
    #[default]
    Fixed,
    /// Only once the spark ends: it times out, is given up, or a machine it
    /// possessed lets go (the owner's rule, 2026-12-27). No minimum.
    AfterSpark,
}

/// What a wreck costs the player (FATE-46): set per mission
/// (`data/missions/*.ron`) and by scenes through [`WreckRespawn`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
pub enum WreckMode {
    /// A fresh copy of the vehicle after `loaner_after_s` (Mission 1, the
    /// tutorial; Phase 1 scenes).
    #[default]
    Free,
    /// The vehicle stays wrecked in the garage; the player gets the scrap
    /// loaner after `loaner_after_s` (Mission 2 on, every activity).
    Permanent,
}

/// On a vehicle entity: wrecked (the hook for FATE-46's permanent wrecks).
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct Wrecked {
    /// Why.
    pub cause: WreckCause,
    /// The tick it happened.
    pub tick: u32,
    /// The player has been given a fresh vehicle (Phase 1 respawn).
    pub respawned: bool,
}

/// On a part entity at 0 health.
#[derive(Component, Copy, Clone, Debug, PartialEq, Eq)]
pub struct Destroyed;

/// On a broken-off part: how long it has been debris.
#[derive(Component, Copy, Clone, Debug, PartialEq)]
pub struct Debris {
    /// Ticks since it came off.
    pub age_ticks: u32,
    /// What the part is and its mass, kg, for its salvage: kept here so the
    /// debris outlives its vehicle's husk (FATE-46).
    pub kind: PartKind,
    /// Mass, kg.
    pub mass: f32,
    /// In store mode, the store item of a part off one of the player's
    /// garage vehicles (FATE-136): its salvage is the store's.
    pub item: Option<u64>,
    /// In store mode, a part off a vehicle the player does not own
    /// (FATE-136 part 2): the world, its placement and its catalog object,
    /// claimed from the store.
    pub claim: Option<(u64, fate_meta::Placement, fate_meta::DebrisId)>,
}

/// Dent slots per part (spec 06b §10).
pub const DENT_SLOTS: usize = 8;

/// One dent: a part-local point pushed in.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Dent {
    /// Part-local centre, m.
    pub pos: Vec3,
    /// Depth, m.
    pub depth: f32,
}

/// Cosmetic dents on a panel: the render hook. The vertex shader pushes
/// vertices near each slot in by its depth; the newest dent overwrites the
/// oldest.
#[derive(Component, Copy, Clone, Debug, Default, PartialEq)]
pub struct DentMap {
    /// The slots.
    pub dents: [Dent; DENT_SLOTS],
    /// The slot the next dent goes into.
    pub next: u8,
}

impl DentMap {
    /// Records a dent.
    pub fn push(&mut self, d: Dent) {
        self.dents[self.next as usize % DENT_SLOTS] = d;
        self.next = ((self.next as usize + 1) % DENT_SLOTS) as u8;
    }
}

/// Deepest dent, m, reached when a hit takes a panel's whole health.
pub const MAX_DENT_M: f32 = 0.08;

/// The point of triangle `abc` nearest `p` (Ericson, *Real-Time Collision
/// Detection*, 5.1.5).
fn closest_on_triangle(p: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Vec3 {
    let (ab, ac, ap) = (b - a, c - a, p - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return a;
    }
    let bp = p - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return b;
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return a + ab * (d1 / (d1 - d3));
    }
    let cp = p - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return c;
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return a + ac * (d2 / (d2 - d6));
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6)));
    }
    let denom = 1.0 / (va + vb + vc);
    a + ab * (vb * denom) + ac * (vc * denom)
}

/// The point on the surface of `shapes` nearest `p`, in the shapes' frame
/// (a part's [`render_shapes`](fate_sim::vehicle::AssembledPart) are
/// part-local). FATE-122: dents are recorded here, on the panel's skin, not
/// at the contact point, which a hit spread from elsewhere puts up to about
/// a metre away. `p` itself when there is no surface.
pub fn project_to_surface(shapes: &[(fate_sim::Shape, Isometry)], p: Vec3) -> Vec3 {
    let mut best: Option<(f32, Vec3)> = None;
    let mut offer = |q: Vec3| {
        let d = q.distance_squared(p);
        if best.is_none_or(|(bd, _)| d < bd) {
            best = Some((d, q));
        }
    };
    for (shape, iso) in shapes {
        // Into the shape's frame and back, so a mesh's vertices are not
        // all moved.
        let local = iso.rot.inverse() * (p - iso.pos);
        let to = |q: Vec3| iso.rot * q + iso.pos;
        if let fate_sim::Shape::TriMesh { verts, idx } = shape {
            for t in idx {
                let v = |i: u32| verts[i as usize];
                offer(to(closest_on_triangle(local, v(t[0]), v(t[1]), v(t[2]))));
            }
        } else if let Some(m) = fate_world::MeshData::from_shape(shape) {
            let v = |i: u32| Vec3::from(m.positions[i as usize]);
            for t in m.indices.as_chunks::<3>().0 {
                offer(to(closest_on_triangle(local, v(t[0]), v(t[1]), v(t[2]))));
            }
        }
    }
    best.map_or(p, |(_, q)| q)
}

/// Looping effects running on a part entity (bits of [`LoopFx`]).
#[derive(Component, Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct LoopFx(pub u8);

impl LoopFx {
    const STEAM: u8 = 1;
    const SMOKE: u8 = 2;
    const FIRE: u8 = 4;
}

/// When the player's vehicle is wrecked, the player gets another at `camp`
/// after `loaner_after_s` and drives it: a fresh stock `vehicle` where
/// wrecks are [`WreckMode::Free`], the scrap loaner where they are
/// [`WreckMode::Permanent`] (FATE-46). Missions do their own respawn at the
/// last checkpoint (`mission::check_wreck`).
#[derive(Resource, Clone, Debug, PartialEq)]
pub struct WreckRespawn {
    /// Where the camp is (local coordinates).
    pub camp: Isometry,
    /// The stock vehicle id (free mode).
    pub vehicle: String,
    /// What a wreck costs.
    pub mode: WreckMode,
}

/// The damage systems, in `FixedPostUpdate`.
#[derive(bevy_ecs::schedule::SystemSet, Debug, Clone, PartialEq, Eq, Hash)]
pub struct DamagePost;

/// What damage needs per vehicle, worked out once from its parts.
#[derive(Clone, Debug, Default)]
struct VehicleInfo {
    /// Per part: falls off at 0 health.
    detaches: Vec<bool>,
    /// Per part: the wheel index of a tyre part.
    wheel: Vec<Option<usize>>,
    /// Vehicle-space height of the wheel centres, m.
    wheel_y: f32,
}

#[derive(Resource, Default)]
struct DamageCache(BTreeMap<Entity, VehicleInfo>);

/// Per vehicle: the ticks since its last underbody contact, and the frame's
/// vertical speed on the last tick, m/s.
#[derive(Resource, Default)]
struct Landings(BTreeMap<Entity, (u32, f32)>);

fn info(rules: &DamageRules, lib: &PartLibrary, entry: &vehicle::VehicleEntry) -> VehicleInfo {
    let a = &entry.assembly;
    let breakable = |i: usize| {
        let pt = &a.parts[i];
        let (Some(parent), Some(anchor)) = (pt.parent, pt.anchor.as_deref()) else {
            return false;
        };
        lib.part(&a.parts[parent].part_id)
            .and_then(|d| d.anchors.iter().find(|an| an.name == anchor))
            .and_then(|an| an.joint.as_ref())
            .is_some_and(|j| j.break_impulse.is_some())
    };
    let detaches = (0..a.parts.len())
        .map(|i| rules.detach_at_zero.contains(&a.parts[i].kind) && breakable(i))
        .collect();
    let mut wheel = vec![None; a.parts.len()];
    for (w, wr) in a.wheels.iter().enumerate() {
        wheel[wr.part] = Some(w);
    }
    let ys: Vec<f32> = a
        .wheels
        .iter()
        .map(|w| a.parts[w.part].pose_vs.pos.y)
        .collect();
    let wheel_y = if ys.is_empty() {
        f32::NEG_INFINITY
    } else {
        ys.iter().sum::<f32>() / ys.len() as f32
    };
    VehicleInfo {
        detaches,
        wheel,
        wheel_y,
    }
}

/// Registers the messages and schedules the damage systems in
/// `FixedPostUpdate`, before the floating-origin shift. Call after
/// [`vehicle::install`].
pub fn install(app: &mut App) {
    if app.world.contains_resource::<DamageRules>() {
        return;
    }
    app.world.insert_resource(DamageRules::builtin().clone());
    app.world.init_resource::<crate::debris::Unpriced>();
    app.world.init_resource::<DamageCache>();
    app.world.init_resource::<Landings>();
    app.world.init_resource::<Messages<PartDamaged>>();
    app.world.init_resource::<Messages<PartBroken>>();
    app.world.init_resource::<Messages<VehicleWrecked>>();
    app.world.init_resource::<Messages<WreckEvent>>();
    app.world
        .init_resource::<Messages<crate::weapons::HitEvent>>();
    vfx::install(app);
    audio::install(app);
    // The spark the alien escapes a wreck as (FATE-46).
    crate::spark::install(app);
    app.fixed.configure_sets(
        DamagePost
            .in_set(FixedPostUpdate)
            .before(crate::origin::floating_origin),
    );
    app.fixed.add_systems(
        (
            apply_damage,
            part_effects,
            check_wrecks,
            age_debris,
            respawn_wrecked,
            despawn_husks,
            bound_messages,
        )
            .chain()
            .in_set(DamagePost),
    );
}

/// The damage systems alone, in order, so a test can time them (the cost
/// budget is 0.05 ms per vehicle per tick). The app needs [`install`] first.
#[doc(hidden)]
pub fn timing_schedule() -> bevy_ecs::schedule::Schedule {
    let mut s = bevy_ecs::schedule::Schedule::default();
    s.add_systems((apply_damage, part_effects, check_wrecks, age_debris).chain());
    s
}

/// Keeps the HUD messages bounded when no client reads them (headless).
fn bound_messages(
    mut a: ResMut<Messages<PartDamaged>>,
    mut b: ResMut<Messages<PartBroken>>,
    mut c: ResMut<Messages<VehicleWrecked>>,
    mut d: ResMut<Messages<WreckEvent>>,
) {
    if d.len() > 4096 {
        d.update();
    }
    if a.len() > 4096 {
        a.update();
    }
    if b.len() > 4096 {
        b.update();
    }
    if c.len() > 4096 {
        c.update();
    }
}

/// In a networked client's world (FATE-57): part health and breakage come
/// from the server ([`set_part_state`]), and [`apply_damage`] does nothing.
/// Servers and solo play never add it.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ServerAuthority;

type PartStateParams = (
    Commands<'static, 'static>,
    ResMut<'static, Physics>,
    ResMut<'static, Vehicles>,
    Query<'static, 'static, &'static mut PartHealth>,
    Query<'static, 'static, (&'static mut SimBody, &'static mut BodyShapes)>,
);

/// Sets part `part` of `vehicle` to the server's state (FATE-57): health as a
/// share of its maximum, and whether it is still attached. A part reaching 0
/// is destroyed; one the server reports off comes off here the same way.
/// Returns whether the vehicle's structure changed (a part came off).
pub fn set_part_state(
    world: &mut World,
    vehicle: Entity,
    part: usize,
    health: f32,
    attached: bool,
) -> bool {
    let mut state: bevy_ecs::system::SystemState<PartStateParams> =
        bevy_ecs::system::SystemState::new(world);
    let mut detached = false;
    {
        let Ok((mut commands, mut p, mut vs, mut healths, mut bodies)) = state.get_mut(world)
        else {
            return false;
        };
        let Some(entry) = vs.0.iter_mut().find(|v| v.entity == vehicle) else {
            return false;
        };
        if part >= entry.assembly.parts.len() {
            return false;
        }
        let e = entry.parts[part];
        if let Ok(mut h) = healths.get_mut(e) {
            let was = h.current;
            h.current = (health.clamp(0.0, 1.0) * h.max).max(0.0);
            entry.assembly.parts[part].health = h.current;
            if h.current <= 0.0 && was > 0.0 {
                commands.entity(e).insert(Destroyed);
            }
        }
        if !attached && entry.assembly.parts[part].attached {
            if let Some(j) = entry.assembly.parts[part].joint
                && p.world.joint_exists(j)
            {
                p.world.remove_joint(j);
            }
            if p.world.body_exists(entry.assembly.parts[part].body) {
                vehicle::detach_part(&mut commands, &mut p.world, entry, part, &mut bodies);
            } else {
                entry.assembly.parts[part].attached = false;
                commands
                    .entity(e)
                    .remove::<crate::vehicle::PartOf>()
                    .insert(DebrisOf(entry.entity));
            }
            detached = true;
        }
    }
    state.apply(world);
    detached
}

/// Contacts → part damage, dents, sparks, and breaking off parts at 0.
#[allow(clippy::too_many_arguments)]
fn apply_damage(
    mut commands: Commands,
    rules: Res<DamageRules>,
    tick: Res<Tick>,
    mut p: ResMut<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    mut cache: ResMut<DamageCache>,
    mut landings: ResMut<Landings>,
    mut health: Query<(&mut PartHealth, Option<&mut DentMap>)>,
    mut bodies: Query<(&mut SimBody, &mut BodyShapes)>,
    mut damaged: MessageWriter<PartDamaged>,
    mut broken: MessageWriter<PartBroken>,
    mut vfx_out: Present<VfxEvent>,
    mut audio_out: Present<AudioEvent>,
    mut weapon_hits: MessageReader<crate::weapons::HitEvent>,
    chips: (
        Option<Res<crate::ability_systems::Aliens>>,
        Query<&crate::vehicle::DriverInput>,
        Option<Res<ServerAuthority>>,
    ),
) {
    // A networked client's world takes damage from the server only
    // (FATE-57): its own rounds and contacts change nothing here.
    if chips.2.is_some() {
        weapon_hits.read().for_each(drop);
        return;
    }
    // Weapon hits (FATE-49): the damage is final (falloff, armour and
    // resistance already applied); it lands on the part as contact damage
    // does, so parts break off and vehicles wreck the same way.
    let mut hits_by: BTreeMap<Entity, Vec<(usize, f32)>> = BTreeMap::new();
    let (aliens, drivers, _) = chips;
    for h in weapon_hits.read() {
        // Integrity (FATE-53, 07a §12): the driven vehicle of an alien with
        // chips takes stat × 0.25% less, up to 25%.
        let damage = match drivers
            .get(h.target_vehicle)
            .ok()
            .and_then(|d| crate::ability_systems::chips_of(aliens.as_deref(), d.0))
        {
            Some(t) => crate::abilities::resisted(h.damage, &t),
            None => h.damage,
        };
        hits_by
            .entry(h.target_vehicle)
            .or_default()
            .push((h.part, damage));
    }
    let Some(mut vehicles) = vehicles else { return };
    let tick = tick.0;
    let hits: Vec<_> = p
        .events
        .iter()
        .filter_map(|e| match e {
            PhysicsEvent::Contact {
                a,
                b,
                impulse,
                point,
            } if *impulse > rules.threshold_ns => Some((*a, *b, *impulse, *point)),
            _ => None,
        })
        .collect();
    let lib = crate::garage::library();
    for entry in vehicles.0.iter_mut() {
        let info = cache
            .0
            .entry(entry.entity)
            .or_insert_with(|| info(&rules, lib, entry))
            .clone();
        let n = entry.assembly.parts.len();
        let mut dmg = vec![0.0f32; n];
        for &(part, d) in hits_by.get(&entry.entity).into_iter().flatten() {
            if part < n && entry.assembly.parts[part].attached {
                dmg[part] += d;
            }
        }
        let mut dents: Vec<(usize, Vec3, f32)> = Vec::new();
        {
            let a = &entry.assembly;
            let Some(frame) = a.parts.iter().find(|pt| pt.kind == PartKind::Frame) else {
                continue;
            };
            if !p.world.body_exists(frame.body) {
                continue;
            }
            let fs = p.world.body_state(frame.body);
            let mut underbody_j = 0.0;
            for &(ca, cb, j, point) in &hits {
                let Some(struck) = a.parts.iter().position(|pt| {
                    pt.attached && (pt.colliders.contains(&ca) || pt.colliders.contains(&cb))
                }) else {
                    continue;
                };
                let d = rules.damage(j);
                // The contact in the frame's rest (vehicle) space.
                let local = fs.rot.inverse() * (point - fs.pos);
                let pvs = frame.pose_vs.pos + frame.pose_vs.rot * local;
                if pvs.y < info.wheel_y {
                    underbody_j += j;
                }
                // A tyre's rim backstop reports its contacts (FATE-113) only
                // to mark a landing: a tyre striking a kerb takes no direct
                // damage, and spreads none.
                if a.parts[struck].kind == PartKind::Tire {
                    continue;
                }
                for (i, pt) in a.parts.iter().enumerate() {
                    if !pt.attached {
                        continue;
                    }
                    let take = if i == struck {
                        d
                    } else {
                        d * rules.spread(pt.pose_vs.pos.distance(pvs))
                    };
                    if take > 0.0 {
                        dmg[i] += take;
                        if pt.kind == PartKind::Panel {
                            // On the panel's skin, not at the contact
                            // (FATE-122): a spread hit lands up to about a
                            // metre away.
                            let at = pt.pose_vs.rot.inverse() * (pvs - pt.pose_vs.pos);
                            dents.push((i, project_to_surface(&pt.render_shapes, at), take));
                        }
                    }
                }
                vfx_out.write(VfxEvent {
                    kind: VfxKind::Sparks,
                    pos: point,
                    normal: Vec3::Y,
                    intensity: rules.intensity(j),
                    attach: None,
                    tick,
                });
            }
            // A landing (the underbody or a tyre's rim bottoming out): every
            // part of a `landing_kinds` kind (tyres, suspension and, since
            // FATE-46, the frame) takes a share of its health set by the
            // height the vehicle fell from, v² / 2g at the downward speed just
            // before it (FATE-113).
            // The contacts of one landing split between colliders, substeps
            // and the tyre springs differently with every centimetre of
            // offset; the speed it lands at does not.
            let gap = (rules.landing_gap_s / p.cfg.dt).ceil() as u32;
            let land = landings.0.entry(entry.entity).or_insert((u32::MAX, 0.0));
            if underbody_j > 0.0 {
                if land.0 > gap {
                    let v = (-land.1).max(0.0);
                    let h = v * v / (2.0 * 9.81);
                    let share = (h - rules.landing_safe_m).max(0.0)
                        / (rules.landing_destroy_m - rules.landing_safe_m).max(0.01)
                        * rules.underbody_share;
                    for (i, pt) in a.parts.iter().enumerate() {
                        if pt.attached && rules.landing_kinds.contains(&pt.kind) {
                            dmg[i] += share * pt.max_health;
                        }
                    }
                }
                land.0 = 0;
            } else {
                land.0 = land.0.saturating_add(1);
            }
            land.1 = fs.lin_vel.y;
        }
        let mut detach = Vec::new();
        for (i, &amount) in dmg.iter().enumerate() {
            if amount <= 0.0 {
                continue;
            }
            let e = entry.parts[i];
            let Ok((mut h, dent_map)) = health.get_mut(e) else {
                continue;
            };
            if h.current <= 0.0 {
                continue;
            }
            h.current = (h.current - amount).max(0.0);
            let left = h.current;
            let max = h.max.max(1e-3);
            entry.assembly.parts[i].health = left;
            let kind = entry.assembly.parts[i].kind;
            damaged.write(PartDamaged {
                vehicle: entry.entity,
                part: e,
                kind,
                amount,
                health: left,
                tick,
            });
            if let Some(mut m) = dent_map {
                for &(_, at, take) in dents.iter().filter(|(k, _, _)| *k == i) {
                    m.push(Dent {
                        pos: at,
                        depth: (take / max).min(1.0) * MAX_DENT_M,
                    });
                }
            } else if kind == PartKind::Panel {
                let mut m = DentMap::default();
                for &(_, at, take) in dents.iter().filter(|(k, _, _)| *k == i) {
                    m.push(Dent {
                        pos: at,
                        depth: (take / max).min(1.0) * MAX_DENT_M,
                    });
                }
                commands.entity(e).insert(m);
            }
            if left > 0.0 {
                continue;
            }
            commands.entity(e).insert(Destroyed);
            let pos = p.world.body_state(entry.assembly.parts[i].body).pos;
            audio_out.write(AudioEvent {
                kind: AudioEventKind::PartBreak,
                pos,
                intensity: 1.0,
                tick,
            });
            if info.detaches[i] && entry.assembly.parts[i].attached {
                detach.push(i);
            } else {
                // Stops working in place; [`part_effects`] applies what that means.
                broken.write(PartBroken {
                    vehicle: entry.entity,
                    part: e,
                    kind,
                    detached: false,
                    tick,
                });
                if let Some(w) = info.wheel[i]
                    && let Some(t) = entry.tires.get_mut(w)
                {
                    t.state.punctured = true;
                }
            }
        }
        for i in detach {
            if !entry.assembly.parts[i].attached {
                continue;
            }
            if let Some(j) = entry.assembly.parts[i].joint
                && p.world.joint_exists(j)
            {
                p.world.remove_joint(j);
            }
            vehicle::detach_part(&mut commands, &mut p.world, entry, i, &mut bodies);
        }
    }
}

/// Destroyed parts → what the vehicle loses, and the looping smoke, steam
/// and fire on damaged engines, cooling parts and batteries.
fn part_effects(
    rules: Res<DamageRules>,
    tick: Res<Tick>,
    p: Res<Physics>,
    vehicles: Option<ResMut<Vehicles>>,
    mut q: Query<(&PartHealth, Option<&mut LoopFx>)>,
    mut commands: Commands,
    mut vfx_out: Present<VfxEvent>,
) {
    let Some(mut vehicles) = vehicles else { return };
    for entry in vehicles.0.iter_mut() {
        let mut fx = vehicle::PartEffects::default();
        let has_cooling = entry
            .assembly
            .parts
            .iter()
            .any(|pt| pt.attached && pt.kind == PartKind::Cooling);
        for (i, pt) in entry.assembly.parts.iter().enumerate() {
            if !pt.attached {
                continue;
            }
            let e = entry.parts[i];
            let Ok((h, loops)) = q.get_mut(e) else {
                continue;
            };
            let frac = h.current / h.max.max(1e-3);
            let dead = h.current <= 0.0;
            match pt.kind {
                PartKind::Engine => fx.engine_dead |= dead,
                PartKind::Transmission => fx.gear_stuck |= dead,
                PartKind::Battery => fx.no_ability_energy |= dead,
                _ => {}
            }
            // Which loops this part should run now.
            let want = match pt.kind {
                PartKind::Engine => {
                    let steam = !has_cooling && frac < rules.steam_below;
                    (if steam { LoopFx::STEAM } else { 0 })
                        | (if frac < rules.smoke_below {
                            LoopFx::SMOKE
                        } else {
                            0
                        })
                        | (if dead { LoopFx::FIRE } else { 0 })
                }
                PartKind::Cooling if frac < rules.steam_below => LoopFx::STEAM,
                PartKind::Battery if dead => LoopFx::FIRE,
                _ => 0,
            };
            let have = loops.as_ref().map_or(0, |l| l.0);
            if want == have {
                continue;
            }
            let pos = if p.world.body_exists(pt.body) {
                p.world.body_state(pt.body).pos
            } else if p.world.body_exists(entry.assembly.root) {
                p.world.body_state(entry.assembly.root).pos
            } else {
                continue;
            };
            let ev = |kind, intensity| VfxEvent {
                kind,
                pos,
                normal: Vec3::Y,
                intensity,
                attach: Some(e),
                tick: tick.0,
            };
            // A loop that should stop (a repair) ends them all, then the
            // rest restart; otherwise only the new ones start.
            let stopping = have & !want != 0;
            if stopping {
                vfx_out.write(ev(VfxKind::Stop, 0.0));
            }
            let start = if stopping { want } else { want & !have };
            for (bit, kind) in [
                (LoopFx::STEAM, VfxKind::RadiatorSteam),
                (LoopFx::SMOKE, VfxKind::EngineSmoke),
                (LoopFx::FIRE, VfxKind::Fire),
            ] {
                if start & bit != 0 {
                    vfx_out.write(ev(kind, (1.0 - frac).clamp(0.0, 1.0)));
                }
            }
            match loops {
                Some(mut l) => l.0 = want,
                None => {
                    commands.entity(e).insert(LoopFx(want));
                }
            }
        }
        entry.effects = fx;
    }
}

/// The frame at 0, or enough vital parts destroyed → [`Wrecked`].
#[allow(clippy::too_many_arguments)]
fn check_wrecks(
    mut commands: Commands,
    rules: Res<DamageRules>,
    tick: Res<Tick>,
    p: Res<Physics>,
    vehicles: Option<Res<Vehicles>>,
    health: Query<&PartHealth>,
    wrecked: Query<(), With<Wrecked>>,
    mut out: MessageWriter<VehicleWrecked>,
    mut wreck_out: MessageWriter<WreckEvent>,
    mut vfx_out: Present<VfxEvent>,
    mut audio_out: Present<AudioEvent>,
) {
    let Some(vehicles) = vehicles else { return };
    for entry in &vehicles.0 {
        if wrecked.contains(entry.entity) {
            continue;
        }
        let a = &entry.assembly;
        let hp = |i: usize| health.get(entry.parts[i]).map_or(1.0, |h| h.current);
        let frame = a.parts.iter().position(|pt| pt.kind == PartKind::Frame);
        let vital = (0..a.parts.len())
            .filter(|&i| rules.vital.contains(&a.parts[i].kind) && hp(i) <= 0.0)
            .count() as u32;
        let cause = if frame.is_some_and(|f| hp(f) <= 0.0) {
            WreckCause::Frame
        } else if vital >= rules.wreck_vital_count {
            WreckCause::Vital(vital)
        } else {
            continue;
        };
        commands.entity(entry.entity).insert(Wrecked {
            cause,
            tick: tick.0,
            respawned: false,
        });
        out.write(VehicleWrecked {
            vehicle: entry.entity,
            cause,
            tick: tick.0,
        });
        // What each mounted part lost: 1000 × (1 − health / max).
        let part_damage = a
            .parts
            .iter()
            .zip(&entry.parts)
            .filter_map(|(pt, pe)| {
                let anchor = pt.anchor.clone()?;
                let h = health.get(*pe).ok()?;
                let lost = if h.max > 0.0 {
                    (1.0 - (h.current / h.max).clamp(0.0, 1.0)) * 1000.0
                } else {
                    0.0
                };
                Some((anchor, lost.round() as u16))
            })
            .collect();
        wreck_out.write(WreckEvent {
            vehicle: entry.entity,
            cause,
            part_damage,
            tick: tick.0,
        });
        let (pos, attach) = frame.map_or((Vec3::ZERO, None), |f| {
            (
                p.world.body_state(a.parts[f].body).pos,
                Some(entry.parts[f]),
            )
        });
        for (kind, attach) in [(VfxKind::Explosion, None), (VfxKind::Wreck, attach)] {
            vfx_out.write(VfxEvent {
                kind,
                pos,
                normal: Vec3::Y,
                intensity: 1.0,
                attach,
                tick: tick.0,
            });
        }
        audio_out.write(AudioEvent {
            kind: AudioEventKind::Impact,
            pos,
            intensity: 1.0e5,
            tick: tick.0,
        });
    }
}

/// New debris → [`PartBroken`] and a `PartBreak` effect; old debris →
/// salvage pickups.
#[allow(clippy::too_many_arguments)]
fn age_debris(
    mut commands: Commands,
    rules: Res<DamageRules>,
    tick: Res<Tick>,
    mut p: ResMut<Physics>,
    vehicles: Option<Res<Vehicles>>,
    mut q: Query<(Entity, &DebrisOf, &SimBody, &PartSlot, Option<&mut Debris>)>,
    mut broken: MessageWriter<PartBroken>,
    mut vfx_out: Present<VfxEvent>,
    owned: Query<(&crate::garage::Fitted, &crate::garage::GarageId)>,
    placed: Query<&crate::debris::Placed>,
    mut dctx: crate::debris::DebrisCtx,
) {
    let Some(vehicles) = vehicles else { return };
    let store_on = dctx.store_on();
    let life = (rules.debris_life_s * fate_core::TICK_HZ as f32).round() as u32;
    let scav = crate::items::ScavengeRules::builtin();
    let mut done = Vec::new();
    for (e, of, body, slot, debris) in q.iter_mut() {
        let entry = vehicles.0.iter().find(|v| v.entity == of.0);
        match debris {
            None => {
                let Some(entry) = entry else { continue };
                let pt = &entry.assembly.parts[slot.index];
                // The player's own part (store mode): its store item.
                let item = store_on
                    .then(|| {
                        let (fitted, _) = owned.get(of.0).ok()?;
                        let id = fitted.0.get(pt.anchor.as_deref()?)?.instance_id;
                        (id != 0).then_some(id)
                    })
                    .flatten();
                // A vehicle the player does not own: the store's claim.
                let claim = (store_on && item.is_none() && owned.get(of.0).is_err())
                    .then(|| {
                        let at = *placed.get(of.0).ok()?;
                        let placement = at.piece(slot.index, fate_meta::DebrisClass::VehiclePart);
                        let object = crate::debris::claimable(placement, &slot.part_id)?;
                        Some((dctx.world(at), placement, object))
                    })
                    .flatten();
                commands.entity(e).insert(Debris {
                    age_ticks: 0,
                    kind: pt.kind,
                    mass: pt.mass,
                    item,
                    claim,
                });
                broken.write(PartBroken {
                    vehicle: of.0,
                    part: e,
                    kind: pt.kind,
                    detached: true,
                    tick: tick.0,
                });
                if p.world.body_exists(body.0) {
                    vfx_out.write(VfxEvent {
                        kind: VfxKind::PartBreak,
                        pos: p.world.body_state(body.0).pos,
                        normal: Vec3::Y,
                        intensity: 1.0,
                        attach: None,
                        tick: tick.0,
                    });
                }
            }
            Some(mut d) => {
                d.age_ticks += 1;
                if d.age_ticks >= life {
                    done.push((e, body.0, d.kind, d.mass, d.item, d.claim));
                }
            }
        }
    }
    for (e, b, kind, mass, item, claim) in done {
        if !p.world.body_exists(b) {
            commands.entity(e).despawn();
            continue;
        }
        let pos = p.world.body_state(b).pos;
        p.world.remove_body(b);
        commands.entity(e).despawn();
        // Store mode, the player's own part: one pickup the store salvages.
        if let Some(item) = item {
            crate::scavenge::spawn_contents_at(
                &mut p.world,
                &mut commands,
                crate::scavenge::PickupContents::Salvage {
                    item,
                    preview: rules.salvage(kind, mass),
                },
                pos,
                scav,
            );
            continue;
        }
        // Store mode, a vehicle the player does not own: one pickup the
        // store claims (FATE-136 part 2).
        if let Some((world, placement, object)) = claim {
            crate::scavenge::spawn_contents_at(
                &mut p.world,
                &mut commands,
                crate::scavenge::PickupContents::Debris {
                    world,
                    placement,
                    object,
                    preview: crate::debris::preview(object),
                },
                pos,
                scav,
            );
            continue;
        }
        // Store mode, and the store cannot price it (a part with no store
        // item, an object outside the catalog or the grid): nothing.
        if store_on {
            dctx.unpriced(&format!("{kind:?}, {mass} kg"));
            continue;
        }
        for (k, (material, grams)) in rules.salvage(kind, mass).into_iter().enumerate() {
            // Side by side, so they do not overlap.
            let at = pos + Vec3::new(0.6 * k as f32, 0.0, 0.0);
            crate::scavenge::spawn_pickup_at(
                &mut p.world,
                &mut commands,
                &material,
                grams,
                at,
                scav,
            );
        }
    }
}

/// The scrap loaner at `at` (FATE-46: the player's next vehicle after a
/// permanent wreck).
pub fn spawn_loaner(world: &mut World, at: Isometry) -> Option<Entity> {
    let rules = crate::garage::GarageRules::builtin();
    let loadout = rules.loaner.loadout(crate::garage::library()).ok()?;
    crate::garage::spawn_loadout(world, &loadout, crate::garage::Selected::Loaner, at).ok()
}

/// The player's wrecked vehicle is replaced at camp ([`WreckRespawn`]).
fn respawn_wrecked(world: &mut World) {
    let Some(rs) = world.get_resource::<WreckRespawn>().cloned() else {
        return;
    };
    let tick = world.resource::<Tick>().0;
    let after =
        (world.resource::<DamageRules>().loaner_after_s * fate_core::TICK_HZ as f32).round() as u32;
    let mode = world.resource::<DamageRules>().loaner_mode;
    let candidates: Vec<(Entity, u32, DriverInput)> = world
        .query::<(Entity, &Wrecked, &DriverInput)>()
        .iter(world)
        .filter(|(_, w, _)| !w.respawned)
        .map(|(e, w, d)| (e, w.tick, *d))
        .collect();
    // The spark (FATE-46). AfterSpark: the next vehicle comes once the spark
    // from this wreck has ended (and the player is back in the wreck: a
    // machine it possessed has let go). Fixed: it comes `loaner_after_s`
    // after the wreck, and a spark still flying ends.
    let mut due = Vec::new();
    for (wreck, at, driver) in candidates {
        let (flying, ended) = world
            .get_resource::<crate::spark::SparkState>()
            .map_or((false, None), |s| {
                (s.flying_from(wreck), s.ended_from(wreck))
            });
        match mode {
            LoanerMode::AfterSpark => {
                if flying || ended.is_none() {
                    continue;
                }
            }
            LoanerMode::Fixed => {
                if tick < at + after {
                    continue;
                }
                if flying {
                    crate::spark::end(world, driver.0, crate::spark::SparkEnd::Replaced);
                }
            }
        }
        due.push((wreck, driver));
    }
    for (wreck, driver) in due {
        let fresh = match rs.mode {
            WreckMode::Free => {
                let Ok(def) = crate::content::vehicle(&rs.vehicle) else {
                    continue;
                };
                vehicle::spawn_vehicle_in(world, &def, crate::garage::library(), rs.camp).ok()
            }
            WreckMode::Permanent => spawn_loaner(world, rs.camp),
        };
        let Some(fresh) = fresh else { continue };
        world.entity_mut(wreck).remove::<DriverInput>();
        if let Some(mut w) = world.get_mut::<Wrecked>(wreck) {
            w.respawned = true;
        }
        world.entity_mut(fresh).insert(driver);
        // The player's home vehicle is the new one (missions find the
        // player through it), and so is the host if they were driving.
        if let Some(mut possession) = world.get_resource_mut::<crate::possess::Possession>() {
            for pos in possession.players_mut() {
                if pos.home == wreck {
                    pos.home = fresh;
                }
                if pos.host == wreck {
                    pos.host = fresh;
                }
            }
        }
        // The scavenging player follows the new chassis.
        let root = world
            .resource::<Vehicles>()
            .0
            .iter()
            .find(|v| v.entity == fresh)
            .map(|v| v.assembly.root);
        if let Some(root) = root {
            crate::scavenge::follow(world, driver.0, root);
        }
    }
}

/// Wrecks older than `husk_life_s` leave the world (FATE-46). Their fallen
/// parts stay debris and still turn into salvage.
fn despawn_husks(world: &mut World) {
    let tick = world.resource::<Tick>().0;
    let life =
        (world.resource::<DamageRules>().husk_life_s * fate_core::TICK_HZ as f32).round() as u32;
    let old: Vec<Entity> = world
        .query::<(Entity, &Wrecked)>()
        .iter(world)
        .filter(|(_, w)| tick >= w.tick.saturating_add(life))
        .map(|(e, _)| e)
        .collect();
    for e in old {
        vehicle::despawn_vehicle(world, e);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtin_parses_and_the_formula_matches_the_spec() {
        let r = DamageRules::builtin();
        assert_eq!(r.damage(1_000.0), 0.0);
        // 06b §10 worked example: 4,000 N·s does 50.
        assert!((r.damage(4_000.0) - 50.0).abs() < 1e-3);
        assert!((r.spread(1.0) - 0.5).abs() < 1e-6);
        assert_eq!(r.spread(3.0), 0.0);
        assert_eq!(r.intensity(11_500.0), 1.0);
        // A 25 kg panel: 30% of 21.25 kg steel, 2.5 kg glass, 1.25 kg polymer.
        let s = r.salvage(PartKind::Panel, 25.0);
        assert_eq!(s[0], ("mat.scrap_steel".into(), 6375));
        assert_eq!(s.len(), 3);
    }

    #[test]
    fn dents_wrap_after_eight() {
        let mut m = DentMap::default();
        for i in 0..10 {
            m.push(Dent {
                pos: Vec3::X * i as f32,
                depth: 0.01,
            });
        }
        assert_eq!(m.dents[0].pos.x, 8.0);
        assert_eq!(m.dents[1].pos.x, 9.0);
        assert_eq!(m.next, 2);
    }
}
