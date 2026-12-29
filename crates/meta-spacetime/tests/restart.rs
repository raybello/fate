//! FATE-53, the Phase 2 gate's persistence row: the SpacetimeDB backend
//! restarts and the player's progress is still there.
//!
//! `tools/dev/spacetime.sh restart-test` (the `spacetime` CI job) starts a
//! second, persistent server (on disk) with the production build (the
//! game's content), and runs this. Play runs at real time, because the
//! store checks claims against wall time and the production build has no
//! dev clock: the test takes about a minute.
//! The test plays a scripted store session through the game's bridge (the
//! same `fate_game` code the clients run, against `SpacetimeStore`):
//!
//! 1. scavenge: three wreck scavenges claimed and rolled by the store;
//! 2. craft: street tyres from the rolled rubber and polymer;
//! 3. a garage change: the starter pickup renamed;
//! 4. a settlement project: the Water Works, from Mission 2's rewards;
//! 5. a world edit: a crater, saved through the backend's world calls
//!    (`world_meta::MetaWorldStore`).
//!
//! It then stops the server process and starts it again on the same data,
//! signs in as the same identity from a new connection, attaches a fresh
//! client, and checks that the inventory, the garage, the project and its
//! utilities, and the crater are all intact, and that the dupe scan is
//! clean. Without `FATE_SPACETIME_RESTART_URL` it skips.

use std::process::Command;
use std::time::{SystemTime, UNIX_EPOCH};

use fate_core::App;
use fate_game::craft::{self, CraftQueue, RecipeTicks, Station};
use fate_game::garage::roster::{GarageOp, GarageStore};
use fate_game::garage::store::{Keys, MetaCall, StoreGarage, StoreMode};
use fate_game::inventory_store::{self, ClaimClock, StoreCalls};
use fate_game::items::Inventory;
use fate_game::meta_bridge::{self, MetaRequests, request_id};
use fate_game::world_meta::MetaWorldStore;
use fate_meta::wire::{Call, Reply};
use fate_meta::*;
use fate_meta_spacetime::SpacetimeStore;
use fate_sim::PhysicsWorld;

struct Env {
    url: String,
    db: String,
    owner: String,
    script: String,
}

fn env() -> Option<Env> {
    Some(Env {
        url: std::env::var("FATE_SPACETIME_RESTART_URL").ok()?,
        db: std::env::var("FATE_SPACETIME_RESTART_DB")
            .unwrap_or_else(|_| "fate-meta-restart".into()),
        owner: std::env::var("FATE_SPACETIME_OWNER_TOKEN").expect("FATE_SPACETIME_OWNER_TOKEN"),
        script: std::env::var("FATE_SPACETIME_SCRIPT").expect("FATE_SPACETIME_SCRIPT"),
    })
}

/// The store's calls for the garage and the refresh, on one session.
struct Remote<'a> {
    store: &'a SpacetimeStore,
    s: Session,
    nonce: u64,
    seq: u32,
}

impl MetaCall for Remote<'_> {
    fn next_req(&mut self) -> RequestId {
        self.seq += 1;
        request_id(self.nonce ^ 0x9a7a6e, 0, 0, self.seq)
    }
    fn call(&mut self, call: Call) -> Result<Reply, MetaError> {
        pollster::block_on(fate_meta::wire::call_store(self.store, &self.s, call))
    }
}

/// A client on Mission 1's map, in store mode against `store`.
struct Client<'a> {
    app: App,
    remote: Remote<'a>,
}

impl<'a> Client<'a> {
    fn start(store: &'a SpacetimeStore, s: Session, nonce: u64) -> Self {
        let mut app = App::new();
        fate_game::scenarios::make("m1.first_host")
            .expect("registered")
            .build(&mut app, 1);
        if !app.world.contains_resource::<CraftQueue>() {
            craft::install(&mut app);
        }
        meta_bridge::install(&mut app);
        inventory_store::install(&mut app);
        app.world.insert_resource(MetaRequests::new(nonce));
        app.world.insert_resource(StoreMode(true));
        let mut remote = Remote {
            store,
            s,
            nonce,
            seq: 0,
        };
        let Reply::Account(a) = remote.call(Call::Account).expect("account") else {
            panic!("account")
        };
        app.world
            .insert_resource(ClaimClock::after(a.last_claim_tick, 0));
        inventory_store::refresh_world(&mut app.world, &mut remote).expect("refresh");
        Self { app, remote }
    }

