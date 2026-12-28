//! The bridge between the deterministic sim and the persistence store
//! (FATE-136, `fate_meta::MetaStore`).
//!
//! The sim never waits on the store. A system that needs it (a loot claim,
//! a craft, a contribution) pushes a [`MetaRequest`] carrying a
//! [`fate_meta::wire::Call`] into [`MetaRequests`] and carries on. Outside
//! the sim step, the client drains the requests against its store
//! ([`drain_with`], or [`drain_blocking`] for a plain `MetaStore`) and the
//! results come back as [`MetaReply`] messages at a fixed point: the start
//! of the next tick (`FixedPreUpdate`), before any `FixedUpdate` system runs.
//! A system matches replies to its requests by id. So a loot drop appears
//! only after the store's reply, in live play and in tests alike.
//!
//! Request ids are `hash(session nonce, player, tick, seq)`: unique per
//! play session, so the store's idempotency table never mistakes a new
//! session's request for an old one. The nonce is the client's (a clock
//! reading); it never reaches the sim's state. Headless runs use a fixed
//! nonce and a fresh store per run, so they replay exactly.
//!
//! [`solo_parts`] gives the rules, catalog and loot roller a solo store is
//! built from: the same embedded data as the SpacetimeDB module.

use std::sync::{Arc, OnceLock};

use bevy_ecs::message::{MessageWriter, Messages};
use bevy_ecs::prelude::*;
use fate_core::App;
use fate_meta::rules::{Catalog, LootRoller, MetaRules};
use fate_meta::wire::{Call, Reply};
use fate_meta::{MetaError, MetaStore, RequestId, Session};

/// One request to the store.
#[derive(Clone, Debug, PartialEq)]
pub struct MetaRequest {
    /// Its id (also inside the call, for the calls that carry one).
    pub id: RequestId,
    /// The player it is for (their `DriverInput` number).
    pub player: usize,
    /// The tick it was made on.
    pub tick: u32,
    /// The call.
    pub call: Call,
}

/// Requests waiting for the client to drain.
#[derive(Resource, Debug, Default)]
pub struct MetaRequests {
    pending: Vec<MetaRequest>,
    seq: u32,
    /// The play session's nonce, mixed into every request id.
    pub nonce: u64,
}

impl MetaRequests {
    /// Requests with the session nonce `nonce`.
    pub fn new(nonce: u64) -> Self {
        Self {
            nonce,
            ..Default::default()
        }
    }

    /// Queues a call for `player` made on `tick`. `call` gets the request id
    /// for the calls that carry one. Returns the id.
    pub fn push(
        &mut self,
        tick: u32,
        player: usize,
        call: impl FnOnce(RequestId) -> Call,
    ) -> RequestId {
        let id = request_id(self.nonce, player, tick, self.seq);
        self.seq = self.seq.wrapping_add(1);
        self.pending.push(MetaRequest {
            id,
            player,
            tick,
            call: call(id),
        });
        id
    }

    /// Takes every pending request, oldest first.
    pub fn drain(&mut self) -> Vec<MetaRequest> {
        std::mem::take(&mut self.pending)
    }

    /// Nothing is waiting.
    pub fn is_empty(&self) -> bool {
        self.pending.is_empty()
    }
}

/// A request id: `xxh3_128` of the nonce, the player, the tick and the
/// request's sequence number.
pub fn request_id(nonce: u64, player: usize, tick: u32, seq: u32) -> RequestId {
    let mut b = [0u8; 24];
    b[..8].copy_from_slice(&nonce.to_le_bytes());
    b[8..16].copy_from_slice(&(player as u64).to_le_bytes());
    b[16..20].copy_from_slice(&tick.to_le_bytes());
    b[20..].copy_from_slice(&seq.to_le_bytes());
    xxhash_rust::xxh3::xxh3_128(&b)
}

/// The store's answer to a request.
#[derive(Message, Clone, Debug, PartialEq)]
pub struct MetaReply {
    /// The request's id.
    pub id: RequestId,
    /// The player it was for.
    pub player: usize,
    /// The tick it was made on.
    pub sent_tick: u32,
    /// What the store said.
    pub result: Result<Reply, MetaError>,
}

/// Replies waiting for the next tick, filled by the drain between ticks.
#[derive(Resource, Debug, Default)]
pub struct MetaInbox(pub Vec<MetaReply>);

