//! `demo.rs` stays the scene's spine (FATE-157): loading, stepping and the
//! frame. New `Demo` behaviour goes in a `demo_*.rs` file next to it (camera,
//! HUD, drawing, stations, saves...), so this caps its length.

/// Lines `demo.rs` may have. Lower it when a split shrinks the file; raise it
/// only with a reason in the PR.
const MAX_LINES: usize = 1_300;

#[test]
fn demo_rs_does_not_grow_back() {
    let lines = include_str!("../src/demo.rs").lines().count();
    assert!(
        lines <= MAX_LINES,
        "demo.rs has {lines} lines, over {MAX_LINES}: put the new code in a demo_*.rs file next to it"
    );
}
