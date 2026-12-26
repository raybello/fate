//! A client play-mode recording replays headless to the same hashes
//! (FATE-38): `tests/golden/play_pickup_drive.fateinputs.ron` was recorded by
//! `fate-client-native --scene smoke.pickup_art --play --autodrive 20
//! --record-inputs ...` (W and D held from frame 20, about 400 ticks). Its inputs
//! go through the keyboard, the action map and `DriveIntent`, so this checks
//! the client's input path end to end against the simulation.

use fate_core::InputLog;
use fate_tools::replay::{self, HashLine};
use fate_tools::runner::{RunOptions, run};

#[test]
fn client_input_log_replays_to_the_clients_hashes() {
    let path = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../tests/golden/play_pickup_drive.fateinputs.ron"
    );
    let log = InputLog::from_ron(&std::fs::read_to_string(path).expect("reads")).expect("parses");
    assert_eq!(log.scenario, "smoke.pickup_art");
    assert!(
        log.changes.len() > 3,
        "the log holds steering and throttle changes"
    );
    let out = run(RunOptions {
        hash_every: 60,
        replay: Some(replay::from_input_log(&log)),
        ..Default::default()
    })
    .expect("plays back");
    let expected: Vec<HashLine> = log
        .hashes
        .iter()
        .map(|&(tick, hash)| HashLine { tick, hash })
        .collect();
    assert_eq!(expected.len(), 6);
    assert_eq!(replay::first_divergence(&expected, &out.hashes), None);
}
