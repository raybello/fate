//! FATE-136, the Phase 2 gate's persistence line: a scripted client session
//! quits and restarts, and the inventory, the garage, the settlement and
//! the world edits are all still there. The client's persistence
//! (`demo::persist::ClientPersist`, the code `Demo` runs) is driven headless,
//! in the two orders the clients attach their stores:
//!
//! - **native**: the save, then the solo store, then the world store, on
//!   files (`FileStore`, the solo store's slots beside the saves,
//!   `FileWorldStore`), as `fate-client-native` does;
//! - **web**: the solo store, then the save, then the world store, on slot
//!   stores (IndexedDB on the page; memory here), as `web.rs` does.
//!
//! Each runs the session, quits (the journal compacted, the save and the
//! world flushed), restarts the client on the same storage, and checks
//! everything came back. It then restarts the store alone (the backend)
//! under a live client, and checks the same.

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use fate_client_web::demo::persist::ClientPersist;
use fate_client_web::demo::solo_meta::SlotStorage;
use fate_core::App;
use fate_game::garage::roster::{GarageOp, GarageStore};
use fate_game::garage::store::{Keys, MetaCall, StoreGarage};
use fate_game::items::Inventory;
use fate_game::save::{MemoryStore, SaveError, SaveStore};
use fate_meta::Utility;
use fate_meta::wire::{Call, Reply};
use fate_meta_memory::ManualClock;
use fate_world::persist::{
    Append, ChunkKey, EditRecord, MemoryWorldStore, StoreError, WorldId, WorldKind, WorldMeta,
    WorldProfile, WorldStore,
};

const SCENE: &str = "m1.first_host";

/// A save store whose slots outlive the client (the page's IndexedDB).
#[derive(Clone, Default)]
struct Slots(Rc<RefCell<MemoryStore>>);

impl SaveStore for Slots {
    fn load_text(&mut self, slot: &str) -> Result<Option<String>, SaveError> {
        self.0.borrow_mut().load_text(slot)
    }
    fn store_text(&mut self, slot: &str, text: &str) -> Result<(), SaveError> {
        self.0.borrow_mut().store_text(slot, text)
    }
}

/// A world store that outlives the client.
#[derive(Clone, Default)]
struct Worlds(Rc<RefCell<MemoryWorldStore>>);

impl WorldStore for Worlds {
    fn create_world(
        &mut self,
        seed: u64,
        gen_version: u32,
        kind: WorldKind,
        profile: WorldProfile,
    ) -> Result<WorldId, StoreError> {
        self.0
            .borrow_mut()
            .create_world(seed, gen_version, kind, profile)
    }
    fn world(&mut self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError> {
        self.0.borrow_mut().world(id)
    }
    fn chunks(&mut self, id: &WorldId) -> Result<Vec<ChunkKey>, StoreError> {
        self.0.borrow_mut().chunks(id)
    }
    fn append_edits(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
        edits: &[EditRecord],
    ) -> Result<Append, StoreError> {
        self.0.borrow_mut().append_edits(id, chunk, from_seq, edits)
    }
    fn edits_since(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        from_seq: u64,
    ) -> Result<Vec<(u64, EditRecord)>, StoreError> {
        self.0.borrow_mut().edits_since(id, chunk, from_seq)
    }
    fn put_snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
        upto_seq: u64,
        bytes: &[u8],
    ) -> Result<(), StoreError> {
        self.0.borrow_mut().put_snapshot(id, chunk, upto_seq, bytes)
    }
    fn snapshot(
        &mut self,
        id: &WorldId,
        chunk: ChunkKey,
    ) -> Result<Option<(u64, Vec<u8>)>, StoreError> {
        self.0.borrow_mut().snapshot(id, chunk)
    }
    fn prune(&mut self, id: &WorldId, chunk: ChunkKey, upto_seq: u64) -> Result<(), StoreError> {
        self.0.borrow_mut().prune(id, chunk, upto_seq)
    }
}

/// Where a client keeps its things between runs.
enum Storage {
    /// Files in a directory, as the native client.
    Native(std::path::PathBuf),
    /// Slot stores, as the web client.
    Web {
        saves: Slots,
        meta: Slots,
        worlds: Worlds,
    },
}

