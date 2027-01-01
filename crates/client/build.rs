//! FATE-134: the credits screen embeds `assets/CREDITS.md`, which is no
//! longer committed. This assembles it from `assets/CREDITS.base.md` and the
//! `*.credit.md` row files into `OUT_DIR/CREDITS.md`, with the same code as
//! `fate-tools credits-gen` (`fate_core::credits_files`, included by path so
//! the build script needs no dependencies).

#[path = "../core/src/credits_files.rs"]
#[allow(dead_code)]
mod credits_files;

use std::path::PathBuf;

fn main() {
    let manifest = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
    let root = manifest.join("../..");
    println!("cargo:rerun-if-changed={}", root.join("assets").display());
    println!(
        "cargo:rerun-if-changed={}",
        manifest.join("../core/src/credits_files.rs").display()
    );
    let text = credits_files::assemble(&root).unwrap_or_else(|e| panic!("credits: {e}"));
    let out = PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("CREDITS.md");
    if std::fs::read_to_string(&out).ok().as_deref() != Some(text.as_str()) {
        std::fs::write(&out, text).expect("write CREDITS.md");
    }
}
