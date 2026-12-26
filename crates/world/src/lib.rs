//! Fate world: chunked terrain, world streaming and the floating origin.
//!
//! Today it holds [`mesh::MeshData`], the triangle mesh type the renderer
//! uploads and terrain meshing will produce, with builders for primitive
//! shapes; per-chunk SDF sampling ([`sdf`]) and naive surface nets
//! ([`surface_nets`]); and the FATE-18 threading benchmarks ([`bench`]). See `docs/architecture/world.md`.

pub mod bench;
pub mod mesh;
pub mod sdf;
pub mod surface_nets;
pub use mesh::MeshData;

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[fate_core::CRATE_NAME, fate_sim::CRATE_NAME];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crate_name_matches_package() {
        assert_eq!(CRATE_NAME, "fate-world");
    }
}
