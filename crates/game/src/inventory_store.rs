//! The inventory's writers through the store (FATE-136 part 3a).
//!
//! With [`StoreMode`] on and the request bridge installed:
//!
//! - **Scavenging and mining** still credit the [`Inventory`] at once (the
//!   game's own guard and cap apply as before), and every credited gram is
//!   also added to the [`PendingClaim`]. Every [`CLAIM_EVERY_TICKS`], and
//!   before any call that spends materials ([`flush_claim`]), the pending
//!   grams go to the store as one `claim_solo_rewards`. The store's
//!   plausibility check, daily caps and wall-clock rule decide what is
//!   kept; what it refuses becomes [`ScavengeEvent::Refused`] with
//!   [`Clamp::Store`].
//! - **Crafting** ([`crate::craft::start_craft_in`]) flushes the claim, then
//!   sends `craft`. The job keeps the request id; the store's item ids
//!   arrive in the reply and stay out of the projection until the job's
//!   delivery tick, when [`crate::craft::deliver`] adds them.
//! - **The client** drains the requests, then rebuilds the inventory and
//!   the garage from the store ([`refresh_world`]), adding what the store
//!   has not seen yet: pending grams, cargo and each vehicle's charge.
//!
//! Claim windows are in store ticks: [`ClaimClock::base`] plus the sim
//! tick, so they never overlap an earlier session's (the sim tick restarts
//! at 0; the store gives the last claim's end tick in the account view).
//!
//! Headless scenes never turn the store mode on: every writer keeps its
//! local path there, and the goldens do not change.

use std::collections::{BTreeMap, BTreeSet};

use bevy_ecs::message::MessageReader;
use bevy_ecs::prelude::*;
use fate_core::{App, Tick};
use fate_meta::wire::{Call, Reply};
use fate_meta::{DebrisId, MaterialId, Placement, RequestId, SoloRewardClaim, VehicleClass};

use crate::craft::CraftQueue;
use crate::garage::store::{Keys, Local, MetaCall, StoreGarage, StoreMode};
use crate::garage::{Garage, GarageError};
use crate::items::{Clamp, Inventory};
use crate::meta_bridge::{MetaReply, MetaRequests};
use crate::scavenge::{ScavengeEvent, ScavengeEvents};

/// Ticks between claims while there is something to claim (30 s).
pub const CLAIM_EVERY_TICKS: u32 = 30 * fate_core::TICK_HZ;

/// Grams credited locally that the store has not been told of yet.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct PendingClaim {
    /// Grams by material id.
    pub grams: BTreeMap<String, u32>,
    /// The sim tick the first of them was credited on.
    pub since_tick: Option<u32>,
    /// The tick the oldest unclaimed kill waits from (`claim_kills`).
    pub kills_since: Option<u32>,
    /// This batch of kills already sent its one early, partial claim.
    pub kills_partial: bool,
    /// The vehicle class the pending grams were earned in (the yield table
    /// is per class: an excavator digs dirt, a pickup does not). A change of
    /// class claims what is pending first.
    pub class: Option<VehicleClass>,
}

impl PendingClaim {
    /// Adds `grams` of `id`, credited on `tick`.
    pub fn add(&mut self, id: &str, grams: u32, tick: u32) {
        if grams == 0 {
            return;
        }
        let g = self.grams.entry(id.to_string()).or_default();
        *g = g.saturating_add(grams);
        self.since_tick.get_or_insert(tick);
    }
}

/// What scavenging needs to note its credits for the next claim: the
/// pending claim, when the store mode is on.
#[derive(bevy_ecs::system::SystemParam)]
pub struct ClaimNote<'w> {
    pending: Option<ResMut<'w, PendingClaim>>,
    mode: Option<Res<'w, StoreMode>>,
    queue: Option<ResMut<'w, SourceQueue>>,
}

