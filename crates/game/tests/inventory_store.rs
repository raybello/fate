//! FATE-136 part 3a: the inventory's writers through the store. Pickups
//! are claimed in batches, a craft flushes the claim first and its items
//! arrive with the delivery tick, an implausible burst is refused, and
//! everything is still there after a restart.

use std::sync::Arc;

use fate_core::{App, Tick};
use fate_game::craft::{self, CraftQueue, RecipeTicks, Station};
use fate_game::garage::store::{MetaCall, StoreMode};
use fate_game::inventory_store::{self, CLAIM_EVERY_TICKS, ClaimClock, PendingClaim, StoreCalls};
use fate_game::items::{Clamp, Inventory};
use fate_game::meta_bridge::{self, MetaRequests, request_id};
use fate_game::scavenge::{ScavengeEvent, ScavengeEvents};
use fate_meta::wire::{Call, Reply};
use fate_meta::{MetaAdmin, MetaError, RequestId};
use fate_meta_memory::persist::{MemoryStorage, SoloStorage, SoloStore};
use fate_meta_memory::{ManualClock, MemoryConfig, TestVerifier};
use fate_sim::PhysicsWorld;

/// Wall-clock milliseconds per tick, a little over 1/60 s.
const TICK_MS: u64 = 17;

#[derive(Clone, Default)]
struct Shared(std::rc::Rc<std::cell::RefCell<MemoryStorage>>);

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

struct Solo {
    store: SoloStore,
    seq: u32,
}

impl MetaCall for Solo {
    fn next_req(&mut self) -> RequestId {
        self.seq += 1;
        request_id(5, usize::MAX, 0, self.seq)
    }
    fn call(&mut self, call: Call) -> Result<Reply, MetaError> {
        pollster::block_on(self.store.call(call))
    }
}

/// A play session: the sim in store mode against a persisted solo store.
struct Session {
    app: App,
    solo: Solo,
    clock: Arc<ManualClock>,
}

impl Session {
    fn open(storage: &Shared, clock: Arc<ManualClock>) -> Self {
        let mut app = App::new();
        app.world.insert_resource(Inventory::default());
        app.world.init_resource::<ScavengeEvents>();
        craft::install(&mut app);
        Self::open_in(storage, clock, app)
    }

    /// A session over a scene that is already built.
    fn open_in(storage: &Shared, clock: Arc<ManualClock>, mut app: App) -> Self {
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
        let mut solo = Solo { store, seq: 0 };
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
        Self { app, solo, clock }
    }

    /// Steps `n` ticks the way the client does: each tick, then the drain,
    /// then a refresh if the store's answers asked for one.
    fn step(&mut self, n: u32) {
        for _ in 0..n {
            self.clock.advance_ms(TICK_MS);
            self.app.step_ticks(1);
            let store = &mut self.solo.store;
            meta_bridge::drain_with(&mut self.app.world, |r| {
                pollster::block_on(store.call(r.call.clone()))
            });
            if self.app.world.resource::<StoreCalls>().refresh {
                inventory_store::refresh_world(&mut self.app.world, &mut self.solo)
                    .expect("refresh");
            }
        }
    }

    /// Material the way the sim credits it (mining, the starter class's
    /// scrap steel): into the inventory, and noted for the next claim.
    fn pick_up(&mut self, material: &str, grams: u32) {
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

    /// Mined in the excavator: the alien is in one (so the claims are in
    /// its class), and the material is credited and noted.
    fn mine(&mut self, material: &str, grams: u32) {
        if !self
            .app
            .world
            .contains_resource::<fate_game::possess::Possession>()
        {
            let host = self
                .app
                .world
                .spawn(fate_game::possess::Possessable {
                    def: "possess.excavator".into(),
                    body: fate_sim::BodyHandle(0),
                    radius: 1.0,
                })
                .id();
            self.app
                .world
                .insert_resource(fate_game::possess::Possession {
                    slot: 0,
                    home: host,
                    host,
                    target: None,
                    hold_ticks: 0,
                    machine_until: None,
                    machine_ready_tick: 0,
                    needs_release: false,
                    transition: None,
                });
        }
        self.pick_up(material, grams);
    }

    /// Brings at least `wants` grams of each material into the store the
    /// way play does since FATE-136 part 2: debris claims for parts off
    /// vehicles the player does not own, one placement each.
    fn claim_debris_for(&mut self, wants: &[(&str, u32)]) {
        let (_, catalog, _) = meta_bridge::solo_parts();
        let start: Vec<u64> = wants.iter().map(|w| self.store_grams(w.0)).collect();
        let mut objects: Vec<&fate_meta::rules::DebrisDef> = catalog
            .debris
            .values()
            .filter(|d| d.class == fate_meta::DebrisClass::VehiclePart && !d.set_piece)
            .collect();
        objects.sort_by(|a, b| a.key.cmp(&b.key));
        let mut index = 0;
        loop {
            let short: Vec<&str> = wants
                .iter()
                .zip(&start)
                .filter(|((m, g), s0)| self.store_grams(m) < *s0 + u64::from(*g))
                .map(|((m, _), _)| *m)
                .collect();
            if short.is_empty() {
                return;
            }
            let d = objects
                .iter()
                .filter(|d| {
                    let p = fate_game::debris::preview(fate_meta::DebrisId::of(&d.key));
                    p.iter().any(|(m, _)| m == short[0])
                })
                .max_by_key(|d| {
                    fate_game::debris::preview(fate_meta::DebrisId::of(&d.key))
                        .iter()
                        .find(|(m, _)| m == short[0])
                        .map_or(0, |x| x.1)
                })
                .expect("an object that gives it");
            self.app
                .world
                .resource_mut::<inventory_store::SourceQueue>()
                .salvage
                .push(inventory_store::DebrisClaim::World {
                    world: 0xdeb,
                    placement: fate_meta::Placement {
                        chunk: fate_meta::ChunkCoord { x: 0, y: 0, z: 0 },
                        index,
                        piece: 0,
                        class: fate_meta::DebrisClass::VehiclePart,
                    },
                    object: fate_meta::DebrisId::of(&d.key),
                });
            index += 1;
            assert!(index < 30, "debris claims for {wants:?}");
            self.step(3);
        }
    }

    fn grams(&self, material: &str) -> u32 {
        self.app.world.resource::<Inventory>().grams(material)
    }

    fn store_grams(&mut self, material: &str) -> u64 {
        let Reply::Inventory(inv) = self.solo.call(Call::Inventory).unwrap() else {
            panic!("inventory")
        };
        inv.materials
            .iter()
            .find(|m| m.material == fate_meta::MaterialId::of(material))
            .map_or(0, |m| m.amount)
    }

    fn scan(&self) -> Vec<String> {
        pollster::block_on(self.solo.store.store().dupe_scan()).expect("scan")
    }

    fn refused(&self) -> Vec<(String, u32, Clamp)> {
        self.app
            .world
            .resource::<ScavengeEvents>()
            .events
            .iter()
            .filter_map(|e| match e {
                ScavengeEvent::Refused {
                    material,
                    grams,
                    why,
                } => Some((material.clone(), *grams, *why)),
                _ => None,
            })
            .collect()
    }
}

fn clock_ms(c: &ManualClock) -> u64 {
    fate_meta::rules::Clock::now_ms(c)
}

fn new_clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::new(1_798_416_000_000))
}

