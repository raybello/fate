//! A replay with terrain edits reproduces the same hashes (FATE-29): record
//! `test.dig.drive` through the runner, write and read the replay (format
//! version 2), play it back with the scenario's own digging switched off,
//! and compare every hash.

use fate_game::terrain::TerrainEvent;
use fate_tools::replay::Replay;
use fate_tools::runner::{RunOptions, run};

#[test]
fn replaying_terrain_events_reproduces_the_hashes() {
    let live = run(RunOptions {
        scenario: Some("test.dig.drive".into()),
        seed: 3,
        ticks: Some(360),
        hash_every: 30,
        record: true,
        ..Default::default()
    })
    .expect("runs");
    let rec = live.recording.expect("recorded");
    let edits = rec
        .events
        .iter()
        .filter(|(_, e)| matches!(e, TerrainEvent::Edit(_)))
        .count();
    let swaps = rec.swaps().len();
    assert!(edits >= 9 + 40, "edits recorded: {edits}");
    assert!(swaps > 50, "swaps recorded: {swaps}");

    let back = Replay::from_bytes(&rec.to_bytes().expect("encodes")).expect("decodes");
    assert_eq!(back, rec);
    let played = run(RunOptions {
        hash_every: 30,
        replay: Some(back),
        ..Default::default()
    })
    .expect("plays back");
    assert_eq!(played.hashes, live.hashes);
    assert_eq!(played.final_hash, live.final_hash);
}