impl ClaimNote<'_> {
    /// The store rolls salvage (store mode with the claims installed).
    pub fn store_rolls(&self) -> bool {
        self.mode.as_ref().is_some_and(|m| m.0) && self.queue.is_some()
    }

    /// Queues a salvage of the player's own part `item` (FATE-136): the
    /// store destroys the item and gives its bill's share back.
    pub fn queue_salvage_item(&mut self, item: u64) {
        if let Some(q) = self.queue.as_mut() {
            q.salvage.push(DebrisClaim::Own(item));
        }
    }

    /// Queues a claim of a world object's debris (FATE-136 part 2): a prop
    /// chunk or a part off a vehicle the player does not own, which the
    /// store prices and claims once per placement.
    pub fn queue_debris(&mut self, world: u64, placement: Placement, object: DebrisId) {
        if let Some(q) = self.queue.as_mut() {
            q.salvage.push(DebrisClaim::World {
                world,
                placement,
                object,
            });
        }
    }

    /// Queues one scavenge of `node` for the store to roll (FATE-136 part
    /// 4b): its table's `salvage.<name>` source, or `salvage.<name>.last`
    /// (its loot and its debris) on the node's last charge when the store
    /// has one. The loot shows when the store answers.
    pub fn queue_salvage(&mut self, node: Entity, table: &str, last: bool) {
        let Some(q) = self.queue.as_mut() else { return };
        let key = crate::loot::source(table, last);
        *q.counts.entry(key).or_default() += 1;
        q.nodes.push_back(node);
    }

    /// Notes `grams` of `id` credited on `tick` (only in store mode).
    pub fn note(&mut self, id: &str, grams: u32, tick: u32) {
        if self.mode.as_ref().is_some_and(|m| m.0)
            && let Some(p) = self.pending.as_mut()
        {
            p.add(id, grams, tick);
        }
    }
}

/// Loot sources waiting for a claim (store mode): scavenges and kills, by
/// source key, and the nodes whose scavenges wait, oldest first (for the
/// loot's HUD event when the store answers).
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct SourceQueue {
    /// Waiting claims by source key.
    pub counts: BTreeMap<String, u16>,
    /// Scavenged nodes, oldest first.
    pub nodes: std::collections::VecDeque<Entity>,
    /// Debris to claim (own parts and world objects), oldest first
    /// (FATE-136).
    pub salvage: Vec<DebrisClaim>,
    /// Debris claims sent, by request, for a retry.
    pub salvaging: BTreeMap<RequestId, DebrisClaim>,
    /// No salvage goes out before this tick (after a refusal for the rate).
    pub salvage_after: u32,
}

/// One debris claim (FATE-136): an own part's salvage, or a world object's
/// debris.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum DebrisClaim {
    /// A part off one of the player's garage vehicles: its store item.
    Own(u64),
    /// A prop chunk or a part off a vehicle the player does not own.
    World {
        /// The world or activity run ([`crate::debris::world_id`]).
        world: u64,
        /// Where the object was placed, and which piece.
        placement: Placement,
        /// Its catalog object.
        object: DebrisId,
    },
}

/// Claim windows in store ticks.
#[derive(Resource, Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ClaimClock {
    /// Store tick of sim tick 0 this session.
    pub base: u64,
    /// Where the next claim's window starts.
    pub last_end: u64,
}

impl ClaimClock {
    /// A session that starts at sim tick `tick`, after a last claim that
    /// ended on store tick `last` (the account view's `last_claim_tick`).
    pub fn after(last: Option<u64>, tick: u32) -> Self {
        let base = last.unwrap_or(0);
        Self {
            base,
            last_end: base + u64::from(tick),
        }
    }
}

/// The store calls in flight, and what the client should do after the
/// next drain.
#[derive(Resource, Clone, Debug, Default, PartialEq)]
pub struct StoreCalls {
    /// Claims in flight.
    pub claims: BTreeMap<RequestId, InFlightClaim>,
    /// The projection is out of date (a delivery, a reply).
    pub refresh: bool,
    /// Messages for the HUD (a refused craft).
    pub notices: Vec<String>,
}

/// A claim the store has not answered yet.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct InFlightClaim {
    /// The grams it carried, by material.
    pub grams: Vec<(String, u32)>,
    /// Its window, in store ticks.
    pub start: u64,
    /// The window's end.
    pub end: u64,
    /// The class it was checked against.
    pub class: Option<VehicleClass>,
    /// The loot sources it carried, by key.
    pub items: Vec<(String, u16)>,
    /// The salvage nodes whose scavenges it carried.
    pub nodes: Vec<Entity>,
}