#[test]
fn a_craft_right_after_a_pickup_succeeds() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    s.app.world.resource_mut::<ScavengeEvents>().keep = true;
    s.step(120);
    // The starter kit has scrap steel but no rubber or polymer: they come
    // from debris claims (parts off a vehicle the player does not own).
    s.claim_debris_for(&[("mat.rubber", 5000), ("mat.polymer", 500)]);
    let (rubber, steel) = (
        s.store_grams("mat.rubber"),
        s.store_grams("mat.scrap_steel"),
    );
    // Scrap steel just earned and not claimed yet goes first.
    s.pick_up("mat.scrap_steel", 1500);
    let r = craft::recipe("recipe.tire.street.common").expect("the street tyre recipe");
    craft::start_craft_in(&mut s.app.world, r, Station::Workbench).expect("craft starts");
    // Nothing is waiting to be claimed: the craft sent it first.
    assert!(s.app.world.resource::<PendingClaim>().grams.is_empty());
    s.step(2);
    assert!(s.app.world.resource::<StoreCalls>().notices.is_empty());
    assert_eq!(s.refused(), vec![]);
    // The store spent them: the claim landed before the craft.
    assert_eq!(s.store_grams("mat.rubber"), rubber - 5000);
    assert_eq!(s.store_grams("mat.scrap_steel"), steel);
    // The tyres are made, but stay out of the inventory until delivery.
    let tyres = |s: &Session| {
        s.app
            .world
            .resource::<Inventory>()
            .items
            .iter()
            .filter(|i| i.archetype == "tire.street")
            .count()
    };
    assert_eq!(tyres(&s), 0);
    let wait = r.ticks();
    s.step(wait);
    assert_eq!(tyres(&s), 4);
    assert_eq!(s.app.world.resource::<CraftQueue>().delivered.len(), 4);
    assert_eq!(s.scan(), Vec::<String>::new());
    // And the four tyres are the store's.
    let ids: Vec<u64> = s.app.world.resource::<CraftQueue>().delivered.clone();
    let Reply::Inventory(inv) = s.solo.call(Call::Inventory).unwrap() else {
        panic!()
    };
    for id in ids {
        assert!(
            inv.items.iter().any(|i| i.id == id),
            "item {id} in the store"
        );
    }
}

#[test]
fn pickups_are_claimed_and_still_there_after_a_restart() {
    let storage = Shared::default();
    let clock = new_clock();
    let mut s = Session::open(&storage, clock.clone());
    // The starter kit's 50 kg.
    let kit = s.store_grams("mat.scrap_steel");
    s.step(60);
    s.pick_up("mat.scrap_steel", 3000);
    // Shown at once, claimed within the claim period.
    assert_eq!(s.grams("mat.scrap_steel") as u64, kit + 3000);
    s.step(CLAIM_EVERY_TICKS + 1);
    assert_eq!(s.store_grams("mat.scrap_steel"), kit + 3000);
    assert_eq!(
        s.grams("mat.scrap_steel") as u64,
        kit + 3000,
        "the refresh shows the store's"
    );
    // Earned, not claimed yet, at quit: the next session's first claim
    // must not overlap this one's, though its sim tick starts at 0 again.
    // A claim is checked against the time since the last one: two seconds
    // in the starter pickup allow five units of scrap steel.
    s.step(120);
    s.pick_up("mat.scrap_steel", 1000);
    inventory_store::flush_claim(&mut s.app.world);
    s.step(2);
    assert_eq!(s.store_grams("mat.scrap_steel"), kit + 4000);
    drop(s);
    let mut s = Session::open(&storage, clock);
    assert_eq!(s.grams("mat.scrap_steel") as u64, kit + 4000);
    s.app.world.resource_mut::<ScavengeEvents>().keep = true;
    s.step(120);
    s.pick_up("mat.scrap_steel", 2000);
    s.step(CLAIM_EVERY_TICKS + 1);
    assert_eq!(s.refused(), vec![]);
    assert_eq!(s.store_grams("mat.scrap_steel"), kit + 6000);
    assert_eq!(s.scan(), Vec::<String>::new());
}

#[test]
fn a_burst_too_big_for_its_window_waits_and_is_claimed_later() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    s.app.world.resource_mut::<ScavengeEvents>().keep = true;
    s.step(60);
    // 300 kg of iron ore mined in a second: far over 180 units a minute for
    // one second. The claim carries what its window allows (one second:
    // 180 / 60 x 1.25 = 3.75 units, 3,750 g), and the rest
    // waits: nothing is refused or lost.
    s.mine("mat.iron_ore", 300_000);
    inventory_store::flush_claim(&mut s.app.world);
    // Drained after this tick; the reply is read on the next.
    s.step(2);
    assert_eq!(s.refused(), vec![]);
    assert_eq!(s.store_grams("mat.iron_ore"), 3750);
    assert_eq!(s.grams("mat.iron_ore"), 300_000, "still shown");
    assert_eq!(
        s.app
            .world
            .resource::<PendingClaim>()
            .grams
            .get("mat.iron_ore"),
        Some(&296_250)
    );
    // The rest goes with the following claims, as their windows allow.
    s.step(100 * 60);
    assert_eq!(s.refused(), vec![]);
    assert_eq!(s.store_grams("mat.iron_ore"), 300_000);
    assert_eq!(s.grams("mat.iron_ore"), 300_000);
    assert!(s.app.world.resource::<PendingClaim>().grams.is_empty());
    assert_eq!(s.scan(), Vec::<String>::new());
}

#[test]
fn the_daily_cap_is_final() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    s.app.world.resource_mut::<ScavengeEvents>().keep = true;
    // Eight minutes in the excavator make 5,100 Common units plausible, 100
    // over the day's 5,000 (data/economy.ron).
    s.step(8 * 60 * 60);
    s.mine("mat.dirt", 4_000_000);
    s.mine("mat.sand", 1_100_000);
    inventory_store::flush_claim(&mut s.app.world);
    s.step(2);
    let refused: u32 = s.refused().iter().map(|r| r.1).sum();
    assert!(
        s.refused().iter().all(|r| r.2 == Clamp::Store),
        "{:?}",
        s.refused()
    );
    assert_eq!(refused, 100_000, "100 units over the cap, refused for good");
    let got = s.store_grams("mat.dirt") + s.store_grams("mat.sand");
    assert_eq!(got, 5_000_000);
    assert!(s.app.world.resource::<PendingClaim>().grams.is_empty());
    s.step(CLAIM_EVERY_TICKS + 2);
    assert_eq!(
        refused,
        s.refused().iter().map(|r| r.1).sum::<u32>(),
        "not retried"
    );
    assert_eq!(s.scan(), Vec::<String>::new());
}