/// The fixed point replies arrive at: the start of the tick.
fn deliver(mut inbox: ResMut<MetaInbox>, mut out: MessageWriter<MetaReply>) {
    for r in inbox.0.drain(..) {
        out.write(r);
    }
}

/// Keeps unread replies bounded in scenes that never read them.
fn bound_replies(mut m: ResMut<Messages<MetaReply>>) {
    if m.len() > 4096 {
        m.update();
    }
}

/// Adds the bridge: [`MetaRequests`] (with nonce 0 unless one is already
/// inserted), the inbox, and the reply delivery at the start of each tick.
pub fn install(app: &mut App) {
    app.world.init_resource::<MetaRequests>();
    app.world.init_resource::<MetaInbox>();
    app.world.init_resource::<Messages<MetaReply>>();
    app.fixed.add_systems(
        (deliver, bound_replies)
            .chain()
            .in_set(fate_core::FixedPreUpdate),
    );
}

/// Drains the pending requests through `answer` and queues the replies for
/// the next tick. Returns how many it drained. Call it between ticks.
pub fn drain_with(
    world: &mut World,
    mut answer: impl FnMut(&MetaRequest) -> Result<Reply, MetaError>,
) -> usize {
    let Some(mut reqs) = world.get_resource_mut::<MetaRequests>() else {
        return 0;
    };
    let batch = reqs.drain();
    let n = batch.len();
    let replies: Vec<MetaReply> = batch
        .iter()
        .map(|r| MetaReply {
            id: r.id,
            player: r.player,
            sent_tick: r.tick,
            result: answer(r),
        })
        .collect();
    world
        .get_resource_or_insert_with(MetaInbox::default)
        .0
        .extend(replies);
    n
}

/// [`drain_with`] against a [`MetaStore`] on the session `s`, waiting for
/// each call (the in-memory store answers at once). Headless tests and
/// `fate-sim-run` use it with a fresh `MemoryStore`.
pub fn drain_blocking(world: &mut World, store: &dyn MetaStore, s: &Session) -> usize {
    drain_with(world, |r| {
        pollster::block_on(fate_meta::wire::call_store(store, s, r.call.clone()))
    })
}

/// What a solo store is built from: the rules (`data/meta.ron` and its
/// companions), the content catalog and the loot roller, from the content
/// bundle `fate-tools docs-gen` writes (`backend/spacetime/content/
/// content.ron`, the one the SpacetimeDB module embeds).
pub fn solo_parts() -> (Arc<MetaRules>, Arc<Catalog>, Arc<dyn LootRoller>) {
    type Parts = (
        Arc<MetaRules>,
        Arc<Catalog>,
        Arc<fate_meta::loot::LootLibrary>,
    );
    static PARTS: OnceLock<Parts> = OnceLock::new();
    let (rules, catalog, loot) = PARTS.get_or_init(|| {
        let rules = MetaRules::from_ron(
            include_str!("../../../data/meta.ron"),
            include_str!("../../../data/rarity.ron"),
            include_str!("../../../data/crafting.ron"),
            include_str!("../../../data/garage.ron"),
            include_str!("../../../data/economy.ron"),
        )
        .expect("data/meta.ron and its companions parse");
        let c: fate_meta::content::Content = ron::from_str(include_str!(
            "../../../backend/spacetime/content/content.ron"
        ))
        .expect("backend/spacetime/content/content.ron parses");
        (Arc::new(rules), Arc::new(c.catalog), Arc::new(c.loot))
    });
    (rules.clone(), catalog.clone(), loot.clone())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_ids_are_unique_per_session_and_stable() {
        let a = request_id(1, 0, 10, 0);
        assert_eq!(a, request_id(1, 0, 10, 0));
        assert_ne!(a, request_id(2, 0, 10, 0), "another session");
        assert_ne!(a, request_id(1, 0, 10, 1), "the next request");
        assert_ne!(a, request_id(1, 1, 10, 0), "another player");
        let mut r = MetaRequests::new(9);
        let id = r.push(5, 0, |_| Call::Inventory);
        assert_eq!(id, request_id(9, 0, 5, 0));
        assert_eq!(r.drain().len(), 1);
        assert!(r.is_empty());
    }

    #[test]
    fn the_solo_parts_load_from_the_embedded_data() {
        let (rules, catalog, _) = solo_parts();
        catalog
            .check(&rules)
            .expect("the bundle covers the starter kit");
        assert!(!catalog.materials.is_empty());
    }
}