/// Whether the inventory goes through the store: the store mode is on and
/// the bridge is installed.
pub fn active(world: &World) -> bool {
    world.get_resource::<StoreMode>().is_some_and(|m| m.0)
        && world.contains_resource::<MetaRequests>()
}

/// The class a claim is checked against: the machine or vehicle the player
/// is in (a possessed `possess.excavator` counts as `vehicle.excavator`),
/// else the store's starter class.
fn claim_class(world: &World) -> VehicleClass {
    let host = world
        .get_resource::<crate::possess::Possession>()
        .map(|p| p.host)
        .or_else(|| {
            let v = crate::mission::player_vehicle(world)?;
            Some(world.resource::<crate::vehicle::Vehicles>().0[v].entity)
        });
    if let Some(e) = host {
        if let Some(p) = world.get::<crate::possess::Possessable>(e) {
            return VehicleClass::of(&p.def.replacen("possess.", "vehicle.", 1));
        }
        if let Some(d) = crate::garage::loadout_of(world, e) {
            return VehicleClass::of(&d.id);
        }
    }
    let (rules, _, _) = crate::meta_bridge::solo_parts();
    VehicleClass::of(&rules.file.starter.vehicle_class)
}

/// Sends the pending grams to the store as one claim, now. Does nothing
/// (and returns `None`) when the store mode is off, nothing is pending, or
/// no tick has passed since the last claim. Call it before any call that
/// spends materials, so a spend never fails only because its materials
/// were credited locally but not claimed yet.
pub fn flush_claim(world: &mut World) -> Option<RequestId> {
    if !active(world) {
        return None;
    }
    if world
        .get_resource::<PendingClaim>()
        .is_none_or(|p| p.grams.is_empty())
    {
        return None;
    }
    flush_with(world, &[]).map(|c| c.0)
}

/// Sends the pending grams and `items` as one claim (store mode is on).
fn flush_with(
    world: &mut World,
    items: &[(fate_meta::LootSourceId, u16)],
) -> Option<(RequestId, SoloRewardClaim)> {
    let tick = world.get_resource::<Tick>().map_or(0, |t| t.0);
    let pending = world.get_resource::<PendingClaim>()?;
    let clock = world
        .get_resource::<ClaimClock>()
        .copied()
        .unwrap_or_default();
    let end = clock.base + u64::from(tick);
    if end <= clock.last_end {
        return None;
    }
    let class = pending.class.unwrap_or_else(|| claim_class(world));
    // At most what the store allows each material in this class and
    // window: a claim with one material over its allowance is refused
    // whole, so one implausible material (dirt credited in a pickup) would
    // hold every other gram back. The rest stays pending.
    let window_s = (end - clock.last_end) as f64 / f64::from(fate_core::TICK_HZ);
    let (rules, catalog, _) = crate::meta_bridge::solo_parts();
    let yield_of = |k: &str| {
        rules
            .yields
            .get(&(class, MaterialId::of(k)))
            .copied()
            .unwrap_or(0.0)
    };
    // A material the class can never earn (dirt credited in a pickup) is
    // never claimable: it leaves the pending grams, shown as refused,
    // rather than waiting for ever.
    let never: Vec<(String, u32)> = pending
        .grams
        .iter()
        .filter(|(k, g)| **g > 0 && yield_of(k) <= 0.0)
        .map(|(k, g)| (k.clone(), *g))
        .collect();
    let grams: Vec<(String, u32)> = pending
        .grams
        .iter()
        .filter(|(k, _)| yield_of(k) > 0.0)
        .map(|(k, g)| {
            let m = MaterialId::of(k);
            let room = window_s / 60.0
                * f64::from(yield_of(k))
                * f64::from(rules.economy.plausibility_margin)
                * f64::from(catalog.unit_g(m));
            (k.clone(), (*g).min(room.floor().max(0.0) as u32))
        })
        .filter(|(_, g)| *g > 0)
        .collect();
    if !never.is_empty() {
        let mut p = world.resource_mut::<PendingClaim>();
        for (k, _) in &never {
            p.grams.remove(k);
        }
        if p.grams.is_empty() {
            p.since_tick = None;
            p.class = None;
        }
        if let Some(mut ev) = world.get_resource_mut::<ScavengeEvents>() {
            for (material, grams) in never {
                ev.events.push(ScavengeEvent::Refused {
                    material,
                    grams,
                    why: Clamp::Store,
                });
            }
        }
        world.resource_mut::<StoreCalls>().refresh = true;
    }
    if grams.is_empty() && items.is_empty() {
        return None;
    }
    let materials = grams.iter().map(|(k, g)| (MaterialId::of(k), *g)).collect();
    let mut sent = None;
    let id = world
        .resource_mut::<MetaRequests>()
        .push(tick, 0, |request_id| {
            let claim = SoloRewardClaim {
                request_id,
                start_tick: clock.last_end,
                end_tick: end,
                vehicle_class: class,
                materials,
                items: items
                    .iter()
                    .map(|&(source, count)| fate_meta::ItemClaim { source, count })
                    .collect(),
            };
            sent = Some(claim.clone());
            Call::ClaimSoloRewards { claim }
        });
    {
        // What was claimed leaves the pending grams; what its window did
        // not allow waits for the next claim.
        let mut p = world.resource_mut::<PendingClaim>();
        for (k, g) in &grams {
            if let Some(left) = p.grams.get_mut(k) {
                *left -= (*g).min(*left);
            }
        }
        p.grams.retain(|_, g| *g > 0);
        if p.grams.is_empty() {
            p.since_tick = None;
            p.class = None;
        } else {
            p.since_tick = Some(tick);
        }
    }
    world.insert_resource(ClaimClock {
        last_end: end,
        ..clock
    });
    world
        .get_resource_or_insert_with(StoreCalls::default)
        .claims
        .insert(
            id,
            InFlightClaim {
                grams,
                start: clock.last_end,
                end,
                class: Some(class),
                items: vec![],
                nodes: vec![],
            },
        );
    sent.map(|c| (id, c))
}

