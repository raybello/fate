//! `fate-tools replay verify` (FATE-64): re-simulates a match replay and
//! compares the checkpoints its server stored. A mismatch names the first
//! tick and the objects that differ there, so a desync report starts from
//! the vehicle that went wrong.

use std::ops::ControlFlow;

use fate_game::replicate::{Detail, NetIds, SNAPSHOT_EVERY, replica_hashes, replicas};
use fate_game::sim_host::SimHost;
use fate_replay::{Checkpoint, Replay};

use crate::runner::{RunOptions, run_with};

/// One object whose hash differs at the divergent checkpoint.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObjectDiff {
    /// Its net id.
    pub net_id: u32,
    /// What it is now: `vehicle.pickup_4x4 (slot 3)`, `drone`, `cargo …`, or
    /// `gone` if the re-simulation has no such object.
    pub what: String,
    /// The hash the server stored, if it had the object.
    pub expected: Option<u64>,
    /// The hash now, if the object exists.
    pub actual: Option<u64>,
}

/// What `verify` found.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Verdict {
    /// Every checkpoint matched.
    Clean {
        /// Checkpoints compared.
        checkpoints: usize,
        /// Ticks re-simulated.
        ticks: u32,
    },
    /// The first checkpoint that did not.
    Diverged {
        /// Its tick (ticks completed).
        tick: u32,
        /// The state hash stored.
        expected: u64,
        /// The state hash now.
        actual: u64,
        /// Objects that differ, by net id. Empty when only state outside
        /// the replicated objects differs (terrain, props, the drivetrain
        /// internals the hash covers).
        objects: Vec<ObjectDiff>,
    },
}

/// Why a replay cannot be verified.
#[derive(Debug, thiserror::Error)]
pub enum VerifyError {
    /// Not a match replay: no stored checkpoints.
    #[error(
        "no match log in this replay (format {0} or earlier): check it with fate-sim-run --check and its .hashes file"
    )]
    NoMatchLog(u16),
    /// The scenario would not run.
    #[error("{0}")]
    Run(#[from] crate::runner::RunError),
}

/// Re-simulates `replay` and compares its stored checkpoints. `perturb`
/// runs after each tick with the ticks completed. It does nothing in
/// normal use, and a test changes the state there to check that a
/// divergence is caught.
pub fn verify(
    replay: Replay,
    perturb: &mut dyn FnMut(u32, &mut SimHost),
) -> Result<Verdict, VerifyError> {
    let Some(log) = replay.match_log.clone() else {
        return Err(VerifyError::NoMatchLog(fate_replay::VERSION_AIM_RANGE));
    };
    let mut stored = log.checkpoints.iter().peekable();
    let mut compared = 0;
    let mut found: Option<Verdict> = None;
    let out = run_with(
        RunOptions {
            hash_every: 60,
            replay: Some(replay),
            ..RunOptions::default()
        },
        &mut |done, host| {
            perturb(done, host);
            // Net ids are handed out as the server snapshots: on the same
            // ticks, so they come out the same.
            if done.is_multiple_of(SNAPSHOT_EVERY) {
                NetIds::update(&mut host.app.world);
            }
            let Some(cp) = stored.next_if(|c| c.tick <= done) else {
                return ControlFlow::Continue(());
            };
            if cp.tick != done {
                return ControlFlow::Continue(());
            }
            compared += 1;
            let actual = host.hash();
            // The object hashes too: a part's health is not in the state
            // hash (FATE-64 part 2).
            if fate_replay::playback::checkpoint_matches(cp, &host.app.world, actual) {
                return ControlFlow::Continue(());
            }
            found = Some(Verdict::Diverged {
                tick: done,
                expected: cp.hash,
                actual,
                objects: diff_objects(cp, host),
            });
            ControlFlow::Break(())
        },
    )?;
    Ok(found.unwrap_or(Verdict::Clean {
        checkpoints: compared,
        ticks: out.ticks,
    }))
}

fn diff_objects(cp: &Checkpoint, host: &SimHost) -> Vec<ObjectDiff> {
    let world = &host.app.world;
    let now = replica_hashes(world);
    let names: std::collections::BTreeMap<u32, String> = replicas(world)
        .into_iter()
        .map(|r| {
            let what = match &r.detail {
                Detail::Vehicle(v) => match v.driver {
                    Some(s) => format!("{} (slot {s})", v.def_id),
                    None => v.def_id.clone(),
                },
                Detail::Drone { .. } => "drone".into(),
                Detail::Cargo { item_id, .. } => format!("cargo {item_id}"),
            };
            (r.id.0, what)
        })
        .collect();
    let mut ids: Vec<u32> = cp
        .objects
        .iter()
        .map(|o| o.0)
        .chain(now.iter().map(|o| o.0))
        .collect();
    ids.sort_unstable();
    ids.dedup();
    let find = |list: &[(u32, u64)], id| list.iter().find(|o| o.0 == id).map(|o| o.1);
    ids.into_iter()
        .filter_map(|id| {
            let (expected, actual) = (find(&cp.objects, id), find(&now, id));
            (expected != actual).then(|| ObjectDiff {
                net_id: id,
                what: names.get(&id).cloned().unwrap_or_else(|| "gone".into()),
                expected,
                actual,
            })
        })
        .collect()
}
