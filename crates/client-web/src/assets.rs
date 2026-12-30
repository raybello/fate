//! Streamed assets (FATE-119): the full vehicle and prop glbs, with their
//! meshes and textures, and the `stream: true` UI images (the title
//! backdrop) are no longer compiled in. `fate_game::content::MODELS` keeps a
//! geometry-only copy of each glb for the sim; the clients load the full
//! file by its repo path the first time they need it:
//!
//! - **native** reads `assets/…` from disk, synchronously, under the first
//!   of: `$FATE_ASSETS`, the executable's folder, the macOS bundle's
//!   `Contents/Resources`, the current folder, and the source checkout. Under
//!   each, a loose file wins over the folder's `fate.pak` (FATE-65), which is
//!   what the desktop packages carry;
//! - **web** reads it from `fate.pak`, next to the page, in the background
//!   (`web_pak`, below); [`file`] answers [`Fetch::Pending`] until it arrives.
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
    let roots = roots();
    for root in &roots {
        if let Some(bytes) = read_under(root, path) {
            return Fetch::Ready(Rc::new(bytes));
        }
    }
    eprintln!("{path}: not found under {roots:?}");
    Fetch::Failed
}

/// The folders that may hold `assets/…` or a `fate.pak`, first match wins.
#[cfg(not(target_arch = "wasm32"))]
fn roots() -> Vec<std::path::PathBuf> {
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
    roots
}

/// `path` under `root`: the loose file, else its entry in `root/fate.pak`.
#[cfg(not(target_arch = "wasm32"))]
fn read_under(root: &std::path::Path, path: &str) -> Option<Vec<u8>> {
    use fate_pak::PakFile;
    type Paks = HashMap<std::path::PathBuf, Option<Rc<PakFile>>>;
    thread_local! {
        static PAKS: RefCell<Paks> = RefCell::new(HashMap::new());
    }
    if let Ok(bytes) = std::fs::read(root.join(path)) {
        return Some(bytes);
    }
    let file = root.join("fate.pak");
    let pak = PAKS.with(|m| {
        let open = || {
            file.is_file().then(|| PakFile::open(&file))?.map_or_else(
                |e| {
                    eprintln!("{}: {e}", file.display());
                    None
                },
                |p| Some(Rc::new(p)),
            )
        };
        m.borrow_mut()
            .entry(file.clone())
            .or_insert_with(open)
            .clone()
    })?;
    pak.read(path)?
        .map_err(|e| eprintln!("{}: {e}", file.display()))
        .ok()
}