/// Sends loot sources the player earned (a mission reward, FATE-52) with
/// the pending grams, as one claim: claims must not overlap, so they share
/// the scavenge claims' windows. Waits (returns `None`; call again on a
/// later tick) until the window since the last claim is long enough for
/// the store's `solo_item_claims_per_min`, or when the store mode is off.
/// Returns the request id and the claim sent: resending that same claim
/// (`Call::ClaimSoloRewards`) after a restart replays the store's answer
/// instead of granting twice.
pub fn claim_items(
    world: &mut World,
    items: &[(fate_meta::LootSourceId, u16)],
) -> Option<(RequestId, SoloRewardClaim)> {
    if !active(world) || items.is_empty() {
        return None;
    }
    let mut per_rate: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    for &(source, n) in items {
        let (k, room) = allowance(world, source);
        per_rate.entry(k).or_insert((room, 0)).1 += u32::from(n);
    }
    if per_rate.values().any(|(room, n)| n > room) {
        return None;
    }
    flush_with(world, items)
}

/// How many claims of `source` the window since the last claim allows now,
/// with the index of the rate it falls under (`fate_meta::rules::claim_rate`:
/// sources on one rate share the allowance).
pub fn allowance(world: &World, source: fate_meta::LootSourceId) -> (u32, u32) {
    let tick = world.get_resource::<Tick>().map_or(0, |t| t.0);
    let clock = world
        .get_resource::<ClaimClock>()
        .copied()
        .unwrap_or_default();
    let window_s = (clock.base + u64::from(tick)).saturating_sub(clock.last_end) as f64
        / f64::from(fate_core::TICK_HZ);
    let (rules, catalog, _) = crate::meta_bridge::solo_parts();
    let (k, rate) = fate_meta::rules::claim_rate(&rules, &catalog, source);
    let room = window_s / 60.0 * f64::from(rate) * f64::from(rules.economy.plausibility_margin);
    (k, room.floor().max(0.0) as u32)
}

/// Ticks a kill waits for the window to cover the whole batch before one
/// partial claim goes out (2 s): a wave's drops land together when they
/// can, the first of them within seconds when they cannot, and the rest
/// once the window covers them.
pub const KILL_BATCH_TICKS: u32 = 2 * fate_core::TICK_HZ;

