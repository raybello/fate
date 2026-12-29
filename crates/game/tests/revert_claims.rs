//! FATE-53 gate, "revert works", over the claims a store-mode client makes:
//! a solo scavenge claim and a world object's debris claim, each sent by
//! the client through the bridge. Reverting one restores the balance (and
//! a reopened profile keeps the revert); reverting it twice writes nothing;
//! a revert that needs back an item since destroyed is refused and changes
//! nothing.

mod soak_support;

use fate_game::garage::store::MetaCall;
use fate_meta::wire::{Call, Reply};
use fate_meta::{AuditKind, MetaError, RequestId};
use soak_support::{Session, Shared, holdings, new_clock};

/// The request id of the last claim call the client sent that `pick` likes.
fn last_sent(s: &Session, pick: impl Fn(&Call) -> bool) -> RequestId {
    s.sent
        .iter()
        .rev()
        .find(|(c, r)| r.is_ok() && pick(c))
        .map(|(c, _)| match c {
            Call::ClaimSoloRewards { claim } => claim.request_id,
            Call::ClaimDebris { req, .. } => *req,
            _ => unreachable!(),
        })
        .expect("the client sent the claim")
}

fn is_scavenge(c: &Call) -> bool {
    matches!(c, Call::ClaimSoloRewards { claim }
        if claim.items.iter().any(|i| i.source == fate_meta::LootSourceId::of("salvage.wreck")))
}

fn is_debris(c: &Call) -> bool {
    matches!(c, Call::ClaimDebris { .. })
}

/// A part off a vehicle the player does not own, at its own placement.
fn placement(index: u32) -> fate_meta::Placement {
    fate_meta::Placement {
        chunk: fate_meta::ChunkCoord { x: 3, y: 0, z: 2 },
        index,
        piece: 0,
        class: fate_meta::DebrisClass::VehiclePart,
    }
}

/// A part off a vehicle the player does not own: the catalog's first
/// vehicle part that is not a set piece.
fn part() -> String {
    let (_, catalog, _) = fate_game::meta_bridge::solo_parts();
    let mut keys: Vec<&String> = catalog
        .debris
        .values()
        .filter(|d| {
            d.class == fate_meta::DebrisClass::VehiclePart && !d.set_piece && !d.bill.is_empty()
        })
        .map(|d| &d.key)
        .collect();
    keys.sort();
    keys[0].clone()
}

/// The checks every case shares: the revert gives the balance back, a
/// second revert answers the same rows and writes none, the dupe scan is
/// clean, and a reopened profile (from its snapshot) keeps the revert.
fn revert_restores(
    storage: &Shared,
    mut s: Session,
    req: RequestId,
    before: &fate_meta::Inventory,
) -> Session {
    let granted = holdings(&s.store_inventory());
    assert_ne!(granted, holdings(before), "the claim granted something");
    let rows = s.revert(req).expect("revert");
    assert!(!rows.is_empty(), "the revert wrote its rows");
    assert!(rows.iter().all(|r| r.note == "revert"));
    assert_eq!(
        holdings(&s.store_inventory()),
        holdings(before),
        "the revert restored the balance"
    );
    let n = s.audit().len();
    assert_eq!(s.revert(req).expect("again"), rows, "the same answer");
    assert_eq!(s.audit().len(), n, "reverting twice writes nothing");
    assert_eq!(holdings(&s.store_inventory()), holdings(before));
    assert_eq!(s.scan(), Vec::<String>::new());
    // The admin revert is not a client call, so it is not journalled: the
    // store folds it into a snapshot (what `fate-tools admin` does for a
    // server's store at once).
    s.solo.store.compact().expect("compact");
    let clock = s.clock.clone();
    drop(s);
    let mut s = Session::open(storage, clock, 2);
    assert_eq!(
        holdings(&s.store_inventory()),
        holdings(before),
        "after a reopen"
    );
    assert_eq!(s.scan(), Vec::<String>::new());
    s
}

#[test]
fn reverting_a_scavenge_claim_restores_the_balance() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock(), 1);
    s.step(10 * 60);
    let before = s.store_inventory();
    s.scavenge("salvage.wreck", false);
    s.settle(10 * 60);
    let req = last_sent(&s, is_scavenge);
    revert_restores(&storage, s, req, &before);
}

#[test]
fn reverting_a_debris_claim_restores_the_balance() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock(), 1);
    s.step(10 * 60);
    let before = s.store_inventory();
    s.collect_debris(0x7e, placement(0), &part());
    s.settle(10 * 60);
    let req = last_sent(&s, is_debris);
    let mut s = revert_restores(&storage, s, req, &before);
    // The placement stays claimed after the revert: it cannot be farmed.
    let r2 = s.solo.next_req();
    let again = Call::ClaimDebris {
        req: r2,
        world: 0x7e,
        placement: placement(0),
        object: fate_meta::DebrisId::of(&part()),
    };
    assert_eq!(s.solo.call(again), Err(MetaError::Conflict), "claimed once");
    assert_eq!(holdings(&s.store_inventory()), holdings(&before));
}

/// A kill claim that granted an item, the item dismantled since: the
/// revert would need it back, so it is refused, and writes nothing.
#[test]
fn a_revert_needing_a_destroyed_item_back_is_refused() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock(), 1);
    // Kill claims until one grants a part (one kill in ten does).
    let (req, item) = (0..20)
        .find_map(|_| {
            s.step(25 * 60);
            s.kill(24);
            s.settle(40 * 60);
            let req = last_sent(
                &s,
                |c| matches!(c, Call::ClaimSoloRewards { claim } if !claim.items.is_empty()),
            );
            s.audit()
                .iter()
                .find(|r| r.request_id == req && r.kind == AuditKind::ItemCreated)
                .and_then(|r| r.item)
                .map(|i| (req, i))
        })
        .expect("a kill claim that granted a part");
    let r = s.solo.next_req();
    assert!(matches!(
        s.solo.call(Call::Dismantle { req: r, item }),
        Ok(Reply::Dismantle(_))
    ));
    let held = holdings(&s.store_inventory());
    let n = s.audit().len();
    assert_eq!(s.revert(req), Err(MetaError::Conflict));
    assert_eq!(s.audit().len(), n, "the refused revert wrote nothing");
    assert_eq!(holdings(&s.store_inventory()), held);
    assert_eq!(s.scan(), Vec::<String>::new());
}