impl Storage {
    fn native(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("fate-restart-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("temp dir");
        Self::Native(dir)
    }

    fn web() -> Self {
        Self::Web {
            saves: Slots::default(),
            meta: Slots::default(),
            worlds: Worlds::default(),
        }
    }

    fn save(&self) -> Box<dyn SaveStore> {
        match self {
            Self::Native(dir) => Box::new(fate_game::save::FileStore::new(dir.clone())),
            Self::Web { saves, .. } => Box::new(saves.clone()),
        }
    }

    fn meta(&self) -> Box<dyn fate_meta_memory::persist::SoloStorage> {
        let slots: Box<dyn SaveStore> = match self {
            Self::Native(dir) => Box::new(fate_game::save::FileStore::new(dir.clone())),
            Self::Web { meta, .. } => Box::new(meta.clone()),
        };
        Box::new(SlotStorage::new(slots, "profile-0"))
    }

    fn worlds(&self) -> Box<dyn WorldStore> {
        match self {
            Self::Native(dir) => {
                Box::new(fate_world::persist::FileWorldStore::new(dir.join("worlds")))
            }
            Self::Web { worlds, .. } => Box::new(worlds.clone()),
        }
    }
}

impl Drop for Storage {
    fn drop(&mut self) {
        if let Self::Native(dir) = self {
            let _ = std::fs::remove_dir_all(dir);
        }
    }
}

/// A running client: the scene and its persistence.
struct Client {
    app: App,
    persist: ClientPersist,
    clock: Arc<ManualClock>,
}

impl Client {
    /// Starts the client on `storage`, attaching the stores in its order.
    fn start(storage: &Storage, clock: &Arc<ManualClock>) -> Self {
        let mut app = App::new();
        fate_game::scenarios::make(SCENE)
            .expect("registered")
            .build(&mut app, 1);
        let mut persist = ClientPersist::new(SCENE);
        match storage {
            Storage::Native(_) => {
                persist.attach_save(&mut app, storage.save()).expect("save");
                persist
                    .attach_meta_with_clock(&mut app, storage.meta(), "profile-0", clock.clone())
                    .expect("store");
            }
            Storage::Web { .. } => {
                persist
                    .attach_meta_with_clock(&mut app, storage.meta(), "profile-0", clock.clone())
                    .expect("store");
                persist.attach_save(&mut app, storage.save()).expect("save");
            }
        }
        persist
            .attach_world_store(&mut app, storage.worlds())
            .expect("world store")
            .expect("the mission keeps a world");
        Self {
            app,
            persist,
            clock: clock.clone(),
        }
    }

    /// One frame of `n` ticks, then the store's answers and the autosave.
    fn run(&mut self, n: u32) {
        for _ in 0..n {
            // Real time passes with the ticks (the store checks it).
            self.clock.advance_ms(17);
            self.app.step_ticks(1);
            self.persist.drain(&mut self.app);
            self.persist.autosave(&mut self.app, 1.0 / 60.0);
        }
    }

    /// Quits as the native client does: the pending claim and the journal
    /// folded into the snapshot, then the save and the world flushed.
    fn quit(mut self) {
        self.persist.compact_meta(&mut self.app);
        self.persist.save_now(&mut self.app).expect("save at quit");
    }

    fn store(&mut self) -> &mut dyn MetaCall {
        self.persist.meta().expect("a solo store")
    }

    fn store_grams(&mut self, material: &str) -> u64 {
        let Reply::Inventory(inv) = self.store().call(Call::Inventory).expect("inventory") else {
            panic!("inventory")
        };
        inv.materials
            .iter()
            .find(|m| m.material == fate_meta::MaterialId::of(material))
            .map_or(0, |m| m.amount)
    }