/// Claims the waiting loot sources (store mode): the kills in the
/// [`crate::ai::HollowLedger`] (`enemy.*`) and the queued scavenges
/// (`salvage.*`, [`SourceQueue`]). The store rolls them, and the loot
/// arrives with the refresh after its answer. As many as the window allows
/// go at once; the rest wait.
fn claim_kills(world: &mut World) {
    if !active(world) {
        return;
    }
    world.init_resource::<SourceQueue>();
    // The kills join the queue.
    if let Some(mut ledger) = world.get_resource_mut::<crate::ai::HollowLedger>() {
        let kills = std::mem::take(&mut ledger.kills);
        let mut q = world.resource_mut::<SourceQueue>();
        for (k, n) in kills {
            *q.counts.entry(k).or_default() += n;
        }
    }
    let waiting: Vec<(String, u16)> = world
        .resource::<SourceQueue>()
        .counts
        .iter()
        .filter(|k| *k.1 > 0)
        .map(|(k, n)| (k.clone(), *n))
        .collect();
    let tick = world.get_resource::<Tick>().map_or(0, |t| t.0);
    if waiting.is_empty() {
        let mut p = world.resource_mut::<PendingClaim>();
        p.kills_since = None;
        p.kills_partial = false;
        return;
    }
    let first = *world
        .resource_mut::<PendingClaim>()
        .kills_since
        .get_or_insert(tick);
    // The allowance each rate has left, shared by its sources.
    let mut room: BTreeMap<u32, u32> = BTreeMap::new();
    let mut take: Vec<(fate_meta::LootSourceId, u16)> = vec![];
    let mut took: Vec<(String, u16)> = vec![];
    let mut all = true;
    for (key, n) in &waiting {
        let source = fate_meta::LootSourceId::of(key);
        let (k, r) = allowance(world, source);
        let left = room.entry(k).or_insert(r);
        let m = (*left).min(u32::from(*n)) as u16;
        *left -= u32::from(m);
        all &= m == *n;
        if m > 0 {
            take.push((source, m));
            took.push((key.clone(), m));
        }
    }
    // One early part after KILL_BATCH_TICKS, then the rest at once when
    // the window covers it: claiming small parts again and again would
    // restart the window each time and lose the rounding.
    let partial = !world.resource::<PendingClaim>().kills_partial
        && tick.saturating_sub(first) >= KILL_BATCH_TICKS;
    if take.is_empty() || !(all || partial) {
        return;
    }
    let Some((id, _)) = claim_items(world, &take) else {
        return;
    };
    let salvaged: usize = took
        .iter()
        .filter(|(k, _)| k.starts_with("salvage."))
        .map(|(_, n)| usize::from(*n))
        .sum();
    let (left, nodes) = {
        let mut q = world.resource_mut::<SourceQueue>();
        for (key, m) in &took {
            if let Some(n) = q.counts.get_mut(key) {
                *n -= (*m).min(*n);
            }
        }
        q.counts.retain(|_, n| *n > 0);
        let k = salvaged.min(q.nodes.len());
        let nodes: Vec<Entity> = q.nodes.drain(..k).collect();
        (!q.counts.is_empty(), nodes)
    };
    if let Some(c) = world.resource_mut::<StoreCalls>().claims.get_mut(&id) {
        c.items = took;
        c.nodes = nodes;
    }
    let mut p = world.resource_mut::<PendingClaim>();
    p.kills_partial = left;
    if !left {
        p.kills_since = None;
    }
}

/// Ticks a salvage refused for the rate waits before it is sent again (5 s).
pub const SALVAGE_RETRY_TICKS: u32 = 5 * fate_core::TICK_HZ;

/// Sends the queued own-part salvages to the store (FATE-136): one
/// `salvage_item` each. Its answer gives the materials (with the refresh),
/// or, refused for the debris rate, puts it back for a later try.
fn send_salvage(world: &mut World) {
    if !active(world) {
        return;
    }
    let tick = world.get_resource::<Tick>().map_or(0, |t| t.0);
    let Some(mut q) = world.get_resource_mut::<SourceQueue>() else {
        return;
    };
    if q.salvage.is_empty() || tick < q.salvage_after {
        return;
    }
    let items = std::mem::take(&mut q.salvage);
    let mut sent = vec![];
    {
        let mut reqs = world.resource_mut::<MetaRequests>();
        for d in items {
            let id = reqs.push(tick, 0, |req| match d {
                DebrisClaim::Own(item) => Call::SalvageItem { req, item },
                DebrisClaim::World {
                    world,
                    placement,
                    object,
                } => Call::ClaimDebris {
                    req,
                    world,
                    placement,
                    object,
                },
            });
            sent.push((id, d));
        }
    }
    world.resource_mut::<SourceQueue>().salvaging.extend(sent);
}

