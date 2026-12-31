//! Saves, the solo store and the world store, through
//! [`persist::ClientPersist`].

use super::*;

impl Demo {
    /// The save slot this scene uses ([`persist::ClientPersist::save_slot`]).
    pub fn save_slot(&self) -> String {
        self.persist.save_slot(&self.app)
    }

    /// [`persist::ClientPersist::attach_save`].
    pub fn attach_save(&mut self, store: Box<dyn SaveStore>) -> Result<bool, String> {
        self.persist.attach_save(&mut self.app, store)
    }

    /// Attaches a solo store that is already open
    /// ([`persist::ClientPersist::attach_meta`] opens it too).
    #[cfg(target_arch = "wasm32")]
    pub fn attach_opened_meta(&mut self, meta: solo_meta::SoloMeta) -> Result<(), String> {
        let nonce = fate_meta::rules::Clock::now_ms(&solo_meta::WallClock);
        self.persist.attach_opened(&mut self.app, meta, nonce)
    }

    /// [`persist::ClientPersist::attach_meta`].
    pub fn attach_meta(
        &mut self,
        storage: Box<dyn fate_meta_memory::persist::SoloStorage>,
        profile: &str,
    ) -> Result<(), String> {
        self.persist.attach_meta(&mut self.app, storage, profile)
    }

    /// [`persist::ClientPersist::compact_meta`].
    pub fn compact_meta(&mut self) {
        self.persist.compact_meta(&mut self.app)
    }

    /// [`persist::ClientPersist::attach_world_store`].
    pub fn attach_world_store(
        &mut self,
        store: Box<dyn fate_world::persist::WorldStore>,
    ) -> Result<Option<fate_world::persist::WorldId>, String> {
        self.persist.attach_world_store(&mut self.app, store)
    }

    /// [`persist::ClientPersist::save_now`].
    pub fn save_now(&mut self) -> Result<(), String> {
        self.persist.save_now(&mut self.app)
    }

    /// Total grams in the scene's inventory, if it has one.
    pub fn inventory_grams(&self) -> Option<u64> {
        self.app
            .world
            .get_resource::<Inventory>()
            .map(Inventory::total_grams)
    }
}
