//! The sim's models on the web (FATE-132, the wasm diet part 2). The wasm
//! carries no geometry-only glbs: before a scene is built, the client fetches
//! the ones it declares (`fate_game::scenarios::scene_models`) from
//! `assets/sim/<path>` in `fate.pak` (`scripts/build-pak.sh web`) and
//! hands them to `fate_game::content::provide_model`. Before a save is
//! applied, the same happens for the vehicles in its garage
//! (`fate_game::content::garage_models`), which the scene cannot know.

use crate::demo::assets::{self, Fetch};

/// The url of the model at `path`.
fn url(path: &str) -> String {
    format!("assets/sim/{path}")
}

/// Starts fetching `paths`, for a later [`fetch`].
pub fn request(paths: &[String]) {
    for p in paths {
        assets::file(&url(p));
    }
}

/// Fetches every model in `paths` not already present and hands each over;
/// returns how many arrived. A model that fails to load is logged by
/// [`assets::file`] and skipped (its spawns then fail as on a bad file).
pub async fn fetch(paths: &[String]) -> usize {
    let todo: Vec<&String> = paths
        .iter()
        .filter(|p| fate_game::content::model_bytes(p).is_none())
        .collect();
    for p in &todo {
        assets::file(&url(p));
    }
    let mut got = 0;
    let mut left = todo;
    while !left.is_empty() {
        let mut waiting = Vec::new();
        for p in left {
            match assets::file(&url(p)) {
                Fetch::Ready(bytes) => {
                    fate_game::content::provide_model(p, bytes.to_vec());
                    got += 1;
                }
                Fetch::Failed => {}
                Fetch::Pending => waiting.push(p),
            }
        }
        left = waiting;
        if !left.is_empty() {
            next_tick().await;
        }
    }
    got
}

/// The models scene `id` declares.
pub fn for_scene(id: &str) -> Vec<String> {
    let lib = fate_game::content::library().unwrap_or_default();
    fate_game::scenarios::scene_models(id, &lib)
}

/// The models the garage in the save text for `slot` needs, if the store
/// has one.
pub fn for_save(store: &mut dyn fate_game::save::SaveStore, slot: &str) -> Vec<String> {
    let Ok(Some(save)) = store.load(slot) else {
        return Vec::new();
    };
    let lib = fate_game::content::library().unwrap_or_default();
    fate_game::content::garage_models(&save.garage, &lib)
        .into_iter()
        .collect()
}

/// The models the solo meta store's garage and inventory need (FATE-132,
/// FATE-136): every owned vehicle class and every item archetype (including
/// fitted weapons such as the starter gun).
pub fn for_meta(meta: &mut crate::demo::solo_meta::SoloMeta) -> Vec<String> {
    use fate_game::garage::store::{Keys, MetaCall};
    use fate_meta::wire::{Call, Reply};
    let keys = Keys::solo();
    let lib = fate_game::content::library().unwrap_or_default();
    let mut out = std::collections::BTreeSet::new();
    if let Ok(Reply::Garage(vehicles)) = meta.call(Call::Garage) {
        for v in &vehicles {
            if let Some(class) = keys.class_key(v.class)
                && let Ok(base) = fate_game::content::vehicle(class)
            {
                out.extend(fate_game::content::vehicle_models(&base, &lib));
            }
        }
    }
    if let Ok(Reply::Inventory(inv)) = meta.call(Call::Inventory) {
        for item in &inv.items {
            if let Some(arch) = keys.archetype_key(item.archetype)
                && let Some(path) = fate_game::content::part_model(arch, &lib)
            {
                out.insert(path);
            }
        }
    }
    out.into_iter().collect()
}

/// Yields to the browser for a few milliseconds, so the fetches progress.
async fn next_tick() {
    let p = js_sys::Promise::new(&mut |resolve, _| {
        if let Some(w) = web_sys::window() {
            let _ = w.set_timeout_with_callback_and_timeout_and_arguments_0(&resolve, 4);
        }
    });
    let _ = wasm_bindgen_futures::JsFuture::from(p).await;
}