/// Claims what is pending every [`CLAIM_EVERY_TICKS`].
fn claim_every(world: &mut World) {
    let tick = world.get_resource::<Tick>().map_or(0, |t| t.0);
    let Some(p) = world.get_resource::<PendingClaim>() else {
        return;
    };
    let due = p
        .since_tick
        .is_some_and(|s| tick.saturating_sub(s) >= CLAIM_EVERY_TICKS);
    let (pending, was) = (!p.grams.is_empty(), p.class);
    if !active(world) || !pending {
        return;
    }
    // Grams are claimed in the class they were earned in: leaving the
    // excavator claims its dirt first.
    let now = claim_class(world);
    match was {
        None => world.resource_mut::<PendingClaim>().class = Some(now),
        Some(c) if c != now => {
            flush_claim(world);
            return;
        }
        Some(_) => {}
    }
    if due {
        flush_claim(world);
    }
}

/// Reads the store's answers to claims and crafts: what a claim refused
/// becomes a [`ScavengeEvent::Refused`]; a craft's item ids go to its job,
/// and a refused craft is dropped with a notice.
#[allow(clippy::too_many_arguments)]
fn store_replies(
    tick: Option<Res<Tick>>,
    mut replies: MessageReader<MetaReply>,
    mut calls: ResMut<StoreCalls>,
    mut pending: ResMut<PendingClaim>,
    mut clock: ResMut<ClaimClock>,
    events: Option<ResMut<ScavengeEvents>>,
    queue: Option<ResMut<CraftQueue>>,
    sources: Option<ResMut<SourceQueue>>,
) {
    let mut events = events;
    let mut queue = queue;
    let mut sources = sources;
    let keys = Keys::solo();
    let now = tick.map_or(0, |t| t.0);
    for r in replies.read() {
        // A debris claim: an own part's or a world object's.
        if let Some(item) = sources.as_mut().and_then(|q| q.salvaging.remove(&r.id)) {
            calls.refresh = true;
            match &r.result {
                Ok(Reply::Materials(got)) => {
                    if let Some(ev) = events.as_mut() {
                        for (m, g) in got {
                            ev.events.push(ScavengeEvent::Collected {
                                material: keys.material_key(*m),
                                grams: *g,
                            });
                        }
                    }
                }
                // Only the rate refuses a claim the client checked (the
                // catalog, the class and the grid are checked before it is
                // queued): it waits and goes again.
                Err(fate_meta::MetaError::Implausible) => {
                    if let Some(q) = sources.as_mut() {
                        q.salvage.push(item);
                        q.salvage_after = now + SALVAGE_RETRY_TICKS;
                    }
                }
                // A world object claimed before (a reload, a second pickup):
                // nothing more, and nothing to show.
                Err(fate_meta::MetaError::Conflict)
                    if matches!(item, DebrisClaim::World { .. }) => {}
                other => {
                    let why = match other {
                        Err(e) => e.to_string(),
                        Ok(_) => "unexpected reply".into(),
                    };
                    calls.notices.push(format!("salvage refused ({why})"));
                }
            }
            continue;
        }
        if let Some(claim) = calls.claims.remove(&r.id) {
            calls.refresh = true;
            let refused: Vec<(String, u32)> = match &r.result {
                // The daily caps are final.
                Ok(Reply::Grant(g)) => g
                    .refused
                    .iter()
                    .map(|(m, n)| (keys.material_key(*m), *n))
                    .collect(),
                Ok(_) => vec![],
                // Too much for its window (claimed moments after another,
                // say): nothing is lost. The grams wait for the next claim,
                // whose window takes this one's time back if no claim came
                // after it.
                Err(fate_meta::MetaError::Implausible) => {
                    for (m, g) in &claim.grams {
                        pending.add(m, *g, now);
                    }
                    // Its loot sources and scavenges wait too.
                    if let Some(q) = sources.as_mut() {
                        for (k, n) in &claim.items {
                            *q.counts.entry(k.clone()).or_default() += *n;
                        }
                        for n in claim.nodes.iter().rev() {
                            q.nodes.push_front(*n);
                        }
                    }
                    pending.class = pending.class.or(claim.class);
                    if clock.last_end == claim.end {
                        clock.last_end = claim.start;
                    }
                    vec![]
                }
                Err(_) => claim.grams,
            };
            // The scavenges it carried show their loot now (all of the
            // claim's drops with the last of them).
            if let (Some(ev), Ok(Reply::Grant(g))) = (events.as_mut(), &r.result) {
                let n = claim.nodes.len();
                for (k, node) in claim.nodes.iter().enumerate() {
                    let rolls = if k + 1 == n {
                        g.materials
                            .iter()
                            .map(|(m, grams)| (keys.material_key(*m), *grams))
                            .collect()
                    } else {
                        vec![]
                    };
                    ev.events.push(ScavengeEvent::Looted { node: *node, rolls });
                }
            }
            if let Some(ev) = events.as_mut() {
                for (material, grams) in refused.into_iter().filter(|r| r.1 > 0) {
                    ev.events.push(ScavengeEvent::Refused {
                        material,
                        grams,
                        why: Clamp::Store,
                    });
                }
            }
            continue;
        }
        let job = queue.as_mut().and_then(|q| {
            q.jobs
                .iter()
                .position(|j| j.store.as_ref().is_some_and(|s| s.request == r.id))
        });
        let (Some(q), Some(k)) = (queue.as_mut(), job) else {
            // Another call (an equip, a wreck): a refusal is a notice, and
            // the refresh shows the store's state either way.
            calls.refresh = true;
            if let Err(e) = &r.result {
                calls
                    .notices
                    .push(format!("the store refused a change: {e}"));
            }
            continue;
        };
        calls.refresh = true;
        match &r.result {
            Ok(Reply::Items(ids)) => {
                if let Some(s) = q.jobs[k].store.as_mut() {
                    s.items = Some(ids.clone());
                }
            }
            // A refine: its material shows with the refresh.
            Ok(Reply::Materials(_)) => {
                if let Some(s) = q.jobs[k].store.as_mut() {
                    s.items = Some(vec![]);
                }
            }
            other => {
                let job = q.jobs.remove(k);
                let why = match other {
                    Err(e) => e.to_string(),
                    Ok(_) => "unexpected reply".into(),
                };
                calls
                    .notices
                    .push(format!("{}: the store refused ({why})", job.recipe));
            }
        }
    }
}

