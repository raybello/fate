//! Player settings: actions, bindings and options. The schema lives in
//! `fate_core::settings` so the headless tools (docs-gen's controls table)
//! can read `data/settings.ron` too; the UI re-exports it here.

pub use fate_core::settings::*;