#[test]
fn a_crafted_item_survives_a_restart() {
    let storage = Shared::default();
    let clock = new_clock();
    let mut s = Session::open(&storage, clock.clone());
    s.step(120);
    s.claim_debris_for(&[("mat.rubber", 6000), ("mat.polymer", 500)]);
    let r = craft::recipe("recipe.tire.all_terrain.common").expect("recipe");
    craft::start_craft_in(&mut s.app.world, r, Station::Workbench).expect("craft");
    s.step(r.ticks() + 2);
    let count = |s: &Session| {
        s.app
            .world
            .resource::<Inventory>()
            .items
            .iter()
            .filter(|i| i.archetype == "tire.all_terrain")
            .count()
    };
    let made = count(&s);
    // A craft makes four (the starter kit has no spares).
    assert_eq!(made, 4);
    drop(s);
    let s = Session::open(&storage, clock);
    assert_eq!(count(&s), made);
    assert_eq!(s.scan(), Vec::<String>::new());
}

#[test]
fn every_workbench_recipe_costs_the_same_in_the_store() {
    let (_, catalog, _) = meta_bridge::solo_parts();
    let defs = fate_game::items::MaterialDefs::builtin();
    for r in craft::recipes() {
        // Parts only: a refining recipe makes a material, and an output
        // with no part file (`winch.basic`) is not an item anywhere.
        if r.station != Station::Workbench
            || defs.get(&r.output).is_some()
            || fate_game::garage::library().part(&r.output).is_none()
        {
            continue;
        }
        let a = catalog
            .archetypes
            .get(&fate_meta::ArchetypeId::of(&r.output))
            .unwrap_or_else(|| panic!("{} is not a store archetype", r.output));
        let mut want: Vec<(fate_meta::MaterialId, u32)> = r
            .inputs
            .iter()
            .map(|(m, g)| (fate_meta::MaterialId::of(m), *g))
            .collect();
        want.sort();
        let mut got = a.base_cost.clone();
        got.sort();
        assert_eq!(got, want, "{}: the store's cost", r.id);
        assert_eq!(a.craft_count, r.count, "{}: items per craft", r.id);
        assert_eq!(
            a.common_needs_pattern, r.requires_pattern,
            "{}: the pattern rule",
            r.id
        );
    }
}

#[test]
fn a_mission_reward_rides_the_claims_and_replays() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    let source = fate_meta::LootSourceId::of("activity.scrapyard_brawl");
    s.step(60);
    // One item claim needs 60 / (6 x 1.25) = 8 s since the last claim.
    assert!(inventory_store::claim_items(&mut s.app.world, &[(source, 1)]).is_none());
    s.step(8 * 60);
    let kit = s.store_grams("mat.scrap_steel");
    s.pick_up("mat.scrap_steel", 1000);
    let (id, claim) =
        inventory_store::claim_items(&mut s.app.world, &[(source, 1)]).expect("claimed");
    assert_eq!(claim.request_id, id);
    assert_eq!(claim.materials.len(), 1, "the pending grams ride along");
    assert!(s.app.world.resource::<PendingClaim>().grams.is_empty());
    s.step(2);
    assert_eq!(s.store_grams("mat.scrap_steel"), kit + 1000);
    // Resending the same claim (after a restart) replays the grant.
    let first = s.solo.call(Call::ClaimSoloRewards {
        claim: claim.clone(),
    });
    let again = s.solo.call(Call::ClaimSoloRewards { claim });
    assert_eq!(first.unwrap(), again.unwrap());
    assert_eq!(
        s.store_grams("mat.scrap_steel"),
        kit + 1000,
        "not granted twice"
    );
    assert_eq!(s.scan(), Vec::<String>::new());
}

#[test]
fn mission_1_drives_the_starter_pickup_and_fits_through_the_store() {
    use fate_game::garage::{self, FieldToolkit, Fitted, GarageId};
    let mut app = App::new();
    fate_game::scenarios::make("m1.first_host")
        .expect("registered")
        .build(&mut app, 1);
    let storage = Shared::default();
    let mut s = Session::open_in(&storage, new_clock(), app);
    let Reply::Garage(g) = s.solo.call(Call::Garage).unwrap() else {
        panic!()
    };
    let starter = g.iter().find(|v| !v.loaner).expect("the starter pickup").id;
    assert!(inventory_store::bind_player_vehicle(&mut s.app.world));
    let v = fate_game::mission::player_vehicle(&s.app.world).expect("the pickup");
    let e = s.app.world.resource::<fate_game::vehicle::Vehicles>().0[v].entity;
    assert_eq!(s.app.world.get::<GarageId>(e), Some(&GarageId(starter)));
    // Every part is a store item; the tyres are the worn street tyres.
    let all = s.app.world.get::<Fitted>(e).expect("fitted").0.clone();
    let Reply::Inventory(inv) = s.solo.call(Call::Inventory).unwrap() else {
        panic!()
    };
    for item in all.values() {
        assert!(
            inv.items.iter().any(|i| i.id == item.instance_id),
            "{item:?}"
        );
    }
    let fitted: std::collections::BTreeMap<String, fate_game::items::ItemInstance> = all
        .into_iter()
        .filter(|(_, i)| i.archetype.starts_with("tire."))
        .collect();
    assert_eq!(fitted.len(), 4);
    for item in fitted.values() {
        let row = inv
            .items
            .iter()
            .find(|i| i.id == item.instance_id)
            .expect("a store item");
        assert_eq!(row.condition, 450);
        assert_eq!(item.archetype, "tire.street");
    }
    // Craft the all-terrain set (its rubber and polymer from debris
    // claims), then fit it.
    s.step(180);
    s.claim_debris_for(&[("mat.rubber", 6000), ("mat.polymer", 500)]);
    let r = craft::recipe("recipe.tire.all_terrain.common").expect("recipe");
    craft::start_craft_in(&mut s.app.world, r, Station::Workbench).expect("craft");
    s.step(r.ticks() + 2);
    let new: Vec<u64> = s.app.world.resource::<CraftQueue>().delivered.clone();
    assert_eq!(new.len(), 4);
    s.app.world.insert_resource(FieldToolkit(true));
    let anchors: Vec<String> = fitted.keys().cloned().collect();
    let swaps: Vec<(&str, u64)> = anchors
        .iter()
        .map(|a| a.as_str())
        .zip(new.iter().copied())
        .collect();
    let report = garage::fit(&mut s.app.world, v, &swaps).expect("fit");
    // The street tyres come back with their store ids.
    let old: std::collections::BTreeSet<u64> = fitted.values().map(|i| i.instance_id).collect();
    assert_eq!(
        report
            .removed
            .iter()
            .map(|i| i.instance_id)
            .collect::<std::collections::BTreeSet<_>>(),
        old
    );
    s.step(2);
    let Reply::Garage(g) = s.solo.call(Call::Garage).unwrap() else {
        panic!()
    };
    let car = g.iter().find(|x| x.id == starter).expect("the pickup");
    let on: std::collections::BTreeSet<u64> = car.fitted.iter().map(|f| f.1).collect();
    for id in &new {
        assert!(on.contains(id), "the store has new tyre {id} fitted");
    }
    for id in &old {
        assert!(!on.contains(id), "street tyre {id} came off in the store");
    }
    assert_eq!(s.scan(), Vec::<String>::new());
}

fn kill(s: &mut Session, n: u16) {
    s.app.world.init_resource::<fate_game::ai::HollowLedger>();
    *s.app
        .world
        .resource_mut::<fate_game::ai::HollowLedger>()
        .kills
        .entry("enemy.hollow_drone".into())
        .or_default() += n;
}

