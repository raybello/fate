//! The client's persistence (FATE-136): the save slot, the solo store and
//! the world store a scene is attached to, and how they load, autosave,
//! answer the store's requests and flush at quit. It needs no renderer, so
//! a headless test drives the same code the native and web clients run
//! (`tests/restart.rs`). [`super::Demo`] holds one and delegates to it.

use fate_core::{App, Tick};
use fate_game::items::Inventory;
use fate_game::mission;
use fate_game::save::{SLOT0, SaveFile, SaveStore};
use fate_game::scavenge::ScavengeStats;

use super::solo_meta;

/// A save store attached to a scene's inventory.
struct SaveLink {
    store: Box<dyn SaveStore>,
    /// `ScavengeStats::generation` at the last save.
    saved_gen: u64,
    /// The mission checkpoint at the last save (FATE-37).
    saved_checkpoint: Option<(usize, String)>,
    /// Seconds since the last save.
    since_s: f64,
}

/// Seconds between saves while the inventory keeps changing.
const SAVE_EVERY_S: f64 = 1.0;

/// A scene's save, solo store and world store.
pub struct ClientPersist {
    /// The scene's id, for its save slot.
    scenario: String,
    save: Option<SaveLink>,
    /// The player's world store (FATE-47), once attached.
    world_store: Option<Box<dyn fate_world::persist::WorldStore>>,
    /// The world the save names.
    save_world_id: Option<fate_world::persist::WorldId>,
    /// The solo store (FATE-136), once attached.
    meta: Option<solo_meta::SoloMeta>,
}

impl ClientPersist {
    /// Nothing attached yet, for scene `scenario`.
    pub fn new(scenario: &str) -> Self {
        Self {
            scenario: scenario.to_string(),
            save: None,
            world_store: None,
            save_world_id: None,
            meta: None,
        }
    }

    /// The solo store, once attached.
    pub fn meta(&mut self) -> Option<&mut solo_meta::SoloMeta> {
        self.meta.as_mut()
    }

    /// The store answers this frame's requests; the replies arrive at the
    /// start of the next tick. Once read, the inventory and garage follow
    /// the store (FATE-136 part 3a, store mode only).
    pub fn drain(&mut self, app: &mut App) {
        if let Some(m) = self.meta.as_mut() {
            m.drain(&mut app.world);
            let w = &mut app.world;
            if fate_game::inventory_store::active(w)
                && w.get_resource::<fate_game::inventory_store::StoreCalls>()
                    .is_some_and(|c| c.refresh)
                && let Err(e) = fate_game::inventory_store::refresh_world(w, m)
            {
                tracing::warn!("inventory not refreshed from the store: {e}");
            }
        }
    }

    /// The save slot this scene uses. Missions keep slot 0 (the player's
    /// game); every other scene with an inventory has its own, so a test
    /// scene never overwrites the mission or loads its save (playtest
    /// finding 16).
    pub fn save_slot(&self, app: &App) -> String {
        if app.world.contains_resource::<mission::MissionRun>() {
            SLOT0.to_string()
        } else {
            format!("scene.{}", self.scenario)
        }
    }

    /// Attaches a save store to the scene's inventory, if it has one
    /// (`test.scavenge`): loads the scene's slot ([`Self::save_slot`]) into
    /// it now, then saves whenever it changes, at most once a second.
    /// Returns whether a save was loaded.
    pub fn attach_save(
        &mut self,
        app: &mut App,
        mut store: Box<dyn SaveStore>,
    ) -> Result<bool, String> {
        if app.world.get_resource::<Inventory>().is_none() {
            return Ok(false);
        }
        let loaded = store
            .load(&self.save_slot(app))
            .map_err(|e| e.to_string())?;
        let found = loaded.is_some();
        // A new profile has nothing to import into the solo store (FATE-136):
        // the store's starter kit is its start.
        if !found {
            app.world
                .insert_resource(fate_game::garage::store::MetaImported(true));
        }
        if let Some(s) = &loaded {
            self.save_world_id = s.world.clone();
        }
        if let Some(s) = loaded {
            if app.world.contains_resource::<mission::MissionRun>() {
                // Mission scenes resume at the saved checkpoint (FATE-37).
                mission::resume(app, &s);
            } else {
                *app.world.resource_mut::<Inventory>() = s.inventory;
                // A scene with a garage loads its saved one (FATE-98).
                if app.world.contains_resource::<fate_game::garage::Garage>()
                    && s.garage != fate_game::garage::Garage::default()
                {
                    app.world.insert_resource(s.garage);
                }
                app.world
                    .insert_resource(fate_game::garage::store::MetaImported(s.meta_imported));
            }
        }
        self.save = Some(SaveLink {
            store,
            saved_gen: Self::inventory_generation(app),
            saved_checkpoint: Self::checkpoint(app),
            since_s: 0.0,
        });
        Ok(found)
    }

