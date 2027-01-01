//! FATE-160: copies the shaders to `OUT_DIR` for `shader!` (`src/gpu`) and
//! `vfx_wgsl!` (`src/vfx`), smaller for wasm32 (the browser build's size
//! budget) and verbatim for native builds:
//!
//! - `src/shaders/*.wgsl`, the engine's own, without comments and
//!   indentation;
//! - `src/vfx/**/*.wgsl`, the ported library shaders, without indentation
//!   (their notices and comments kept).

use std::path::{Path, PathBuf};

#[path = "src/gpu/wgsl_strip.rs"]
mod wgsl_strip;

fn copy(from: &Path, to: &Path, wasm: fn(&str) -> String, is_wasm: bool) {
    println!("cargo:rerun-if-changed={}", from.display());
    std::fs::create_dir_all(to).unwrap();
    let mut entries: Vec<PathBuf> = std::fs::read_dir(from)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    entries.sort();
    for path in entries {
        let name = path.file_name().unwrap();
        if path.is_dir() {
            copy(&path, &to.join(name), wasm, is_wasm);
        } else if path.extension().is_some_and(|x| x == "wgsl") {
            println!("cargo:rerun-if-changed={}", path.display());
            let src = std::fs::read_to_string(&path).unwrap();
            let src = if is_wasm { wasm(&src) } else { src };
            std::fs::write(to.join(name), src).unwrap();
        }
    }
}

fn main() {
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap());
    let is_wasm = std::env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32");
    copy(
        Path::new("src/shaders"),
        &out.join("shaders"),
        wgsl_strip::strip,
        is_wasm,
    );
    copy(
        Path::new("src/vfx"),
        &out.join("vfx"),
        wgsl_strip::trim_lines,
        is_wasm,
    );
}