fn store_stuff(s: &mut Session) -> (usize, u64) {
    let Reply::Inventory(inv) = s.solo.call(Call::Inventory).unwrap() else {
        panic!()
    };
    (
        inv.items.len(),
        inv.materials.iter().map(|m| m.amount).sum(),
    )
}

#[test]
fn a_wave_drops_land_within_seconds_of_the_kills() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    s.step(120);
    // A claim has just gone out, so the window starts now: the worst case
    // for a wave.
    s.pick_up("mat.scrap_steel", 1000);
    inventory_store::flush_claim(&mut s.app.world);
    s.step(2);
    let before = store_stuff(&mut s);
    // A full spawn cap, killed at once.
    kill(&mut s, 24);
    let mut ticks = 0;
    let waiting = |s: &Session| {
        !s.app
            .world
            .resource::<fate_game::ai::HollowLedger>()
            .kills
            .is_empty()
            || !s
                .app
                .world
                .resource::<inventory_store::SourceQueue>()
                .counts
                .is_empty()
    };
    while waiting(&s) {
        s.step(1);
        ticks += 1;
        assert!(ticks < 40 * 60, "the kills are still waiting after 40 s");
    }
    s.step(2);
    // 24 kills at 75 a minute need 19.2 s of window; the first part goes
    // out after 2 s.
    assert!(ticks <= 20 * 60, "{} s", ticks / 60);
    let after = store_stuff(&mut s);
    assert!(
        after != before,
        "the store rolled drops: {before:?} -> {after:?}"
    );
    assert_eq!(s.scan(), Vec::<String>::new());
}

#[test]
fn an_impossible_kill_count_is_refused() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    s.step(60 * 60);
    let claim = |n: u16, start: u64, end: u64| fate_meta::SoloRewardClaim {
        request_id: request_id(8, 0, end as u32, u32::from(n)),
        start_tick: start,
        end_tick: end,
        vehicle_class: fate_meta::VehicleClass::of("vehicle.pickup_4x4_art"),
        materials: vec![],
        items: vec![fate_meta::ItemClaim {
            source: fate_meta::LootSourceId::of("enemy.hollow_drone"),
            count: n,
        }],
    };
    // A minute allows 75 kills (60 a minute with the 1.25 margin)...
    assert!(
        s.solo
            .call(Call::ClaimSoloRewards {
                claim: claim(75, 0, 3600)
            })
            .is_ok()
    );
    s.step(60 * 60);
    // ...and not 200.
    assert_eq!(
        s.solo
            .call(Call::ClaimSoloRewards {
                claim: claim(200, 3600, 7200)
            })
            .unwrap_err(),
        MetaError::Implausible
    );
}

#[test]
fn the_enemy_claim_rate_follows_the_spawn_cap() {
    let (rules, _, _) = meta_bridge::solo_parts();
    let rate = rules
        .economy
        .claim_rates
        .iter()
        .find(|r| r.0 == "enemy.")
        .map(|r| r.1)
        .expect("an enemy rate");
    let cap = fate_game::ai::hollow().spawn.max_active as f32;
    // A full cap cleared in 24 s (data/economy.ron).
    assert_eq!(rate, cap * 60.0 / 24.0);
}

#[test]
fn a_wave_drops_land_at_once_when_no_claim_went_out_recently() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    // 25 s since the last claim allow 31 kills.
    s.step(25 * 60);
    let before = store_stuff(&mut s);
    kill(&mut s, 24);
    s.step(3);
    assert!(
        s.app
            .world
            .resource::<inventory_store::SourceQueue>()
            .counts
            .is_empty()
    );
    assert_ne!(store_stuff(&mut s), before);
    assert_eq!(s.scan(), Vec::<String>::new());
}

/// Plays a scripted mission in store mode to completion: the scenario's
/// inputs each tick, the drain and refresh between ticks. Returns the tick
/// it completed on.
fn autoplay_in_store_mode(
    s: &mut Session,
    scenario: &mut dyn fate_game::scenarios::Scenario,
    limit: u32,
) -> u32 {
    inventory_store::bind_player_vehicle(&mut s.app.world);
    for t in 0..limit {
        let inputs = scenario.inputs(Tick(t));
        s.app
            .world
            .insert_resource(fate_core::CurrentInputs(inputs));
        s.step(1);
        let r = s.app.world.resource::<fate_game::mission::MissionRun>();
        if r.complete && r.cutscene.is_none() {
            return t;
        }
    }
    let r = s.app.world.resource::<fate_game::mission::MissionRun>();
    panic!(
        "not complete in {limit} ticks: beat {} objective {}, notices {:?}",
        r.beat,
        r.objective,
        s.app.world.resource::<StoreCalls>().notices
    );
}

/// After a scripted session: a clean dupe scan, the world's inventory and
/// garage are the store's, and all of it is there after reopening.
fn the_store_holds_the_session(storage: &Shared, s: Session) {
    assert_eq!(s.scan(), Vec::<String>::new());
    let clock = s.clock.clone();
    let mut s = s;
    inventory_store::flush_claim(&mut s.app.world);
    s.step(2);
    let mut world_inv = s.app.world.resource::<Inventory>().clone();
    // Grams still pending (more than their class may claim yet) are shown
    // but not the store's.
    for (k, g) in &s.app.world.resource::<PendingClaim>().grams {
        if let Some(have) = world_inv.materials.get_mut(k) {
            *have -= (*g).min(*have);
        }
    }
    world_inv.materials.retain(|_, g| *g > 0);
    let world_garage = s.app.world.resource::<fate_game::garage::Garage>().clone();
    drop(s);
    let s2 = Session::open(storage, clock);
    let inv = s2.app.world.resource::<Inventory>();
    assert_eq!(inv.materials, world_inv.materials);
    let ids = |i: &Inventory| {
        let mut v: Vec<u64> = i
            .items
            .iter()
            .filter(|i| i.flags & fate_game::items::item_flags::CARGO == 0)
            .map(|i| i.instance_id)
            .collect();
        v.sort();
        v
    };
    if ids(inv) != ids(&world_inv) {
        let show = |i: &Inventory| {
            i.items
                .iter()
                .map(|i| (i.instance_id, i.archetype.clone(), i.flags))
                .collect::<Vec<_>>()
        };
        eprintln!("world {:?}\nstore {:?}", show(&world_inv), show(inv));
    }
    assert_eq!(ids(inv), ids(&world_inv));
    let g = s2.app.world.resource::<fate_game::garage::Garage>();
    let vehicles = |g: &fate_game::garage::Garage| {
        g.vehicles
            .iter()
            .map(|v| {
                (
                    v.id,
                    v.state,
                    v.loadout
                        .fitted
                        .values()
                        .map(|i| i.instance_id)
                        .collect::<Vec<_>>(),
                )
            })
            .collect::<Vec<_>>()
    };
    assert_eq!(vehicles(g), vehicles(&world_garage));
    assert_eq!(s2.scan(), Vec::<String>::new());
}