    /// Attaches the player's solo store (FATE-136) for profile `profile`,
    /// persisted in `storage`: from now on it answers the scene's store
    /// requests after every frame. A scene without the request bridge gets
    /// it (it does nothing until a system asks). The request ids are keyed
    /// on this session, so they never repeat an earlier session's.
    pub fn attach_meta(
        &mut self,
        app: &mut App,
        storage: Box<dyn fate_meta_memory::persist::SoloStorage>,
        profile: &str,
    ) -> Result<(), String> {
        let meta = solo_meta::SoloMeta::open(storage, profile)?;
        let nonce = fate_meta::rules::Clock::now_ms(&solo_meta::WallClock);
        self.attach_opened(app, meta, nonce)
    }

    /// [`ClientPersist::attach_meta`] on `clock` (a test's manual clock).
    #[allow(
        dead_code,
        reason = "the restart test's; fate-client-native compiles this file too"
    )]
    pub fn attach_meta_with_clock(
        &mut self,
        app: &mut App,
        storage: Box<dyn fate_meta_memory::persist::SoloStorage>,
        profile: &str,
        clock: std::sync::Arc<dyn fate_meta::rules::Clock>,
    ) -> Result<(), String> {
        let nonce = clock.now_ms();
        let meta = solo_meta::SoloMeta::open_with_clock(storage, profile, clock)?;
        self.attach_opened(app, meta, nonce)
    }

    /// Attaches an opened store whose session nonce is `nonce`.
    pub fn attach_opened(
        &mut self,
        app: &mut App,
        meta: solo_meta::SoloMeta,
        nonce: u64,
    ) -> Result<(), String> {
        if !app
            .world
            .contains_resource::<fate_game::meta_bridge::MetaRequests>()
        {
            fate_game::meta_bridge::install(app);
        }
        if !app
            .world
            .contains_resource::<fate_game::inventory_store::PendingClaim>()
        {
            fate_game::inventory_store::install(app);
        }
        let mut reqs = app
            .world
            .resource_mut::<fate_game::meta_bridge::MetaRequests>();
        if reqs.is_empty() {
            reqs.nonce = nonce;
        }
        self.meta = Some(meta);
        // From here the inventory and the garage are the store's (FATE-136
        // part 3b): headless scenes never get here, so they keep the local
        // path.
        app.world
            .insert_resource(fate_game::garage::store::StoreMode(true));
        self.start_claims(app)?;
        self.sync_meta(app)
    }

    /// Starts this session's claim windows after the store's last claim
    /// (FATE-136 part 3a): the sim tick restarts at 0 each session.
    fn start_claims(&mut self, app: &mut App) -> Result<(), String> {
        use fate_game::garage::store::MetaCall;
        let Some(meta) = self.meta.as_mut() else {
            return Ok(());
        };
        let fate_meta::wire::Reply::Account(a) = meta
            .call(fate_meta::wire::Call::Account)
            .map_err(|e| e.to_string())?
        else {
            return Err("account: unexpected reply".into());
        };
        let tick = app.world.get_resource::<Tick>().map_or(0, |t| t.0);
        app.world
            .insert_resource(fate_game::inventory_store::ClaimClock::after(
                a.last_claim_tick,
                tick,
            ));
        Ok(())
    }

    /// With the garage going through the store (FATE-136,
    /// [`fate_game::garage::store::StoreMode`]): imports the save's garage
    /// and inventory into the store once, then loads the store's into the
    /// world. Does nothing while the store mode is off.
    fn sync_meta(&mut self, app: &mut App) -> Result<(), String> {
        use fate_game::garage::store::{self, Keys, MetaImported, StoreMode};
        let w = &mut app.world;
        let (Some(meta), true) = (
            self.meta.as_mut(),
            w.get_resource::<StoreMode>().is_some_and(|m| m.0),
        ) else {
            return Ok(());
        };
        w.init_resource::<fate_game::garage::Garage>();
        w.init_resource::<Inventory>();
        // Only a loaded save that predates the store is imported (no save:
        // `attach_save` marks it done; no save store: nothing to import).
        if w.get_resource::<MetaImported>().is_some_and(|m| !m.0) {
            let cap_g = fate_game::items::ScavengeRules::builtin().material_cap_g;
            let imp = store::solo_import(
                Keys::solo(),
                w.resource::<fate_game::garage::Garage>(),
                w.resource::<Inventory>(),
                cap_g,
            );
            let r = meta.import(&imp)?;
            for d in &r.dropped {
                tracing::warn!("save import left out {d}");
            }
            // The save's vehicles take their store ids, keeping their charge.
            store::renumber(&mut w.resource_mut::<fate_game::garage::Garage>(), &r);
            w.insert_resource(MetaImported(true));
        }
        fate_game::inventory_store::refresh_world(w, meta).map_err(|e| e.to_string())?;
        // The mission's vehicle is the store's (the starter pickup in
        // Mission 1).
        fate_game::inventory_store::bind_player_vehicle(w);
        Ok(())
    }

    /// Folds the solo store's journal into its snapshot (on quit). In store
    /// mode the pending scavenge claim goes first, so nothing picked up is
    /// lost (FATE-136 part 3a).
    pub fn compact_meta(&mut self, app: &mut App) {
        fate_game::inventory_store::flush_claim(&mut app.world);
        if let Some(m) = self.meta.as_mut() {
            m.drain(&mut app.world);
            if let Err(e) = m.compact() {
                tracing::warn!("solo store not compacted: {e}");
            }
        }
    }

    /// Attaches the player's world store on the solo map (mission scenes
    /// with terrain): the terrain persists its edits from now on, in the
    /// world the save names or a new one (FATE-47, FATE-52). Attach after
    /// [`Demo::attach_save`] and before play. Returns the world id, or
    /// `None` in scenes that keep no world.
    pub fn attach_world_store(
        &mut self,
        app: &mut App,
        mut store: Box<dyn fate_world::persist::WorldStore>,
    ) -> Result<Option<fate_world::persist::WorldId>, String> {
        if !app.world.contains_resource::<mission::MissionRun>()
            || !app.world.contains_resource::<fate_game::terrain::Terrain>()
        {
            return Ok(None);
        }
        let id =
            fate_game::terrain::attach_world_store(app, &mut *store, self.save_world_id.as_ref())
                .map_err(|e| e.to_string())?;
        self.world_store = Some(store);
        // The save names the world from now on.
        if self.save_world_id.as_ref() != Some(&id) {
            self.save_world_id = Some(id.clone());
            self.save_now(app)?;
        }
        Ok(Some(id))
    }

    /// Writes the inventory to the attached store now (on exit).
    pub fn save_now(&mut self, app: &mut App) -> Result<(), String> {
        if let Some(store) = self.world_store.as_mut() {
            fate_game::terrain::save_world_now(app, &mut **store).map_err(|e| e.to_string())?;
        }
        let gen_now = Self::inventory_generation(app);
        let Some(inv) = app.world.get_resource::<Inventory>().cloned() else {
            return Ok(());
        };
        let file = if app.world.contains_resource::<mission::MissionRun>() {
            mission::save_file(&app.world)
        } else {
            let mut f = SaveFile::new(inv);
            if let Some(g) = app.world.get_resource::<fate_game::garage::Garage>() {
                f.garage = g.clone();
            }
            f.meta_imported = app
                .world
                .get_resource::<fate_game::garage::store::MetaImported>()
                .is_some_and(|m| m.0);
            f
        };
        let checkpoint = Self::checkpoint(app);
        let slot = self.save_slot(app);
        let Some(link) = self.save.as_mut() else {
            return Ok(());
        };
        link.store.store(&slot, &file).map_err(|e| e.to_string())?;
        link.saved_gen = gen_now;
        link.saved_checkpoint = checkpoint;
        link.since_s = 0.0;
        Ok(())
    }

    fn inventory_generation(app: &App) -> u64 {
        use std::hash::{Hash, Hasher};
        let scavenged = app
            .world
            .get_resource::<ScavengeStats>()
            .map_or(0, |s| s.generation);
        // A garage change (a rename, a swap, a pick) saves too (FATE-98).
        let Some(g) = app.world.get_resource::<fate_game::garage::Garage>() else {
            return scavenged;
        };
        let mut h = std::collections::hash_map::DefaultHasher::new();
        format!("{g:?}").hash(&mut h);
        scavenged ^ h.finish()
    }

    /// The mission's last checkpoint, in mission scenes.
    fn checkpoint(app: &App) -> Option<(usize, String)> {
        app.world
            .get_resource::<mission::MissionRun>()
            .and_then(|r| r.checkpoint.clone())
    }

    /// Saves what changed: the world store when due, and the save at most
    /// once a second while the inventory changes, or at once on a new
    /// checkpoint.
    pub fn autosave(&mut self, app: &mut App, dt: f64) {
        if let Some(store) = self.world_store.as_mut()
            && let Err(e) = fate_game::terrain::save_world(app, dt as f32, &mut **store)
            && !matches!(e, fate_world::persist::StoreError::Unavailable(_))
        {
            tracing::warn!("saving the world failed: {e}");
        }
        let gen_now = Self::inventory_generation(app);
        let checkpoint = Self::checkpoint(app);
        let due = match self.save.as_mut() {
            Some(link) => {
                link.since_s += dt;
                // A new mission checkpoint saves at once.
                (gen_now != link.saved_gen && link.since_s >= SAVE_EVERY_S)
                    || checkpoint != link.saved_checkpoint
            }
            None => false,
        };
        if due && let Err(e) = self.save_now(app) {
            tracing::warn!("saving the inventory failed: {e}");
        }
    }
}