/// Adds the pending claim, the claim clock, the calls in flight, and the
/// systems that claim and read the answers. The store mode stays off until
/// a client turns it on.
pub fn install(app: &mut App) {
    app.world.init_resource::<PendingClaim>();
    app.world.init_resource::<ClaimClock>();
    app.world.init_resource::<StoreCalls>();
    app.world.init_resource::<SourceQueue>();
    app.world
        .init_resource::<bevy_ecs::message::Messages<MetaReply>>();
    app.fixed.add_systems(
        (store_replies, claim_kills, send_salvage, claim_every)
            .chain()
            .in_set(fate_core::FixedUpdate)
            // After scavenging, crafting and the Hollow wrote this tick's
            // credits, deliveries and kills (FATE-140 stages); before the
            // mission reads the inventory.
            .in_set(crate::physics::PostStep::Mission)
            .before(crate::mission::mission_post),
    );
}

/// What the store has not seen yet, for a projection: the pending grams,
/// and the crafted items not delivered yet.
pub fn local(world: &World) -> Local {
    Local {
        pending: world
            .get_resource::<PendingClaim>()
            .map(|p| p.grams.clone())
            .unwrap_or_default(),
        hidden: hidden(world),
    }
}

/// The item ids the projection hides: crafted, but not delivered yet.
fn hidden(world: &World) -> BTreeSet<u64> {
    world
        .get_resource::<CraftQueue>()
        .map(|q| {
            q.jobs
                .iter()
                .filter_map(|j| j.store.as_ref()?.items.as_ref())
                .flatten()
                .copied()
                .collect()
        })
        .unwrap_or_default()
}