/// Plays `scenario` in store mode on `storage` and checks the store holds
/// the session afterwards.
fn scripted(storage: &Shared, clock: Arc<ManualClock>, id: &str, limit: u32) -> u32 {
    let mut scenario = fate_game::scenarios::make(id).expect("registered");
    let mut app = App::new();
    scenario.build(&mut app, 1);
    let mut s = Session::open_in(storage, clock, app);
    let t = autoplay_in_store_mode(&mut s, scenario.as_mut(), limit);
    assert_eq!(
        s.app.world.resource::<StoreCalls>().notices,
        Vec::<String>::new()
    );
    let Reply::Garage(g) = s.solo.call(Call::Garage).unwrap() else {
        panic!()
    };
    assert_eq!(g.iter().filter(|v| !v.loaner).count(), 1, "one pickup");
    the_store_holds_the_session(storage, s);
    t
}

/// FATE-136 acceptance: a scripted Mission 1 and Mission 2 session in store
/// mode passes the dupe scan, and its inventory and garage are the store's
/// after every restart. Mission 2 runs on the profile Mission 1 left.
#[test]
#[cfg_attr(debug_assertions, ignore = "release only: about 32,000 ticks")]
fn missions_1_and_2_scripted_in_store_mode_pass_the_dupe_scan() {
    let storage = Shared::default();
    let clock = new_clock();
    let t1 = scripted(
        &storage,
        clock.clone(),
        "test.m1.autoplay",
        fate_game::scenarios::AUTOPLAY_TICKS,
    );
    eprintln!("Mission 1 complete in store mode at tick {t1}");
    // Mission 2 on the same profile, on the pickup Mission 1 left with its
    // all-terrain tyres (FATE-52).
    let t2 = scripted(&storage, clock, "test.m2.autoplay", 21_000);
    eprintln!("Mission 2 complete in store mode at tick {t2}");
}

#[test]
fn dismantle_goes_through_the_store() {
    let storage = Shared::default();
    let mut s = Session::open(&storage, new_clock());
    s.step(120);
    s.claim_debris_for(&[("mat.rubber", 6000), ("mat.polymer", 500)]);
    let r = craft::recipe("recipe.tire.all_terrain.common").expect("recipe");
    craft::start_craft_in(&mut s.app.world, r, Station::Workbench).expect("craft");
    s.step(r.ticks() + 2);
    let tyre = s.app.world.resource::<CraftQueue>().delivered[0];
    let before = s.grams("mat.rubber");
    let local = inventory_store::local(&s.app.world);
    let receipt = s.app.world.resource_scope(
        |w, mut g: bevy_ecs::world::Mut<fate_game::garage::Garage>| {
            let mut inv = w.resource_mut::<Inventory>();
            fate_game::garage::store::StoreGarage {
                garage: &mut g,
                inventory: &mut inv,
                cx: fate_game::garage::roster::Context {
                    rules: fate_game::garage::GarageRules::builtin(),
                    lib: fate_game::garage::library(),
                    tier: 0,
                },
                store: &mut s.solo,
                keys: fate_game::garage::store::Keys::solo(),
                local,
            }
            .dismantle(tyre)
        },
    );
    let receipt = receipt.expect("dismantle");
    assert!(!receipt.materials.is_empty());
    assert_eq!(receipt.pattern.dismantle_count, 1);
    assert!(s.grams("mat.rubber") > before, "materials came back");
    assert!(
        !s.app
            .world
            .resource::<Inventory>()
            .items
            .iter()
            .any(|i| i.instance_id == tyre)
    );
    assert_eq!(s.scan(), Vec::<String>::new());
}

/// FATE-140 in store mode: the store's systems (the bridge, the claims)
/// share data with no unordered system. The scenario-wide ambiguity test
/// never installs them, because headless scenes have no store.
#[test]
fn the_store_systems_have_no_ambiguous_order() {
    for id in ["m1.first_host", "test.m2.autoplay"] {
        let mut app = App::new();
        fate_game::scenarios::make(id)
            .expect("registered")
            .build(&mut app, 1);
        meta_bridge::install(&mut app);
        inventory_store::install(&mut app);
        app.fixed.initialize(&mut app.world).unwrap();
        let names: std::collections::HashMap<_, String> = app
            .fixed
            .systems()
            .unwrap()
            .map(|(k, sys)| (k, format!("{}", sys.name())))
            .collect();
        let found: Vec<String> = app
            .fixed
            .graph()
            .conflicting_systems()
            .iter()
            .map(|(a, b, _)| format!("{id}: {} and {}", names[a], names[b]))
            .collect();
        assert!(found.is_empty(), "{found:#?}");
    }
}

/// FATE-136 part 4b: in store mode the store rolls a scavenge. The node's
/// loot shows when it answers, a tick or so later; the last charge's debris
/// comes as material, not thrown-out pickups; and the store holds it all.
#[test]
fn scavenging_is_rolled_by_the_store() {
    let mut scenario = fate_game::scenarios::make("test.scavenge").expect("registered");
    let mut app = App::new();
    scenario.build(&mut app, 1);
    let storage = Shared::default();
    let mut s = Session::open_in(&storage, new_clock(), app);
    s.app.world.resource_mut::<ScavengeEvents>().keep = true;
    let before = store_stuff(&mut s);
    let ticks = scenario.default_ticks();
    let mut scavenged_at = vec![];
    let mut looted_at = vec![];
    for t in 0..ticks {
        let inputs = scenario.inputs(Tick(t));
        s.app
            .world
            .insert_resource(fate_core::CurrentInputs(inputs));
        let was = s
            .app
            .world
            .resource::<fate_game::scavenge::ScavengeStats>()
            .scavenged;
        let seen = s.app.world.resource::<ScavengeEvents>().events.len();
        s.step(1);
        if s.app
            .world
            .resource::<fate_game::scavenge::ScavengeStats>()
            .scavenged
            > was
        {
            scavenged_at.push(t);
        }
        for e in &s.app.world.resource::<ScavengeEvents>().events[seen..] {
            if let ScavengeEvent::Looted { rolls, .. } = e
                && !rolls.is_empty()
            {
                looted_at.push(t);
            }
        }
    }
    assert_eq!(scavenged_at.len(), 2, "both wrecks");
    assert_eq!(looted_at.len(), 2, "both wrecks' loot showed");
    for (a, b) in scavenged_at.iter().zip(&looted_at) {
        assert!(
            b > a && b - a <= 3 * 60,
            "the loot showed {} ticks after the scavenge",
            b - a
        );
    }
    assert_eq!(
        s.app
            .world
            .resource::<fate_game::scavenge::ScavengeStats>()
            .pickups_spawned,
        0,
        "no thrown-out debris: it came as material"
    );
    assert_ne!(store_stuff(&mut s), before, "the store rolled the loot");
    // The scene digs with the pickup, which can never claim dirt: the dirt
    // is refused (shown), not left pending for ever, and holds nothing else
    // back.
    s.step(60);
    inventory_store::flush_claim(&mut s.app.world);
    s.step(2);
    assert!(
        !s.app
            .world
            .resource::<PendingClaim>()
            .grams
            .contains_key("mat.dirt")
    );
    assert!(
        s.app
            .world
            .resource::<ScavengeEvents>()
            .events
            .iter()
            .any(|e| matches!(
                e,
                ScavengeEvent::Refused { material, why: Clamp::Store, .. } if material == "mat.dirt"
            )),
        "the dirt shows as refused"
    );
    assert_eq!(s.scan(), Vec::<String>::new());
    the_store_holds_the_session(&storage, s);
}