    /// `secs` of play, the store answering after every tick, at real time:
    /// the store checks wall time against the ticks claimed, and the
    /// production build (the game's content) has no dev clock.
    fn run(&mut self, secs: u32) {
        let until = std::time::Instant::now() + std::time::Duration::from_secs(u64::from(secs));
        for _ in 0..secs * fate_core::TICK_HZ {
            self.app.step_ticks(1);
            meta_bridge::drain_blocking(&mut self.app.world, self.remote.store, &self.remote.s);
            if self.app.world.resource::<StoreCalls>().refresh {
                inventory_store::refresh_world(&mut self.app.world, &mut self.remote)
                    .expect("refresh");
            }
        }
        std::thread::sleep(until.saturating_duration_since(std::time::Instant::now()));
    }

    /// Claims `sources` (each once), waiting for a window long enough.
    fn claim(&mut self, sources: &[(&str, u16)]) {
        let ids: Vec<(LootSourceId, u16)> = sources
            .iter()
            .map(|(k, n)| (LootSourceId::of(k), *n))
            .collect();
        for _ in 0..60 {
            if inventory_store::claim_items(&mut self.app.world, &ids).is_some() {
                self.run(1);
                return;
            }
            self.run(1);
        }
        panic!("no claim window for {sources:?}");
    }

    fn inventory(&mut self) -> fate_meta::Inventory {
        let Reply::Inventory(v) = self.remote.call(Call::Inventory).expect("inventory") else {
            panic!("inventory")
        };
        v
    }

    fn names(&mut self) -> Vec<String> {
        let Reply::Garage(g) = self.remote.call(Call::Garage).expect("garage") else {
            panic!("garage")
        };
        let mut v: Vec<String> = g
            .into_iter()
            .filter(|v| !v.loaner)
            .map(|v| v.name)
            .collect();
        v.sort();
        v
    }

    fn grams(&mut self, m: &str) -> u64 {
        self.inventory()
            .materials
            .iter()
            .find(|x| x.material == MaterialId::of(m))
            .map_or(0, |x| x.amount)
    }

    /// The ground's density and material at `at`.
    fn ground(&mut self, at: fate_core::origin::WorldPos) -> (f32, String) {
        let mut t = self.app.world.resource_mut::<fate_game::terrain::Terrain>();
        t.world.load(fate_world::voxel::ChunkCoord::new(
            at.chunk.x, at.chunk.y, at.chunk.z,
        ));
        let (d, m) = t.world.sample(at);
        (d, format!("{m:?}"))
    }
}

/// What the session left, to check after the restart.
#[derive(Debug, PartialEq)]
struct Left {
    items: Vec<(ItemId, ArchetypeId, Rarity)>,
    materials: Vec<(MaterialId, u64)>,
    names: Vec<String>,
    utilities: u32,
    project_done: bool,
}

fn left(c: &mut Client) -> Left {
    let inv = c.inventory();
    let mut items: Vec<(ItemId, ArchetypeId, Rarity)> = inv
        .items
        .iter()
        .map(|i| (i.id, i.archetype, i.rarity))
        .collect();
    items.sort();
    let materials: Vec<(MaterialId, u64)> = inv
        .materials
        .iter()
        .map(|m| (m.material, m.amount))
        .collect();
    let Reply::Account(a) = c.remote.call(Call::Account).expect("account") else {
        panic!("account")
    };
    let p = pollster::block_on(
        c.remote
            .store
            .project_progress(&c.remote.s, ProjectId::of("project.water_works")),
    )
    .expect("progress");
    Left {
        items,
        materials,
        names: c.names(),
        utilities: a.utilities,
        project_done: p.done,
    }
}

fn server(script: &str, arg: &str) {
    let status = Command::new("bash")
        .arg(script)
        .arg(arg)
        .status()
        .expect("run the spacetime script");
    assert!(status.success(), "spacetime.sh {arg}");
}