/// Rebuilds the world's [`Garage`] and [`Inventory`] from the store, with
/// what it has not seen yet on top: pending grams, cargo, each vehicle's
/// charge; crafted items not yet delivered stay out. Clears
/// [`StoreCalls::refresh`]. Returns the loaner's id while it is offered.
pub fn refresh_world(
    world: &mut World,
    store: &mut dyn MetaCall,
) -> Result<Option<u64>, GarageError> {
    world.init_resource::<Garage>();
    world.init_resource::<Inventory>();
    let local = local(world);
    if let Some(mut c) = world.get_resource_mut::<StoreCalls>() {
        c.refresh = false;
    }
    let (loaner, patterns, alien) = world.resource_scope(|world, mut g: Mut<Garage>| {
        let mut inv = world.resource_mut::<Inventory>();
        StoreGarage {
            garage: &mut g,
            inventory: &mut inv,
            cx: crate::garage::roster::Context {
                rules: crate::garage::GarageRules::builtin(),
                lib: crate::garage::library(),
                tier: 0,
            },
            store,
            keys: Keys::solo(),
            local,
        }
        .refresh_with_patterns()
    })?;
    world.insert_resource(patterns);
    set_player_alien(world, alien);
    Ok(loaner)
}

/// The solo player's [`crate::vehicle::DriverInput`] number, the key of its
/// alien in [`crate::ability_systems::Aliens`].
const PLAYER: usize = 0;

/// The player's alien takes the account's lineage and chip totals
/// (FATE-53), keeping its cooldowns, charges and meter. Runs at attach and
/// after every store refresh, so a chip slotted in the garage applies at
/// once. A lineage change starts its ability state afresh.
fn set_player_alien(world: &mut World, alien: crate::garage::store::AccountAlien) {
    use crate::ability_systems::{Alien, Aliens};
    let mut aliens = world.get_resource_or_insert_with(Aliens::default);
    let a = aliens.0.entry(PLAYER).or_insert_with(Alien::conduit);
    if a.lineage != alien.lineage {
        *a = Alien {
            lineage: alien.lineage,
            ..Alien::conduit()
        };
    }
    a.totals = alien.totals;
}

/// In store mode, makes the mission's player vehicle the store's drivable
/// vehicle of its class: the starter pickup in Mission 1 (FATE-136 part
/// 3b). The vehicle is rebuilt to the store's loadout if it differs, its
/// fitted parts become the store's items (by id), and it gets the store
/// vehicle's [`crate::garage::GarageId`], so the workbench fit is a store
/// `equip` and the end of Mission 1 grants nothing new. Does nothing when
/// it is already a garage vehicle. Returns whether it bound one.
pub fn bind_player_vehicle(world: &mut World) -> bool {
    use crate::garage::{Fitted, GarageId, VehicleState};
    if !active(world) {
        return false;
    }
    let Some(v) = crate::mission::player_vehicle(world) else {
        return false;
    };
    let entity = world.resource::<crate::vehicle::Vehicles>().0[v].entity;
    if world.get::<GarageId>(entity).is_some() {
        return false;
    }
    let Some(def) = crate::garage::loadout_of(world, entity) else {
        return false;
    };
    let Some(rec) = world.get_resource::<Garage>().and_then(|g| {
        g.vehicles
            .iter()
            .find(|r| r.loadout.vehicle == def.id && r.state == VehicleState::Ok)
            .cloned()
    }) else {
        return false;
    };
    let Ok(want) = rec.def() else {
        return false;
    };
    let parts = |d: &fate_sim::vehicle::VehicleDef| {
        let mut p: Vec<(String, String)> = d
            .mounts
            .iter()
            .map(|m| (m.anchor.clone(), m.part.clone()))
            .collect();
        p.sort();
        p
    };
    let e = if parts(&want) == parts(&def) {
        entity
    } else {
        match crate::garage::rebuild(world, v, &want, None) {
            Ok((e, _)) => e,
            Err(err) => {
                tracing::warn!("bind_player_vehicle rebuild failed: {err}");
                return false;
            }
        }
    };
    world
        .entity_mut(e)
        .insert((Fitted(rec.loadout.fitted.clone()), GarageId(rec.id)));
    true
}