/// FATE-136: a part off the player's own vehicle is salvaged by the store,
/// once. Collected twice (a double pickup), and again after a reload, only
/// the first gives anything.
#[test]
fn an_own_part_is_salvaged_once() {
    use fate_game::garage::Fitted;
    let mut app = App::new();
    fate_game::scenarios::make("m1.first_host")
        .expect("registered")
        .build(&mut app, 1);
    let storage = Shared::default();
    let clock = new_clock();
    let mut s = Session::open_in(&storage, clock.clone(), app);
    assert!(inventory_store::bind_player_vehicle(&mut s.app.world));
    let v = fate_game::mission::player_vehicle(&s.app.world).expect("the pickup");
    let e = s.app.world.resource::<fate_game::vehicle::Vehicles>().0[v].entity;
    let part = s
        .app
        .world
        .get::<Fitted>(e)
        .expect("fitted")
        .0
        .values()
        .find(|i| i.archetype.starts_with("tire."))
        .map(|i| i.instance_id)
        .expect("a tyre");
    s.app.world.resource_mut::<ScavengeEvents>().keep = true;
    let steel = |s: &mut Session| s.store_grams("mat.rubber");
    let before = steel(&mut s);
    // The same part's pickup collected twice.
    for _ in 0..2 {
        s.app
            .world
            .resource_mut::<inventory_store::SourceQueue>()
            .salvage
            .push(inventory_store::DebrisClaim::Own(part));
    }
    s.step(3);
    let after = steel(&mut s);
    assert!(after > before, "the store gave the tyre's rubber back");
    assert_eq!(
        s.app.world.resource::<StoreCalls>().notices.len(),
        1,
        "the second is refused: {:?}",
        s.app.world.resource::<StoreCalls>().notices
    );
    drop(s);
    // After a reload, once more: refused.
    let mut app = App::new();
    fate_game::scenarios::make("m1.first_host")
        .expect("registered")
        .build(&mut app, 1);
    let mut s = Session::open_in(&storage, clock, app);
    s.app
        .world
        .resource_mut::<inventory_store::SourceQueue>()
        .salvage
        .push(inventory_store::DebrisClaim::Own(part));
    s.step(3);
    assert_eq!(steel(&mut s), after, "nothing more after the reload");
    assert_eq!(s.app.world.resource::<StoreCalls>().notices.len(), 1);
    assert_eq!(s.scan(), Vec::<String>::new());
}

/// The debris pickups on the ground: (world, placement, object).
fn debris_pickups(app: &mut App) -> Vec<(u64, fate_meta::Placement, fate_meta::DebrisId)> {
    use fate_game::scavenge::{Pickup, PickupContents};
    let mut q = app.world.query::<&Pickup>();
    let mut out: Vec<_> = q
        .iter(&app.world)
        .filter_map(|p| match &p.contents {
            PickupContents::Debris {
                world,
                placement,
                object,
                ..
            } => Some((*world, *placement, *object)),
            _ => None,
        })
        .collect();
    out.sort();
    out
}

/// What [`crash_debris_placed`] gives: the session and its debris pickups.
type Crashed = (
    Session,
    Vec<(u64, fate_meta::Placement, fate_meta::DebrisId)>,
);

/// Makes a vehicle's placement from its position, after the first tick.
type PlaceFn = fn(&mut bevy_ecs::world::World, fate_core::Vec3) -> fate_game::debris::Placed;

/// The crash scene in store mode, on `storage`, until the first part of
/// its vehicle (which the player does not own) has come off and lain its
/// 20 s: the debris pickups it left. `placed` replaces the vehicle's
/// placement after the first tick (a run-time spawn, say, or a forged one).
fn crash_debris_placed(
    storage: &Shared,
    clock: Arc<ManualClock>,
    placed: Option<PlaceFn>,
) -> Crashed {
    use fate_game::scenarios::{PickupTest, PickupTestKind, Scenario};
    let mut scene = PickupTest(PickupTestKind::Crash);
    let mut app = App::new();
    scene.build(&mut app, 1);
    let mut s = Session::open_in(storage, clock, app);
    let life = (fate_game::damage::DamageRules::builtin().debris_life_s * 60.0) as u32;
    let mut off = None;
    for t in 0..2400 {
        s.app
            .world
            .insert_resource(fate_core::CurrentInputs(scene.inputs(Tick(t))));
        s.step(1);
        if t == 0
            && let Some(f) = placed
        {
            let v = &s.app.world.resource::<fate_game::vehicle::Vehicles>().0[0];
            let (e, root) = (v.entity, v.assembly.root);
            let pos = s
                .app
                .world
                .resource::<fate_game::physics::Physics>()
                .world
                .body_state(root)
                .pos;
            let p = f(&mut s.app.world, pos);
            s.app.world.entity_mut(e).insert(p);
        }
        let first = !debris_pickups(&mut s.app).is_empty();
        if off.is_none()
            && s.app
                .world
                .query::<&fate_game::damage::Debris>()
                .iter(&s.app.world)
                .next()
                .is_some()
        {
            off = Some(t);
        }
        if first || off.is_some_and(|o| t > o + life + 2) {
            break;
        }
    }
    let found = debris_pickups(&mut s.app);
    (s, found)
}

/// [`crash_debris_placed`] with the scene's own placements: every part the
/// crash breaks has a store price.
fn crash_debris(storage: &Shared, clock: Arc<ManualClock>) -> Crashed {
    let (s, found) = crash_debris_placed(storage, clock, None);
    assert_eq!(
        s.app.world.resource::<fate_game::debris::Unpriced>().0,
        0,
        "every part the crash breaks has a store price"
    );
    (s, found)
}

/// FATE-136: a run-time spawn's placements are its session's. An enemy
/// whose part was claimed in session 1, and a new enemy in session 2 at
/// the same spawn index: both claims are granted, once each.
#[test]
fn a_run_time_spawn_is_claimed_once_per_session() {
    let storage = Shared::default();
    let clock = new_clock();
    let live: PlaceFn = fate_game::debris::place;
    let (mut s, first) = crash_debris_placed(&storage, clock.clone(), Some(live));
    let &(world1, placement, object) = first.first().expect("a debris pickup");
    let want = fate_game::debris::preview(object)
        .into_iter()
        .find(|m| m.0 == "mat.scrap_steel")
        .map_or(0, |m| u64::from(m.1));
    assert!(want > 0);
    let claim = |s: &mut Session, world| {
        s.app
            .world
            .resource_mut::<inventory_store::SourceQueue>()
            .salvage
            .push(inventory_store::DebrisClaim::World {
                world,
                placement,
                object,
            });
        s.step(3);
    };
    let before = s.store_grams("mat.scrap_steel");
    claim(&mut s, world1);
    claim(&mut s, world1);
    assert_eq!(
        s.store_grams("mat.scrap_steel") - before,
        want,
        "session 1: once"
    );
    drop(s);
    clock.advance_ms(60_000);
    let (mut s, second) = crash_debris_placed(&storage, clock, Some(live));
    let &(world2, placement2, object2) = second.first().expect("a debris pickup");
    assert_eq!(
        (placement2, object2),
        (placement, object),
        "the same spawn index"
    );
    assert_ne!(world2, world1, "in the session's own placement space");
    let before = s.store_grams("mat.scrap_steel");
    claim(&mut s, world2);
    claim(&mut s, world2);
    // Session 1's claim again, from session 2: still claimed.
    claim(&mut s, world1);
    assert_eq!(
        s.store_grams("mat.scrap_steel") - before,
        want,
        "session 2: once"
    );
    assert_eq!(s.scan(), Vec::<String>::new());
}

