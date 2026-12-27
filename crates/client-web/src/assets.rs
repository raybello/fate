//! Streamed assets (FATE-119): the full vehicle and prop glbs, with their
//! meshes and textures, and the `stream: true` UI images (the title
//! backdrop) are no longer compiled in. `fate_game::content::MODELS` keeps a
//! geometry-only copy of each glb for the sim; the clients load the full
//! file by its repo path the first time they need it:
//!
//! - **native** reads `assets/…` from disk, synchronously, under the first
//!   of: `$FATE_ASSETS`, the executable's folder, the macOS bundle's
//!   `Contents/Resources`, the current folder, and the source checkout;
//! - **web** fetches it relative to the page (`scripts/web-build.sh` and
//!   `scripts/web-play-package.sh` copy the files next to the wasm), in the
//!   background; [`file`] answers [`Fetch::Pending`] until it arrives.
//!
//! Callers poll each frame and draw a placeholder until the bytes are in.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Where a file stands.
#[derive(Clone, Debug)]
pub enum Fetch {
    /// Requested, not here yet (web only; native reads synchronously).
    #[cfg_attr(not(target_arch = "wasm32"), allow(dead_code))]
    Pending,
    /// The file's bytes.
    Ready(Rc<Vec<u8>>),
    /// It could not be loaded (logged once, when it failed). Not retried.
    Failed,
}

thread_local! {
    static FILES: RefCell<HashMap<String, Fetch>> = RefCell::new(HashMap::new());
}

/// The file at repo path `path` (for example
/// `assets/vehicles/pickup/pickup.glb`), requesting it on first use.
pub fn file(path: &str) -> Fetch {
    if let Some(f) = FILES.with(|m| m.borrow().get(path).cloned()) {
        return f;
    }
    let f = start(path);
    FILES.with(|m| m.borrow_mut().insert(path.to_owned(), f.clone()));
    f
}

/// How many requested glb models are still on their way.
pub fn pending_models() -> usize {
    FILES.with(|m| {
        m.borrow()
            .iter()
            .filter(|(p, f)| p.ends_with(".glb") && matches!(f, Fetch::Pending))
            .count()
    })
}

#[cfg(not(target_arch = "wasm32"))]
fn start(path: &str) -> Fetch {
    use std::path::PathBuf;
    let mut roots: Vec<PathBuf> = Vec::new();
    if let Some(d) = std::env::var_os("FATE_ASSETS") {
        roots.push(d.into());
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|e| e.parent().map(PathBuf::from))
    {
        roots.push(dir.join("../Resources"));
        roots.push(dir);
    }
    if let Ok(d) = std::env::current_dir() {
        roots.push(d);
    }
    roots.push(PathBuf::from(concat!(env!("CARGO_MANIFEST_DIR"), "/../..")));
    for root in &roots {
        if let Ok(bytes) = std::fs::read(root.join(path)) {
            return Fetch::Ready(Rc::new(bytes));
        }
    }
    eprintln!("{path}: not found under {roots:?}");
    Fetch::Failed
}

#[cfg(target_arch = "wasm32")]
fn start(path: &str) -> Fetch {
    use wasm_bindgen::JsCast;
    use wasm_bindgen_futures::JsFuture;
    let owned = path.to_owned();
    wasm_bindgen_futures::spawn_local(async move {
        let got: Result<Vec<u8>, String> = async {
            let window = web_sys::window().ok_or("no window")?;
            let t0 = window.performance().map_or(0.0, |p| p.now());
            let resp: web_sys::Response = JsFuture::from(window.fetch_with_str(&owned))
                .await
                .map_err(|e| format!("{e:?}"))?
                .dyn_into()
                .map_err(|_| "not a Response".to_owned())?;
            if !resp.ok() {
                return Err(format!("HTTP {}", resp.status()));
            }
            let buf = JsFuture::from(resp.array_buffer().map_err(|e| format!("{e:?}"))?)
                .await
                .map_err(|e| format!("{e:?}"))?;
            let bytes = js_sys::Uint8Array::new(&buf).to_vec();
            let ms = window.performance().map_or(0.0, |p| p.now()) - t0;
            tracing::info!("{owned}: {} KB in {ms:.0} ms", bytes.len() / 1024);
            Ok(bytes)
        }
        .await;
        let f = match got {
            Ok(b) => Fetch::Ready(Rc::new(b)),
            Err(e) => {
                tracing::warn!("{owned}: {e}");
                Fetch::Failed
            }
        };
        FILES.with(|m| m.borrow_mut().insert(owned, f));
    });
    Fetch::Pending
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn native_reads_the_checkout() {
        match file("assets/vehicles/pickup/pickup.glb") {
            Fetch::Ready(b) => assert_eq!(&b[0..4], b"glTF"),
            f => panic!("{f:?}"),
        }
        assert!(matches!(file("assets/nope.glb"), Fetch::Failed));
        assert_eq!(pending_models(), 0);
    }
}
