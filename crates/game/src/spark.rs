//! The spark (FATE-46, spec 07a §5): when the player's vehicle is wrecked,
//! the alien escapes it as a spark. The player steers it (it flies along
//! the aim at up to `spark_speed_mps`, scaled by the throttle) for up to
//! `spark_max_s`. Every machine or vehicle it can possess within
//! `spark_range_m` is highlighted; holding Possess on the nearest takes it
//! over ([`crate::possess::take_over`]). Holding Interact gives up.
//!
//! The spark ends on a possession, on giving up, on timing out, or when the
//! player's next vehicle arrives ([`crate::damage::LoanerMode::Fixed`]).
//! Damage's respawn reads [`SparkState`] to time that next vehicle.
//!
//! The spark has no body: it is a point the clients draw and follow
//! ([`SparkState::flying`]). All numbers are in `data/damage.ron`.

use std::collections::{BTreeMap, BTreeSet};
use std::ops::Deref;

use bevy_ecs::prelude::*;
use fate_core::presentation;
use fate_core::vfx::{VfxEvent, VfxKind};
use fate_core::{App, CurrentInputs, FixedUpdate, Tick, Vec3};
use fate_sim::PhysicsWorld;

use crate::damage::{DamageRules, Wrecked};
use crate::physics::Physics;
use crate::possess::{BUTTON_POSSESS, Possessable, PossessionRules};
use crate::scavenge::BUTTON_INTERACT;
use crate::vehicle::{DriverInput, Vehicles};

/// How a spark ended.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum SparkEnd {
    /// It took over a vehicle or machine.
    Possessed(Entity),
    /// The player held Interact.
    GaveUp,
    /// It ran out of time.
    TimedOut,
    /// The next vehicle arrived first ([`crate::damage::LoanerMode::Fixed`]).
    Replaced,
}

/// A spark in flight.
#[derive(Clone, Debug, PartialEq)]
pub struct Spark {
    /// The wreck it left.
    pub wreck: Entity,
    /// Where it is (floating-origin local), m.
    pub pos: Vec3,
    /// Its velocity this tick, m/s.
    pub vel: Vec3,
    /// The tick it appeared.
    pub born: u32,
    /// The tick it times out.
    pub until: u32,
    /// What it can possess now, nearest first.
    pub highlights: Vec<Entity>,
    /// Ticks Possess has been held on the nearest.
    pub hold_ticks: u32,
    /// Possess must be released before a hold counts (held when it began).
    pub needs_release: bool,
}

/// One player's spark, and how the last one ended.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PlayerSpark {
    /// The spark in flight, if any.
    pub flying: Option<Spark>,
    /// The last spark: (its wreck, the tick it ended, how).
    pub ended: Option<(Entity, u32, SparkEnd)>,
    /// Wrecks a spark has already left (one spark per wreck).
    pub escaped: Vec<Entity>,
}

/// Every player's spark, by slot. It dereferences to the spark of the player
/// in slot 0, the only one in story missions and in the clients.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct SparkState(BTreeMap<usize, PlayerSpark>);

impl Deref for SparkState {
    type Target = PlayerSpark;
    fn deref(&self) -> &PlayerSpark {
        self.of(0)
    }
}

impl SparkState {
    /// The spark of the player in `slot`.
    pub fn of(&self, slot: usize) -> &PlayerSpark {
        static NONE: PlayerSpark = PlayerSpark {
            flying: None,
            ended: None,
            escaped: Vec::new(),
        };
        self.0.get(&slot).unwrap_or(&NONE)
    }

    fn of_mut(&mut self, slot: usize) -> &mut PlayerSpark {
        self.0.entry(slot).or_default()
    }

    /// Whether the spark from `wreck` is still flying.
    pub fn flying_from(&self, wreck: Entity) -> bool {
        self.0
            .values()
            .filter_map(|p| p.flying.as_ref())
            .any(|s| s.wreck == wreck)
    }

    /// When the spark from `wreck` ended, if it has.
    pub fn ended_from(&self, wreck: Entity) -> Option<(u32, SparkEnd)> {
        self.0
            .values()
            .filter_map(|p| p.ended)
            .find(|(w, _, _)| *w == wreck)
            .map(|(_, t, how)| (t, how))
    }
}

/// Whether player `slot`'s spark is flying (its possession stands down
/// meanwhile).
pub fn flying(world: &World, slot: usize) -> bool {
    world
        .get_resource::<SparkState>()
        .is_some_and(|s| s.of(slot).flying.is_some())
}

/// Ends player `slot`'s spark, if it flies, with `how`.
pub fn end(world: &mut World, slot: usize, how: SparkEnd) {
    let tick = world.resource::<Tick>().0;
    let Some(mut all) = world.get_resource_mut::<SparkState>() else {
        return;
    };
    let st = all.of_mut(slot);
    if let Some(s) = st.flying.take() {
        let (pos, wreck) = (s.pos, s.wreck);
        st.ended = Some((wreck, tick, how));
        vfx(world, VfxKind::Stop, pos, Vec3::Y, 0.0, Some(wreck));
    }
}

/// Sends an effect. A looping one needs `attach`: its Stop finds it by that.
fn vfx(
    world: &mut World,
    kind: VfxKind,
    pos: Vec3,
    normal: Vec3,
    intensity: f32,
    attach: Option<Entity>,
) {
    let tick = world.resource::<Tick>().0;
    presentation::send(
        world,
        VfxEvent {
            kind,
            pos,
            normal,
            intensity,
            attach,
            tick,
        },
    );
}