/// FATE-136: in store mode, debris the store cannot price grants nothing:
/// a vehicle placed outside the world's grid sheds its part, and no pickup
/// of any kind appears; it is counted (and logged).
#[test]
fn unpriced_debris_grants_nothing() {
    let storage = Shared::default();
    let far: PlaceFn = |_, _| fate_game::debris::Placed {
        chunk: fate_meta::ChunkCoord {
            x: i32::MAX,
            y: 0,
            z: 0,
        },
        index: 0,
        live: false,
    };
    let (mut s, found) = crash_debris_placed(&storage, new_clock(), Some(far));
    assert!(found.is_empty());
    let mut q = s.app.world.query::<&fate_game::scavenge::Pickup>();
    assert_eq!(
        q.iter(&s.app.world).count(),
        0,
        "no material pickups either"
    );
    assert!(s.app.world.resource::<fate_game::debris::Unpriced>().0 >= 1);
}

/// FATE-136 part 2, the dupe-scan cases: a part that comes off a vehicle
/// the player does not own leaves a debris pickup naming its world,
/// placement and catalog object. Claimed twice (a double pickup), and
/// again after a reload, only the first gives anything; a forged placement
/// is refused; a set piece claimed under a second placement is refused.
#[test]
fn a_world_object_is_claimed_once() {
    let storage = Shared::default();
    let clock = new_clock();
    let (mut s, found) = crash_debris(&storage, clock.clone());
    let &(world, placement, object) = found.first().expect("a debris pickup");
    assert_eq!(placement.class, fate_meta::DebrisClass::VehiclePart);
    let steel = |s: &mut Session| s.store_grams("mat.scrap_steel");
    let before = steel(&mut s);
    for _ in 0..2 {
        s.app
            .world
            .resource_mut::<inventory_store::SourceQueue>()
            .salvage
            .push(inventory_store::DebrisClaim::World {
                world,
                placement,
                object,
            });
    }
    s.step(3);
    let after = steel(&mut s);
    let want = fate_game::debris::preview(object)
        .into_iter()
        .find(|m| m.0 == "mat.scrap_steel")
        .map_or(0, |m| u64::from(m.1));
    assert!(want > 0);
    assert_eq!(
        after - before,
        want,
        "the store gave the catalog's share once"
    );
    assert!(
        s.app.world.resource::<StoreCalls>().notices.is_empty(),
        "the second is dropped quietly: {:?}",
        s.app.world.resource::<StoreCalls>().notices
    );
    // Forged: a made-up placement outside the grid, the wrong class.
    let (rules, _, _) = meta_bridge::solo_parts();
    let edge = rules.economy.debris_grid_half_chunks;
    for p in [
        fate_meta::Placement {
            chunk: fate_meta::ChunkCoord {
                x: edge,
                y: 0,
                z: 0,
            },
            ..placement
        },
        fate_meta::Placement {
            class: fate_meta::DebrisClass::Prop,
            ..placement
        },
    ] {
        assert_eq!(fate_game::debris::claimable(p, "tire.street"), None);
        let req = s.solo.next_req();
        assert_eq!(
            s.solo.call(Call::ClaimDebris {
                req,
                world,
                placement: p,
                object,
            }),
            Err(MetaError::Implausible),
            "{p:?}"
        );
    }
    // A set piece (the locomotive's bogie) under two placements.
    let bogie = fate_meta::DebrisId::of("locomotive.bogie_f");
    let at = |index| fate_meta::Placement { index, ..placement };
    let req = s.solo.next_req();
    assert!(
        s.solo
            .call(Call::ClaimDebris {
                req,
                world,
                placement: at(40),
                object: bogie,
            })
            .is_ok()
    );
    let req = s.solo.next_req();
    assert_eq!(
        s.solo.call(Call::ClaimDebris {
            req,
            world,
            placement: at(41),
            object: bogie,
        }),
        Err(MetaError::Conflict)
    );
    let after = steel(&mut s);
    drop(s);
    // Reload: the same scene breaks the same part at the same placement,
    // and its claim is refused.
    let (mut s, again) = crash_debris(&storage, clock);
    assert_eq!(again, found, "the same placements after a reload");
    let had = steel(&mut s);
    assert!(had >= after);
    s.app
        .world
        .resource_mut::<inventory_store::SourceQueue>()
        .salvage
        .push(inventory_store::DebrisClaim::World {
            world,
            placement,
            object,
        });
    s.step(3);
    assert_eq!(steel(&mut s), had, "nothing more after the reload");
    let req = s.solo.next_req();
    assert_eq!(
        s.solo.call(Call::ClaimDebris {
            req,
            world,
            placement: at(42),
            object: bogie,
        }),
        Err(MetaError::Conflict),
        "the set piece after the reload"
    );
    assert_eq!(s.scan(), Vec::<String>::new());
}

/// Runs `f` on a [`fate_game::garage::store::StoreGarage`] over the session.
fn with_store_garage<R>(
    s: &mut Session,
    f: impl FnOnce(&mut fate_game::garage::store::StoreGarage) -> R,
) -> R {
    let local = inventory_store::local(&s.app.world);
    let solo = &mut s.solo;
    s.app.world.resource_scope(
        |w, mut g: bevy_ecs::world::Mut<fate_game::garage::Garage>| {
            let mut inv = w.resource_mut::<Inventory>();
            let mut sg = fate_game::garage::store::StoreGarage {
                garage: &mut g,
                inventory: &mut inv,
                cx: fate_game::garage::roster::Context {
                    rules: fate_game::garage::GarageRules::builtin(),
                    lib: fate_game::garage::library(),
                    tier: 0,
                },
                store: solo,
                keys: fate_game::garage::store::Keys::solo(),
                local,
            };
            f(&mut sg)
        },
    )
}

/// The store's items, as the store sees them.
fn store_items(s: &mut Session) -> Vec<fate_meta::ItemView> {
    let Reply::Inventory(inv) = s.solo.call(Call::Inventory).unwrap() else {
        panic!("inventory")
    };
    inv.items
}

