//! FATE-53: the store-mode play session the soak and the revert cases share.
//! The same harness as `inventory_store.rs` (the sim in store mode, through
//! the real bridge, against a persisted solo `MemoryStore`), plus what the
//! soak needs: every claim call the client sent is kept (to replay it as a
//! cheat), and garage request ids carry the session number so a reopened
//! client never reuses one.

#![allow(dead_code)]

use std::sync::Arc;

use fate_core::{App, Tick};
use fate_game::craft;
use fate_game::garage::store::{MetaCall, StoreMode};
use fate_game::inventory_store::{self, ClaimClock, PendingClaim, StoreCalls};
use fate_game::items::Inventory;
use fate_game::meta_bridge::{self, MetaRequests, request_id};
use fate_game::scavenge::ScavengeEvents;
use fate_meta::wire::{Call, Reply};
use fate_meta::{AuditRow, MetaAdmin, MetaError, RequestId};
use fate_meta_memory::persist::{MemoryStorage, SoloStorage, SoloStore};
use fate_meta_memory::{ManualClock, MemoryConfig, TestVerifier};

/// Wall-clock milliseconds per tick, a little over 1/60 s.
pub const TICK_MS: u64 = 17;

/// The profile's saved snapshot and journal, shared by every session.
#[derive(Clone, Default)]
pub struct Shared(pub std::rc::Rc<std::cell::RefCell<MemoryStorage>>);

impl SoloStorage for Shared {
    fn load(&mut self) -> Result<fate_meta_memory::persist::Saved, MetaError> {
        self.0.borrow_mut().load()
    }
    fn append(&mut self, entry: &[u8]) -> Result<(), MetaError> {
        self.0.borrow_mut().append(entry)
    }
    fn compact(&mut self, snapshot: &[u8]) -> Result<(), MetaError> {
        self.0.borrow_mut().compact(snapshot)
    }
}

/// The client's store handle.
pub struct Solo {
    pub store: SoloStore,
    /// This session's number: in every garage request id.
    pub nonce: u32,
    pub seq: u32,
}

impl MetaCall for Solo {
    fn next_req(&mut self) -> RequestId {
        self.seq += 1;
        request_id(5, usize::MAX, self.nonce, self.seq)
    }
    fn call(&mut self, call: Call) -> Result<Reply, MetaError> {
        pollster::block_on(self.store.call(call))
    }
}

/// A play session: the sim in store mode against a persisted solo store.
pub struct Session {
    pub app: App,
    pub solo: Solo,
    pub clock: Arc<ManualClock>,
    /// Every claim call the bridge sent this session (solo rewards and
    /// debris), with the store's answer.
    pub sent: Vec<(Call, Result<Reply, MetaError>)>,
    /// Ticks stepped this session.
    pub ticks: u64,
}

impl Session {
    /// A session over a bare scene: the inventory, scavenging and crafting.
    pub fn open(storage: &Shared, clock: Arc<ManualClock>, nonce: u32) -> Self {
        let mut app = App::new();
        app.world.insert_resource(Inventory::default());
        app.world.init_resource::<ScavengeEvents>();
        craft::install(&mut app);
        Self::open_in(storage, clock, app, nonce)
    }

    /// A session over a scene that is already built.
    pub fn open_in(storage: &Shared, clock: Arc<ManualClock>, mut app: App, nonce: u32) -> Self {
        let (rules, catalog, roller) = meta_bridge::solo_parts();
        let cfg = MemoryConfig {
            rules,
            catalog,
            roller,
            verifier: Arc::new(TestVerifier::default()),
            clock: clock.clone(),
            seed: 3,
            allow_sandbox: false,
        };
        let store = pollster::block_on(SoloStore::open(
            cfg,
            Box::new(storage.clone()),
            "profile-0",
            "profile-0",
        ))
        .expect("open");
        let mut solo = Solo {
            store,
            nonce,
            seq: 0,
        };
        meta_bridge::install(&mut app);
        inventory_store::install(&mut app);
        app.world
            .insert_resource(MetaRequests::new(clock_ms(&clock)));
        app.world.insert_resource(StoreMode(true));
        // What the client does at attach: claims start after the store's
        // last one, and the world shows the store's inventory.
        let Reply::Account(a) = solo.call(Call::Account).unwrap() else {
            panic!("account")
        };
        app.world
            .insert_resource(ClaimClock::after(a.last_claim_tick, 0));
        inventory_store::refresh_world(&mut app.world, &mut solo).expect("refresh");
        Self {
            app,
            solo,
            clock,
            sent: vec![],
            ticks: 0,
        }
    }

    /// Steps `n` ticks the way the client does: each tick, then the drain,
    /// then a refresh if the store's answers asked for one.
    pub fn step(&mut self, n: u32) {
        for _ in 0..n {
            self.clock.advance_ms(TICK_MS);
            self.app.step_ticks(1);
            self.ticks += 1;
            let store = &mut self.solo.store;
            let sent = &mut self.sent;
            meta_bridge::drain_with(&mut self.app.world, |r| {
                let reply = pollster::block_on(store.call(r.call.clone()));
                if matches!(
                    r.call,
                    Call::ClaimSoloRewards { .. } | Call::ClaimDebris { .. }
                ) {
                    sent.push((r.call.clone(), reply.clone()));
                }
                reply
            });
            if self.app.world.resource::<StoreCalls>().refresh {
                self.refresh();
            }
        }
    }

