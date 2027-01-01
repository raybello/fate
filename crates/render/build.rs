//! Copies `src/shaders/*.wgsl` into `OUT_DIR` for the `shader!` macro. For
//! the web (wasm32) it strips line comments, indentation and blank lines
//! first: the WGSL text ships inside the wasm, and the stripped copies are
//! about 10 KB smaller gzipped (the web client sits at its size budget in
//! `perf-budgets.toml`). Native builds get the files as written, so shader
//! error line numbers match the sources.

use std::path::Path;
use std::{env, fs};

fn main() {
    let src = Path::new("src/shaders");
    println!("cargo:rerun-if-changed=src/shaders");
    println!("cargo:rerun-if-changed=wgsl_strip.rs");
    let out = Path::new(&env::var("OUT_DIR").expect("OUT_DIR")).join("shaders");
    fs::create_dir_all(&out).expect("create OUT_DIR/shaders");
    let strip = env::var("CARGO_CFG_TARGET_ARCH").as_deref() == Ok("wasm32");
    for entry in fs::read_dir(src).expect("read src/shaders") {
        let path = entry.expect("shader entry").path();
        if path.extension().and_then(|e| e.to_str()) != Some("wgsl") {
            continue;
        }
        let text = fs::read_to_string(&path).expect("read shader");
        let text = if strip { strip_wgsl(&text) } else { text };
        fs::write(out.join(path.file_name().expect("file name")), text).expect("write shader");
    }
}

include!("wgsl_strip.rs");