/// FATE-136, the Phase 2 gate's pattern session, scripted the way a player
/// plays it in store mode: scavenge wrecks; kill Hollow drones until three
/// Uncommon copies of one craftable part drop; dismantle the three, which
/// unlocks its pattern and its copies' perks; finish the Water Works (the
/// Smelter); mine bauxite and refine aluminium; craft the part at Uncommon
/// with a chosen perk through the store; tune it; repair a worn starter
/// tyre. Every step is the store's, and the dupe scan is clean.
#[test]
fn the_pattern_session_scavenges_unlocks_crafts_tunes_and_repairs() {
    use fate_meta::{ArchetypeId, Rarity, Utility};
    let (_, catalog, _) = meta_bridge::solo_parts();
    let keys = fate_game::garage::store::Keys::solo();
    // 1. Scavenge the scene's two wrecks.
    let mut scenario = fate_game::scenarios::make("test.scavenge").expect("registered");
    let mut app = App::new();
    scenario.build(&mut app, 1);
    craft::install(&mut app);
    let storage = Shared::default();
    let mut s = Session::open_in(&storage, new_clock(), app);
    let rubber = s.store_grams("mat.rubber");
    for t in 0..scenario.default_ticks() {
        s.app
            .world
            .insert_resource(fate_core::CurrentInputs(scenario.inputs(Tick(t))));
        s.step(1);
    }
    s.step(60);
    assert!(s.store_grams("mat.rubber") > rubber, "the wrecks' rubber");
    // 2. Kill drones until three Uncommon copies of one craftable part.
    let craftable = |a: ArchetypeId| {
        catalog.archetypes.get(&a).is_some_and(|d| {
            craft::recipes()
                .iter()
                .any(|r| r.output == d.key && r.rarity == Rarity::Common)
        })
    };
    let mut copies: Vec<fate_meta::ItemView> = vec![];
    for wave in 0.. {
        assert!(wave < 80, "no three Uncommon copies in {wave} waves");
        kill(&mut s, 24);
        let mut ticks = 0;
        while !s
            .app
            .world
            .resource::<fate_game::ai::HollowLedger>()
            .kills
            .is_empty()
            || !s
                .app
                .world
                .resource::<inventory_store::SourceQueue>()
                .counts
                .is_empty()
        {
            s.step(30);
            ticks += 30;
            assert!(ticks < 60 * 60);
        }
        s.step(2);
        let mut by: std::collections::BTreeMap<ArchetypeId, Vec<fate_meta::ItemView>> =
            Default::default();
        for i in store_items(&mut s) {
            if i.rarity == Rarity::Uncommon && i.equipped_on.is_none() && craftable(i.archetype) {
                by.entry(i.archetype).or_default().push(i);
            }
        }
        if let Some(v) = by.into_values().find(|v| v.len() >= 3) {
            copies = v;
            break;
        }
    }
    let archetype = copies[0].archetype;
    let key = catalog.archetypes[&archetype].key.clone();
    eprintln!("three Uncommon {key}");
    // 3. Dismantle the three copies: the pattern unlocks, with their perks.
    for c in &copies[..3] {
        with_store_garage(&mut s, |g| g.dismantle(c.id)).expect("dismantle");
    }
    inventory_store::refresh_world(&mut s.app.world, &mut s.solo).expect("refresh");
    let pattern = s
        .app
        .world
        .resource::<craft::StorePatterns>()
        .patterns
        .iter()
        .find(|p| p.archetype == archetype)
        .cloned()
        .expect("a pattern");
    assert!(pattern.unlocked, "three dismantles unlock it");
    assert!(!pattern.unlocked_perks.is_empty(), "with the copies' perks");
    // No Smelter yet: nothing above Common to offer.
    assert!(craft::pattern_offers(&s.app.world).is_empty());
    // 4. The Water Works: Mission 2's rewards, contributed; the Smelter.
    let mut calls = fate_game::project::ProjectCalls::default();
    let reward: Vec<(String, u16)> = ["steel", "polymer", "wire"]
        .iter()
        .map(|m| (format!("mission.m2_running_water.{m}"), 1))
        .collect();
    let mut ticks = 0;
    while !fate_game::project::step(&mut s.app.world, &mut calls, "project.water_works", &reward) {
        s.step(1);
        ticks += 1;
        assert!(ticks < 120 * 60, "the Water Works is not done");
    }
    inventory_store::refresh_world(&mut s.app.world, &mut s.solo).expect("refresh");
    let utilities = s.app.world.resource::<craft::StorePatterns>().utilities;
    assert_ne!(utilities & Utility::Smelter.bit(), 0, "the Smelter");
    // 5. Aluminium: mine bauxite in the excavator, refine six at the Smelter.
    s.step(10 * 60);
    s.mine("mat.bauxite", 24_000);
    inventory_store::flush_claim(&mut s.app.world);
    s.step(2);
    assert_eq!(s.store_grams("mat.bauxite"), 24_000);
    let refine = craft::recipe("refine.aluminium").expect("refine.aluminium");
    // Dismantling Uncommon copies gave some back already.
    let aluminium = s.store_grams("mat.aluminium");
    for _ in 0..6 {
        craft::start_craft_in(&mut s.app.world, refine, Station::Smelter).expect("refine");
        s.step(refine.ticks() + 2);
    }
    assert_eq!(s.store_grams("mat.aluminium"), aluminium + 6_000);
    // 6. The Uncommon craft, with a chosen perk.
    let offer = craft::pattern_offers(&s.app.world)
        .into_iter()
        .find(|o| o.archetype == key && o.rarity == Rarity::Uncommon)
        .expect("an Uncommon offer");
    assert_eq!(offer.columns, 1);
    let wants: Vec<(&str, u32)> = offer
        .inputs
        .iter()
        .filter(|(m, _)| m != "mat.aluminium")
        .map(|(m, g)| (m.as_str(), *g))
        .collect();
    s.claim_debris_for(&wants);
    let perk = offer.perks.last().expect("a perk").clone();
    let before: std::collections::BTreeSet<u64> =
        store_items(&mut s).iter().map(|i| i.id).collect();
    let done = craft::start_pattern_craft_in(&mut s.app.world, &key, Rarity::Uncommon, &[&perk])
        .expect("the pattern craft starts");
    let wait = done - s.app.world.resource::<Tick>().0;
    s.step(wait + 2);
    let made: Vec<fate_meta::ItemView> = store_items(&mut s)
        .into_iter()
        .filter(|i| !before.contains(&i.id))
        .collect();
    assert!(!made.is_empty(), "the store made the items");
    for i in &made {
        assert_eq!((i.archetype, i.rarity), (archetype, Rarity::Uncommon));
        let chosen: Vec<String> = i
            .perks
            .iter()
            .filter_map(|c| keys.perk_key(c.options[usize::from(c.selected)]))
            .collect();
        assert_eq!(chosen, vec![perk.clone()], "the chosen perk");
    }
    assert!(
        s.app
            .world
            .resource::<Inventory>()
            .items
            .iter()
            .any(|i| i.instance_id == made[0].id && i.rarity == Rarity::Uncommon),
        "delivered at Uncommon"
    );
    // A perk the pattern lacks, or two for one column, is refused.
    assert!(matches!(
        craft::start_pattern_craft_in(&mut s.app.world, &key, Rarity::Uncommon, &["perk.none"]),
        Err(craft::CraftError::Perks(_))
    ));
    // 7. Tune it one level (two units of aluminium).
    let level = with_store_garage(&mut s, |g| g.tune(made[0].id, "grip")).expect("tune");
    assert_eq!(level, 1);
    assert_eq!(
        s.store_grams("mat.aluminium"),
        aluminium,
        "four for the craft, two for the tune"
    );
    // 8. Repair a worn starter tyre.
    let worn = store_items(&mut s)
        .into_iter()
        .find(|i| i.condition < 1000)
        .expect("a worn starter tyre");
    let c = with_store_garage(&mut s, |g| g.repair(worn.id)).expect("repair");
    assert_eq!(c, 1000);
    assert_eq!(s.scan(), Vec::<String>::new());
}