#[cfg(target_arch = "wasm32")]
fn start(path: &str) -> Fetch {
    let owned = path.to_owned();
    wasm_bindgen_futures::spawn_local(async move {
        let f = match web_pak::read(&owned).await {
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

/// Waits until this frame has time for a piece of unpacking. A frame with
/// none left still does one, so that unpacking never stops.
#[cfg(target_arch = "wasm32")]
async fn unpack_turn() {
    thread_local! {
        /// The frame (its start) that last unpacked something.
        static LAST: std::cell::Cell<f64> = const { std::cell::Cell::new(-1.0) };
    }
    loop {
        let frame = super::frame_start();
        if !super::task_slice().over() || LAST.with(|l| l.get()) < frame {
            LAST.with(|l| l.set(frame));
            return;
        }
        super::next_frame().await;
    }
}

/// `fate.pak` over HTTP (FATE-65): the index once, then each entry from its
/// volume.
///
/// A host that says `Accept-Ranges: bytes` (GitHub Pages) gets a range
/// request per entry. One that does not (Cloudflare's static assets ignore
/// `Range`) gets the whole volume, about 256 KB, once for all the entries
/// waiting on it; a later entry finds it in the browser's cache.
#[cfg(target_arch = "wasm32")]
mod web_pak {
    use std::cell::RefCell;
    use std::collections::HashMap;
    use std::rc::Rc;

    use fate_pak::Index;
    use js_sys::{Promise, Uint8Array};
    use wasm_bindgen::{JsCast, JsValue};
    use wasm_bindgen_futures::{JsFuture, future_to_promise};

    /// The index under the name that never changes. The hosted page names one
    /// by its content instead (`<html data-pak>`), which browsers cache.
    const PAK: &str = "fate.pak";

    /// Where the index is, relative to the page; its volumes are beside it.
    fn pak() -> String {
        web_sys::window()
            .and_then(|w| w.document()?.document_element()?.get_attribute("data-pak"))
            .unwrap_or_else(|| PAK.to_owned())
    }

    /// Bytes unpacked between looks at the clock: well under a millisecond.
    const UNPACK_STEP: usize = 64 << 10;

    #[derive(Default)]
    struct State {
        index: Option<Rc<Index>>,
        /// The host answers range requests.
        ranges: bool,
        /// Whole files on their way, by name: a promise can be awaited by
        /// every entry that needs it.
        loading: HashMap<String, Promise>,
    }

    thread_local! {
        static STATE: RefCell<State> = RefCell::new(State::default());
    }

    pub(super) async fn read(path: &str) -> Result<Vec<u8>, String> {
        let now = || {
            web_sys::window()
                .and_then(|w| w.performance())
                .map_or(0.0, |p| p.now())
        };
        let t0 = now();
        let index = match index(&pak()).await {
            Ok(i) => i,
            Err(_) => index(PAK).await?,
        };
        let bytes = match entry(&index, path, false).await {
            Ok(b) => b,
            // A deploy since the page loaded replaces the volumes that
            // changed: take the new index, once, and look again.
            Err(e) => {
                tracing::info!("{path}: {e}; reloading {PAK}");
                forget(&index);
                let index = self::index(PAK).await?;
                entry(&index, path, true).await?
            }
        };
        let ms = now() - t0;
        tracing::info!("{path}: {} KB in {ms:.0} ms", bytes.len() / 1024);
        Ok(bytes)
    }

    /// Drops `stale`, unless another entry already replaced it.
    fn forget(stale: &Rc<Index>) {
        STATE.with(|s| {
            let mut s = s.borrow_mut();
            if s.index.as_ref().is_some_and(|i| Rc::ptr_eq(i, stale)) {
                s.index = None;
            }
        });
    }

    /// The index, from `file` if none is loaded.
    async fn index(file: &str) -> Result<Rc<Index>, String> {
        if let Some(i) = STATE.with(|s| s.borrow().index.clone()) {
            return Ok(i);
        }
        let bytes = whole(file, false).await?;
        // Every waiter gets here: the first one's index is the one kept.
        STATE.with(|s| {
            let s = &mut *s.borrow_mut();
            if s.index.is_none() {
                let i = Index::parse(&bytes.to_vec()).map_err(|e| e.to_string())?;
                s.index = Some(Rc::new(i));
            }
            s.index.clone().ok_or_else(|| "no index".to_owned())
        })
    }

    /// Reads `path`; `again` goes past the browser's cache, where the 404 of
    /// a hashed name may be kept for as long as the file would be.
    async fn entry(index: &Index, path: &str, again: bool) -> Result<Vec<u8>, String> {
        let e = index.find(path).ok_or("not in fate.pak")?;
        let (volume, range) = index.locate(e);
        let mut file = pak();
        if !volume.is_empty() {
            file.truncate(file.rfind('/').map_or(0, |i| i + 1));
            file.push_str(volume);
        }
        let (start, end) = (range.start as u32, range.end as u32);
        let stored = if e.stored == 0 {
            Vec::new()
        } else if STATE.with(|s| s.borrow().ranges) {
            let (status, body) = get(&file, Some((start, end)), again).await?;
            // 200: the whole file after all.
            if status == 206 {
                body.to_vec()
            } else {
                body.subarray(start, end).to_vec()
            }
        } else {
            whole(&file, again).await?.subarray(start, end).to_vec()
        };
        // A piece at a time in what the frames leave (FATE-65): a scene asks
        // for dozens of entries at once, and they arrive together.
        let mut u = e.unpacker(&stored).map_err(|e| e.to_string())?;
        loop {
            super::unpack_turn().await;
            if u.step(UNPACK_STEP).map_err(|e| e.to_string())? {
                return Ok(u.out);
            }
        }
    }

    /// All of `file`; requests made while it loads share it.
    async fn whole(file: &str, again: bool) -> Result<Uint8Array, String> {
        let promise = STATE.with(|s| {
            let load = |file: String| {
                future_to_promise(async move {
                    let got = get(&file, None, again).await;
                    STATE.with(|s| s.borrow_mut().loading.remove(&file));
                    Ok(got.map_err(|e| JsValue::from_str(&e))?.1.into())
                })
            };
            s.borrow_mut()
                .loading
                .entry(file.to_owned())
                .or_insert_with(|| load(file.to_owned()))
                .clone()
        });
        let got = JsFuture::from(promise).await.map_err(text)?;
        Ok(got.unchecked_into())
    }

    /// Fetches `file`, or bytes `start..end` of it: the status and the body.
    async fn get(
        file: &str,
        range: Option<(u32, u32)>,
        again: bool,
    ) -> Result<(u16, Uint8Array), String> {
        let init = web_sys::RequestInit::new();
        if let Some((start, end)) = range {
            let h = web_sys::Headers::new().map_err(text)?;
            h.set("Range", &format!("bytes={start}-{}", end - 1))
                .map_err(text)?;
            init.set_headers(&h);
        }
        if file == PAK {
            // Its name does not change with its content: always check it.
            init.set_cache(web_sys::RequestCache::NoCache);
        } else if again {
            init.set_cache(web_sys::RequestCache::Reload);
        }
        let window = web_sys::window().ok_or("no window")?;
        let resp: web_sys::Response = JsFuture::from(window.fetch_with_str_and_init(file, &init))
            .await
            .map_err(text)?
            .dyn_into()
            .map_err(text)?;
        if !resp.ok() {
            return Err(format!("{file}: HTTP {}", resp.status()));
        }
        if file == PAK || file == pak() {
            let ranges = resp.headers().get("Accept-Ranges").ok().flatten();
            STATE.with(|s| s.borrow_mut().ranges = ranges.as_deref() == Some("bytes"));
        }
        let buf = JsFuture::from(resp.array_buffer().map_err(text)?)
            .await
            .map_err(text)?;
        Ok((resp.status(), Uint8Array::new(&buf)))
    }

    fn text(e: JsValue) -> String {
        e.as_string().unwrap_or_else(|| format!("{e:?}"))
    }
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

    #[test]
    fn native_reads_a_pak_when_there_is_no_loose_file() {
        let dir = std::env::temp_dir().join(format!("fate-assets-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("assets")).unwrap();
        let packed = b"packed ".repeat(50);
        let inputs = ["assets/a.txt", "assets/b.txt"].map(|p| (p.to_owned(), packed.clone()));
        let built = fate_pak::build::build(inputs.into(), None, 1).unwrap();
        std::fs::write(dir.join("fate.pak"), built.pak).unwrap();
        std::fs::write(dir.join("assets/b.txt"), b"loose").unwrap();

        assert_eq!(read_under(&dir, "assets/a.txt").unwrap(), packed);
        assert_eq!(read_under(&dir, "assets/b.txt").unwrap(), b"loose");
        assert!(read_under(&dir, "assets/c.txt").is_none());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
