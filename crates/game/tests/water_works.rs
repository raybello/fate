//! FATE-52 PR 5b: Mission 2's water works through the store. The reward
//! rides the scavenge claims, the contribution completes the project, the
//! store unlocks Water and the smelter, and a restart with the saved calls
//! replays the store's answers instead of granting or taking twice. With
//! the store mode off the objective is met at once (the headless scenes).

use std::sync::Arc;

use fate_core::{App, Tick};
use fate_game::garage::store::{MetaCall, StoreMode};
use fate_game::inventory_store::{self, ClaimClock, StoreCalls};
use fate_game::items::Inventory;
use fate_game::meta_bridge::{self, MetaRequests, request_id};
use fate_game::project::{self, ProjectCalls};
use fate_game::scavenge::ScavengeEvents;
use fate_meta::wire::{Call, Reply};
use fate_meta::{MetaError, ProjectId, RequestId, Utility};
use fate_meta_memory::persist::{MemoryStorage, SoloStorage, SoloStore};
use fate_meta_memory::{ManualClock, MemoryConfig, TestVerifier};

const TICK_MS: u64 = 17;
const PROJECT: &str = "project.water_works";

fn reward() -> Vec<(String, u16)> {
    ["steel", "wire", "polymer"]
        .iter()
        .map(|m| (format!("mission.m2_running_water.{m}"), 1))
        .collect()
}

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

struct Session {
    app: App,
    solo: Solo,
    clock: Arc<ManualClock>,
}

impl Session {
    fn open(storage: &Shared, clock: Arc<ManualClock>, nonce: u64) -> Self {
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
        let mut app = App::new();
        app.world.insert_resource(Inventory::default());
        app.world.init_resource::<ScavengeEvents>();
        meta_bridge::install(&mut app);
        inventory_store::install(&mut app);
        app.world.insert_resource(MetaRequests::new(nonce));
        app.world.insert_resource(StoreMode(true));
        let Reply::Account(a) = solo.call(Call::Account).unwrap() else {
            panic!("account")
        };
        app.world
            .insert_resource(ClaimClock::after(a.last_claim_tick, 0));
        inventory_store::refresh_world(&mut app.world, &mut solo).expect("refresh");
        Self { app, solo, clock }
    }

    /// One tick, the objective's step after it (as `mission_post` runs it),
    /// then the client's drain. Returns whether the objective is met.
    fn tick(&mut self, calls: &mut ProjectCalls) -> bool {
        self.clock.advance_ms(TICK_MS);
        self.app.step_ticks(1);
        let met = project::step(&mut self.app.world, calls, PROJECT, &reward());
        let store = &mut self.solo.store;
        meta_bridge::drain_with(&mut self.app.world, |r| {
            pollster::block_on(store.call(r.call.clone()))
        });
        if self.app.world.resource::<StoreCalls>().refresh {
            inventory_store::refresh_world(&mut self.app.world, &mut self.solo).expect("refresh");
        }
        met
    }

    fn run_until_met(&mut self, calls: &mut ProjectCalls, cap: u32) -> u32 {
        for k in 0..cap {
            if self.tick(calls) {
                return k;
            }
        }
        panic!("not met in {cap} ticks: {calls:?}");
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

    fn utilities(&mut self) -> u32 {
        let Reply::Account(a) = self.solo.call(Call::Account).unwrap() else {
            panic!("account")
        };
        a.utilities
    }
}

fn new_clock() -> Arc<ManualClock> {
    Arc::new(ManualClock::new(1_798_416_000_000))
}

#[test]
fn the_reward_builds_the_water_works_once() {
    let storage = Shared::default();
    let clock = new_clock();
    let mut s = Session::open(&storage, clock.clone(), 7);
    let steel0 = s.store_grams("mat.scrap_steel");
    let mut calls = ProjectCalls::default();
    // The reward waits for the claim window (3 items: 24 s since the
    // last claim), then the claim and the contribution take a tick each.
    let ticks = s.run_until_met(&mut calls, 60 * 60);
    assert!(
        ticks > 20 * 60,
        "met after {ticks} ticks, before the window"
    );
    assert!(calls.done() && calls.granted);
    let p = calls.progress.clone().expect("progress");
    assert_eq!(p.project, ProjectId::of(PROJECT));
    assert_eq!(
        project::hud_line(&calls, PROJECT),
        "scrap steel 200 / 200, copper wire 80 / 80, polymer 40 / 40"
    );
    // The store unlocked Water and the smelter on the account, and the
    // materials went in: the steel is back to the starter kit's.
    let water = Utility::Water.bit() | Utility::Smelter.bit();
    assert_eq!(s.utilities() & water, water);
    assert_eq!(s.store_grams("mat.scrap_steel"), steel0);
    assert_eq!(s.store_grams("mat.copper_wire"), 0);

    // A restart with the saved calls: they go again unchanged, the store
    // replays its answers, and nothing is granted or taken twice.
    let saved = ProjectCalls {
        progress: None,
        ..calls.clone()
    };
    // The calls go through the save file (RON, u128 request ids) intact.
    let mut file = fate_game::save::SaveFile::new(Inventory::default());
    file.missions.insert(
        "m2_running_water".into(),
        fate_game::save::MissionSave {
            checkpoint_beat: 3,
            checkpoint_area: "pump_yard".into(),
            loadout: vec![],
            complete: false,
            project: saved.clone(),
        },
    );
    let text = file.to_text().expect("ron");
    let back = fate_game::save::SaveFile::from_text(&text).expect("parse");
    let saved = back.missions["m2_running_water"].project.clone();
    assert_eq!(saved.claim, calls.claim);
    assert_eq!(saved.contribute, calls.contribute);
    drop(s);
    let mut s = Session::open(&storage, clock, 8);
    let mut again = saved.resumed();
    s.run_until_met(&mut again, 10);
    assert!(again.done());
    assert_eq!(s.store_grams("mat.scrap_steel"), steel0);
    assert_eq!(s.store_grams("mat.copper_wire"), 0);
    assert_eq!(s.utilities() & water, water);
}

#[test]
fn without_the_store_the_objective_is_met_at_once() {
    let mut app = App::new();
    app.world.insert_resource(Inventory::default());
    app.world.insert_resource(StoreMode(false));
    meta_bridge::install(&mut app);
    app.step_ticks(1);
    let mut calls = ProjectCalls::default();
    assert!(project::step(
        &mut app.world,
        &mut calls,
        PROJECT,
        &reward()
    ));
    assert!(app.world.resource::<MetaRequests>().is_empty());
    let _ = app.world.resource::<Tick>();
}