    /// Shows the store's inventory and garage in the world.
    pub fn refresh(&mut self) {
        inventory_store::refresh_world(&mut self.app.world, &mut self.solo).expect("refresh");
    }

    /// Material the way the sim credits it (the starter class's scrap
    /// steel): into the inventory, and noted for the next claim.
    pub fn pick_up(&mut self, material: &str, grams: u32) {
        let tick = self.app.world.resource::<Tick>().0;
        self.app
            .world
            .resource_mut::<Inventory>()
            .add_material(material, grams, 5_000_000);
        self.app
            .world
            .resource_mut::<PendingClaim>()
            .add(material, grams, tick);
    }

    /// Drones killed: the ledger the claims read.
    pub fn kill(&mut self, n: u16) {
        self.app
            .world
            .init_resource::<fate_game::ai::HollowLedger>();
        *self
            .app
            .world
            .resource_mut::<fate_game::ai::HollowLedger>()
            .kills
            .entry("enemy.hollow_drone".into())
            .or_default() += n;
    }

    /// One scavenge of a wreck node (its last charge when `last`), queued
    /// for the store to roll.
    pub fn scavenge(&mut self, table: &str, last: bool) {
        let key = fate_game::loot::source(table, last);
        *self
            .app
            .world
            .resource_mut::<inventory_store::SourceQueue>()
            .counts
            .entry(key)
            .or_default() += 1;
    }

    /// A world object's debris pickup, collected.
    pub fn collect_debris(&mut self, world: u64, placement: fate_meta::Placement, object: &str) {
        self.app
            .world
            .resource_mut::<inventory_store::SourceQueue>()
            .salvage
            .push(inventory_store::DebrisClaim::World {
                world,
                placement,
                object: fate_meta::DebrisId::of(object),
            });
    }

    /// Nothing is waiting for a claim or an answer.
    pub fn settled(&self) -> bool {
        let q = self.app.world.resource::<inventory_store::SourceQueue>();
        let ledger_empty = self
            .app
            .world
            .get_resource::<fate_game::ai::HollowLedger>()
            .is_none_or(|l| l.kills.is_empty());
        q.counts.is_empty()
            && q.salvage.is_empty()
            && q.salvaging.is_empty()
            && ledger_empty
            && self.app.world.resource::<StoreCalls>().claims.is_empty()
    }

    /// Steps until nothing waits (at most `limit` ticks); returns the ticks.
    pub fn settle(&mut self, limit: u32) -> u32 {
        let mut t = 0;
        while !self.settled() && t < limit {
            self.step(1);
            t += 1;
        }
        t
    }

    pub fn grams(&self, material: &str) -> u32 {
        self.app.world.resource::<Inventory>().grams(material)
    }

    /// The store's inventory.
    pub fn store_inventory(&mut self) -> fate_meta::Inventory {
        let Reply::Inventory(inv) = self.solo.call(Call::Inventory).unwrap() else {
            panic!("inventory")
        };
        inv
    }

    pub fn store_grams(&mut self, material: &str) -> u64 {
        self.store_inventory()
            .materials
            .iter()
            .find(|m| m.material == fate_meta::MaterialId::of(material))
            .map_or(0, |m| m.amount)
    }

    pub fn account(&mut self) -> fate_meta::AccountView {
        let Reply::Account(a) = self.solo.call(Call::Account).unwrap() else {
            panic!("account")
        };
        a
    }

    pub fn garage(&mut self) -> Vec<fate_meta::VehicleView> {
        let Reply::Garage(g) = self.solo.call(Call::Garage).unwrap() else {
            panic!("garage")
        };
        g
    }

    pub fn scan(&self) -> Vec<String> {
        pollster::block_on(self.solo.store.store().dupe_scan()).expect("scan")
    }

    pub fn audit(&self) -> Vec<AuditRow> {
        pollster::block_on(self.solo.store.store().audit(None, 0)).expect("audit")
    }

    pub fn revert(&self, req: RequestId) -> Result<Vec<AuditRow>, MetaError> {
        pollster::block_on(self.solo.store.store().revert(req))
    }

    /// The store tick now: the claim clock's base plus this session's tick.
    pub fn store_tick(&self) -> u64 {
        let base = self.app.world.resource::<ClaimClock>().base;
        base + u64::from(self.app.world.resource::<Tick>().0)
    }
}

pub fn clock_ms(c: &ManualClock) -> u64 {
    fate_meta::rules::Clock::now_ms(c)
}

/// 2026-12-28 00:00 UTC: a whole UTC day ahead of the soak.
pub fn new_clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::new(1_798_416_000_000))
}

/// The materials and live items of an inventory, comparable.
pub fn holdings(inv: &fate_meta::Inventory) -> (Vec<(fate_meta::MaterialId, u64)>, Vec<u64>) {
    let mut m: Vec<_> = inv
        .materials
        .iter()
        .filter(|m| m.amount > 0)
        .map(|m| (m.material, m.amount))
        .collect();
    m.sort();
    let mut i: Vec<u64> = inv.items.iter().map(|i| i.id).collect();
    i.sort();
    (m, i)
}
