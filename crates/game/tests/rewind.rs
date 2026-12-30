//! FATE-57: a rewound simulation re-runs exactly. Save at tick S, run on to
//! S + 20, load, re-run the same inputs: the state hash at S + 20 matches,
//! bit for bit.

use fate_game::sim_host::SimHost;

/// Runs `id` to `save_at`, saves, runs 20 more, loads, re-runs them.
/// Returns the first tick that differs, if any, and whether the drive
/// changed the state at all over the 20 ticks.
fn rewind(id: &str, save_at: u32) -> (Option<u32>, bool) {
    let mut host = SimHost::new(id, 7).expect("scenario");
    for _ in 0..save_at {
        let i = host.scripted_inputs();
        host.step(i);
    }
    let saved = host.save_rewind();
    let at_save = host.hash();
    let (mut inputs, mut hashes) = (Vec::new(), Vec::new());
    for _ in 0..20 {
        let i = host.scripted_inputs();
        inputs.push(i.clone());
        host.step(i);
        hashes.push(host.hash());
    }
    host.load_rewind(&saved);
    assert_eq!(host.tick().0, save_at);
    assert_eq!(
        host.hash(),
        at_save,
        "{id}: state immediately after restoring tick {save_at}"
    );
    for (k, i) in inputs.into_iter().enumerate() {
        host.step(i);
        if host.hash() != hashes[k] {
            return (Some(save_at + k as u32 + 1), hashes[19] != at_save);
        }
    }
    (None, hashes[19] != at_save)
}

#[test]
fn art_pickup_rewinds_bit_for_bit() {
    for id in ["smoke.pickup_art", "test.pickup.slalom", "test.wreck.wall"] {
        for at in [60, 240, 500] {
            let (diff, _) = rewind(id, at);
            assert_eq!(
                diff, None,
                "{id}: first differing tick after restoring {at}"
            );
        }
    }
}

#[test]
fn a_rewound_drive_reruns_bit_for_bit() {
    // Launch, cruise and a later point of the drive (gear changes included).
    for at in [60, 240, 500] {
        let (diff, moved) = rewind("test.longdrive", at);
        assert!(moved, "the vehicle must be driving at {at}");
        assert_eq!(diff, None, "first differing tick after rewinding to {at}");
    }
}