    fn garage_names(&mut self) -> Vec<String> {
        let Reply::Garage(g) = self.store().call(Call::Garage).expect("garage") else {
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

    fn camp(&self) -> u32 {
        self.app
            .world
            .get_resource::<fate_game::settlement::Settlements>()
            .map_or(0, |s| s.camp().utilities)
    }

    /// The terrain's density and material at `at`, loading its chunk.
    fn ground(&mut self, at: fate_core::origin::WorldPos) -> (f32, String) {
        let mut t = self.app.world.resource_mut::<fate_game::terrain::Terrain>();
        t.world.load(fate_world::voxel::ChunkCoord::new(
            at.chunk.x, at.chunk.y, at.chunk.z,
        ));
        let (d, m) = t.world.sample(at);
        (d, format!("{m:?}"))
    }
}

/// What the session leaves behind, to check after a restart.
#[derive(Debug, PartialEq)]
struct Left {
    steel: u64,
    names: Vec<String>,
    camp: u32,
    crater: (f32, String),
}

/// The scripted session: earn scrap steel and claim it, rename the starter
/// pickup through the store, add the camp's water, and blast a crater.
fn play(c: &mut Client) -> (Left, fate_core::origin::WorldPos) {
    c.run(120);
    let steel = c.store_grams("mat.scrap_steel");
    // A part off a vehicle the player does not own, claimed from the store.
    c.app
        .world
        .resource_mut::<fate_game::inventory_store::SourceQueue>()
        .salvage
        .push(fate_game::inventory_store::DebrisClaim::World {
            world: 0x5e55,
            placement: fate_meta::Placement {
                chunk: fate_meta::ChunkCoord { x: 0, y: 0, z: 0 },
                index: 0,
                piece: 0,
                class: fate_meta::DebrisClass::VehiclePart,
            },
            object: fate_meta::DebrisId::of("tire.street"),
        });
    c.run(3);
    assert!(c.store_grams("mat.scrap_steel") > steel, "claimed");
    // Renamed through the store.
    let local = fate_game::inventory_store::local(&c.app.world);
    let Client { app, persist, .. } = c;
    let meta = persist.meta().expect("store");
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
                store: meta,
                keys: Keys::solo(),
                local,
            }
            .apply(&GarageOp::Rename {
                vehicle: id,
                name: "Old Blue".into(),
            })
            .expect("rename");
        },
    );
    // The camp's water (a settlement record in the save).
    c.app
        .world
        .resource_mut::<fate_game::settlement::Settlements>()
        .grant_camp(Utility::Water);
    // A crater six metres ahead of the pickup.
    let v = fate_game::mission::player_vehicle(&c.app.world).expect("the pickup");
    let root = c.app.world.resource::<fate_game::vehicle::Vehicles>().0[v]
        .assembly
        .root;
    let pos = {
        use fate_sim::PhysicsWorld;
        c.app
            .world
            .resource::<fate_game::physics::Physics>()
            .world
            .body_state(root)
            .pos
    } + fate_core::Vec3::new(0.0, -0.5, 6.0);
    let at = c
        .app
        .world
        .get_resource::<fate_core::origin::WorldOrigin>()
        .copied()
        .unwrap_or_default()
        .to_world(pos);
    let before = c.ground(at);
    fate_game::terrain::blast(&mut c.app.world, pos, 400.0).expect("a crater");
    c.run(2);
    let crater = c.ground(at);
    assert_ne!(crater, before, "the blast moved the ground");
    (c.left(at), at)
}

impl Client {
    fn left(&mut self, at: fate_core::origin::WorldPos) -> Left {
        Left {
            steel: self.store_grams("mat.scrap_steel"),
            names: self.garage_names(),
            camp: self.camp(),
            crater: self.ground(at),
        }
    }
}

fn session_survives_restarts(storage: Storage) {
    let clock = Arc::new(ManualClock::new(1_798_416_000_000));
    let mut c = Client::start(&storage, &clock);
    let (left, at) = play(&mut c);
    assert!(left.names.contains(&"Old Blue".to_string()));
    assert_ne!(left.camp & Utility::Water.bit(), 0);
    c.quit();
    // The client restarts on the same storage.
    let mut c = Client::start(&storage, &clock);
    c.run(2);
    let back = c.left(at);
    assert_eq!(back.steel, left.steel, "the inventory");
    assert_eq!(back.names, left.names, "the garage");
    assert_eq!(back.camp, left.camp, "the settlement");
    assert_eq!(back.crater, left.crater, "the world edit");
    // The store (the backend) restarts under a live client: reopened from
    // its storage, it answers the same.
    c.persist
        .attach_meta_with_clock(&mut c.app, storage.meta(), "profile-0", clock.clone())
        .expect("the store reopens");
    c.run(2);
    let again = c.left(at);
    assert_eq!((again.steel, &again.names), (left.steel, &left.names));
    // The world store restarts too: a third client start reads the edits.
    c.quit();
    let mut c = Client::start(&storage, &clock);
    c.run(2);
    assert_eq!(
        c.left(at).crater,
        left.crater,
        "the world edit, third start"
    );
    assert_eq!(c.store_grams("mat.scrap_steel"), left.steel);
}

#[test]
fn a_native_client_restarts_with_everything() {
    session_survives_restarts(Storage::native("native"));
}

#[test]
fn a_web_client_restarts_with_everything() {
    session_survives_restarts(Storage::web());
}