#[test]
fn the_backend_restarts_with_the_session_intact() {
    let Some(e) = env() else {
        eprintln!("skipped: FATE_SPACETIME_RESTART_URL is not set");
        return;
    };
    let nonce = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .expect("clock")
        .as_millis() as u64;
    let subject = format!("restart-{nonce}");
    let store = SpacetimeStore::new(&e.url, &e.db).with_service_token(e.owner.clone());
    let s = pollster::block_on(store.sign_in(Credential::Dev {
        subject: subject.clone(),
        display_name: "Restart".into(),
    }))
    .expect("sign in");
    let token = store.token_of(&subject).expect("the subject's token");
    let mut c = Client::start(&store, s, nonce);
    c.run(2);

    // 1. Scavenge: three wrecks, rolled by the store.
    let rubber = c.grams("mat.rubber");
    c.claim(&[("salvage.wreck", 3)]);
    assert!(c.grams("mat.rubber") > rubber, "the wrecks' rubber");

    // 2. Craft street tyres from it.
    let r = craft::recipe("recipe.tire.street.common").expect("recipe");
    craft::start_craft_in(&mut c.app.world, r, Station::Workbench).expect("craft");
    let secs = r.ticks() / fate_core::TICK_HZ + 2;
    c.run(secs);
    let delivered = c.app.world.resource::<CraftQueue>().delivered.clone();
    assert_eq!(delivered.len(), 4, "four tyres");

    // 3. The starter pickup renamed.
    let local = inventory_store::local(&c.app.world);
    {
        let Client { app, remote } = &mut c;
        app.world.resource_scope(
            |w, mut g: bevy_ecs::world::Mut<fate_game::garage::Garage>| {
                let id = g.vehicles.first().expect("the starter pickup").id;
                let mut inv = w.resource_mut::<Inventory>();
                StoreGarage {
                    garage: &mut g,
                    inventory: &mut inv,
                    cx: fate_game::garage::roster::Context {
                        rules: fate_game::garage::GarageRules::builtin(),
                        lib: fate_game::garage::library(),
                        tier: 0,
                    },
                    store: remote,
                    keys: Keys::solo(),
                    local,
                }
                .apply(&GarageOp::Rename {
                    vehicle: id,
                    name: "Survivor".into(),
                })
                .expect("rename");
            },
        );
    }

    // 4. The Water Works, from Mission 2's rewards.
    let mut calls = fate_game::project::ProjectCalls::default();
    let reward: Vec<(String, u16)> = ["steel", "polymer", "wire"]
        .iter()
        .map(|m| (format!("mission.m2_running_water.{m}"), 1))
        .collect();
    let mut tries = 0;
    while !fate_game::project::step(&mut c.app.world, &mut calls, "project.water_works", &reward) {
        c.run(1);
        tries += 1;
        assert!(tries < 120, "the Water Works is not done");
    }

    // 5. A crater, saved through the backend.
    let id = {
        let Client { app, remote } = &mut c;
        let mut ws = MetaWorldStore::new(remote.store, remote.s, nonce);
        fate_game::terrain::attach_world_store(app, &mut ws, None).expect("a world")
    };
    let v = fate_game::mission::player_vehicle(&c.app.world).expect("the pickup");
    let root = c.app.world.resource::<fate_game::vehicle::Vehicles>().0[v]
        .assembly
        .root;
    let pos = c
        .app
        .world
        .resource::<fate_game::physics::Physics>()
        .world
        .body_state(root)
        .pos
        + fate_core::Vec3::new(0.0, -0.5, 6.0);
    let at = c
        .app
        .world
        .get_resource::<fate_core::origin::WorldOrigin>()
        .copied()
        .unwrap_or_default()
        .to_world(pos);
    let before = c.ground(at);
    fate_game::terrain::blast(&mut c.app.world, pos, 400.0).expect("a crater");
    c.run(1);
    let crater = c.ground(at);
    assert_ne!(crater, before, "the blast moved the ground");
    {
        let Client { app, remote } = &mut c;
        let mut ws = MetaWorldStore::new(remote.store, remote.s, nonce);
        fate_game::terrain::save_world_now(app, &mut ws).expect("the world saved");
    }
    let was = left(&mut c);
    assert!(was.names.contains(&"Survivor".to_string()));
    assert!(was.project_done && was.utilities & Utility::Water.bit() != 0);
    for id in &delivered {
        assert!(
            was.items.iter().any(|i| i.0 == *id),
            "tyre {id} in the store"
        );
    }
    drop(c);
    drop(store);

    // The backend restarts.
    server(&e.script, "persist-down");
    server(&e.script, "persist-up");

    // A new connection, the same identity; a fresh client.
    let store = SpacetimeStore::new(&e.url, &e.db).with_service_token(e.owner.clone());
    let s = pollster::block_on(store.sign_in(Credential::Token(token))).expect("sign in again");
    let mut c = Client::start(&store, s, nonce + 1);
    let now = left(&mut c);
    assert_eq!(now.items, was.items, "the items");
    assert_eq!(now.materials, was.materials, "the materials");
    assert_eq!(now.names, was.names, "the garage");
    assert_eq!(now.utilities, was.utilities, "the settlement's utilities");
    assert!(now.project_done, "the project");
    {
        let Client { app, remote } = &mut c;
        let mut ws = MetaWorldStore::new(remote.store, remote.s, nonce + 1);
        let again =
            fate_game::terrain::attach_world_store(app, &mut ws, Some(&id)).expect("attach");
        assert_eq!(again, id, "the same world");
    }
    assert_eq!(c.ground(at), crater, "the crater");
    let scan = pollster::block_on(store.dupe_scan()).expect("dupe scan");
    assert_eq!(scan, Vec::<String>::new(), "the dupe scan");
}