/// Player `slot`'s newly wrecked vehicle: wrecked, still with the driver, and
/// not escaped from yet.
fn new_wreck(world: &mut World, slot: usize) -> Option<(Entity, Vec3)> {
    let escaped = world.resource::<SparkState>().of(slot).escaped.clone();
    let e = world
        .query::<(Entity, &Wrecked, &DriverInput)>()
        .iter(world)
        .filter(|(e, w, d)| d.0 == slot && !w.respawned && !escaped.contains(e))
        .map(|(e, _, _)| e)
        .min()?;
    let root = world
        .get_resource::<Vehicles>()?
        .0
        .iter()
        .find(|v| v.entity == e)?
        .assembly
        .root;
    let p = world.resource::<Physics>();
    p.world
        .body_exists(root)
        .then(|| (e, p.world.body_state(root).pos + Vec3::new(0.0, 1.5, 0.0)))
}

/// Starts, steers and ends every player's spark. Runs before the physics
/// step.
fn fly(world: &mut World) {
    // Whoever flies, and whoever sits in a wreck.
    let mut slots: BTreeSet<usize> = world
        .query_filtered::<&DriverInput, With<Wrecked>>()
        .iter(world)
        .map(|d| d.0)
        .collect();
    let st = world.resource::<SparkState>();
    slots.extend(
        st.0.iter()
            .filter(|(_, p)| p.flying.is_some())
            .map(|(s, _)| *s),
    );
    for slot in slots {
        fly_one(world, slot);
    }
}

fn fly_one(world: &mut World, slot: usize) {
    let tick = world.resource::<Tick>().0;
    let rules = DamageRules::builtin();
    let dt = world.resource::<Physics>().cfg.dt;
    let input = world
        .get_resource::<CurrentInputs>()
        .map(|i| i.slot(slot))
        .unwrap_or_default();
    let possess_held = input.buttons & BUTTON_POSSESS != 0;
    if !flying(world, slot) {
        let Some((wreck, pos)) = new_wreck(world, slot) else {
            return;
        };
        let until = tick + (rules.spark_max_s * fate_core::TICK_HZ as f32).round() as u32;
        let mut all = world.resource_mut::<SparkState>();
        let st = all.of_mut(slot);
        st.escaped.push(wreck);
        st.flying = Some(Spark {
            wreck,
            pos,
            vel: Vec3::ZERO,
            born: tick,
            until,
            highlights: Vec::new(),
            hold_ticks: 0,
            needs_release: possess_held,
        });
        vfx(
            world,
            VfxKind::PossessSiphon,
            pos,
            Vec3::Y,
            1.0,
            Some(wreck),
        );
    }
    let Some(mut s) = world.resource::<SparkState>().of(slot).flying.clone() else {
        return;
    };
    if tick >= s.until {
        end(world, slot, SparkEnd::TimedOut);
        return;
    }
    if input.buttons & BUTTON_INTERACT != 0 {
        end(world, slot, SparkEnd::GaveUp);
        return;
    }
    // Steer: along the aim, as fast as the throttle says.
    let dir = crate::weapons::aim_dir(input.aim_yaw, input.aim_pitch);
    let speed = rules.spark_speed_mps * input.throttle_f32().clamp(0.0, 1.0);
    s.vel = dir * speed;
    s.pos += s.vel * dt;
    // What it can possess: in range, not a wreck, nearest first.
    let taken = crate::possess::taken(world, slot);
    let mut near: Vec<(f32, Entity)> = {
        let p = world.resource::<Physics>();
        world
            .iter_entities()
            .filter_map(|e| {
                let poss = e.get::<Possessable>()?;
                if e.contains::<Wrecked>() || e.id() == s.wreck || taken.contains(&e.id()) {
                    return None;
                }
                if !p.world.body_exists(poss.body) {
                    return None;
                }
                let d = p.world.body_state(poss.body).pos.distance(s.pos);
                (d <= rules.spark_range_m).then_some((d, e.id()))
            })
            .collect()
    };
    near.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    s.highlights = near.into_iter().map(|(_, e)| e).collect();
    // Hold Possess on the nearest to take it over.
    if !possess_held {
        s.needs_release = false;
    }
    let charging = possess_held && !s.needs_release && !s.highlights.is_empty();
    s.hold_ticks = if charging { s.hold_ticks + 1 } else { 0 };
    let target = s.highlights.first().copied();
    let pos = s.pos;
    let done = charging && s.hold_ticks >= PossessionRules::builtin().hold_ticks();
    world.resource_mut::<SparkState>().of_mut(slot).flying = Some(s);
    if tick.is_multiple_of(10) {
        vfx(world, VfxKind::PossessSpark, pos, Vec3::Y, 0.4, None);
    }
    if done
        && let Some(t) = target
        && crate::possess::take_over(world, slot, t).is_some()
    {
        end(world, slot, SparkEnd::Possessed(t));
    }
}

/// Adds [`SparkState`] and the spark system (before the physics step).
/// [`crate::damage::install`] calls it.
pub fn install(app: &mut App) {
    if app.world.contains_resource::<SparkState>() {
        return;
    }
    app.world.init_resource::<SparkState>();
    // Before possession, which stands down while a spark flies.
    app.fixed.add_systems(
        fly.in_set(crate::physics::PreStep::Spark)
            .in_set(FixedUpdate),
    );
}
