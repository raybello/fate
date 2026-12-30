//! Plays a replay back inside an [`App`] that steps itself (FATE-64 part 2):
//! the client's replay viewer, and tests that play a match back the way the
//! viewer does.
//!
//! [`install`] adds two fixed-step systems to an app whose scenario is
//! already built:
//!
//! - **Before each tick** (`FixedPreUpdate`): the recorded inputs for every
//!   player, the terrain events, and the server's lag-compensation rewinds
//!   (FATE-59). These are what the activity server applied.
//! - **After each tick:** the lag history the server keeps, the net ids on
//!   the server's snapshot ticks, and each stored checkpoint: the state hash
//!   and the per-object hashes ([`checkpoint_matches`]). A mismatch is kept
//!   in [`Playback::mismatch`].
//!
//! The state hash covers the physics only. A hit that damages a part
//! without moving a body shows in the object hashes, which hold every part's
//! health, so a match is checked against both.
//!
//! It is the same step the headless runner and `fate-tools replay verify`
//! take, and a test plays a server-recorded match through it to the same
//! hashes.

use std::sync::Arc;

use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedPostUpdate, FixedPreUpdate, Tick};
use fate_game::lag_comp::{LagHistory, apply_rewinds};
use fate_game::replicate::{NetIds, SNAPSHOT_EVERY, replica_hashes};
use fate_game::terrain::feed_replay_world;
use fate_world::colliders::SwapRecord;

use crate::{Checkpoint, Replay};

/// The replay being played and how it is going.
#[derive(Resource)]
pub struct Playback {
    /// The replay.
    pub replay: Arc<Replay>,
    swaps: Vec<SwapRecord>,
    /// Checkpoints whose hash matched.
    pub checked: usize,
    /// The first checkpoint that did not: (tick, stored hash, hash now). The
    /// two hashes are equal when only an object differs.
    pub mismatch: Option<(u32, u64, u64)>,
}

impl Playback {
    /// Ticks the replay covers.
    pub fn ticks(&self) -> u32 {
        self.replay.ticks()
    }
}

/// Plays `replay` in `app` from tick 0. The app must hold the replay's
/// scenario, built with its seed and no script (`Scenario::build`).
pub fn install(app: &mut App, replay: Arc<Replay>) {
    app.world.init_resource::<CurrentInputs>();
    let swaps = replay.swaps();
    app.world.insert_resource(Playback {
        replay,
        swaps,
        checked: 0,
        mismatch: None,
    });
    app.fixed.add_systems((
        before_tick.in_set(FixedPreUpdate),
        after_tick.after(FixedPostUpdate),
    ));
}

fn before_tick(world: &mut World) {
    let t = world.resource::<Tick>().0;
    let (inputs, events, rewinds, swaps) = {
        let p = world.resource::<Playback>();
        (
            p.replay.inputs_at(t),
            p.replay.events_at(t),
            p.replay.rewinds_at(t),
            p.swaps.clone(),
        )
    };
    world.insert_resource(CurrentInputs(inputs));
    feed_replay_world(world, &swaps, &events);
    apply_rewinds(world, &rewinds);
}

fn after_tick(world: &mut World) {
    let done = world.resource::<Tick>().0 + 1;
    LagHistory::record(world, done);
    if done.is_multiple_of(SNAPSHOT_EVERY) {
        NetIds::update(world);
    }
    let replay = world.resource::<Playback>().replay.clone();
    let Some(cp) = replay
        .match_log
        .as_ref()
        .and_then(|l| l.checkpoints.iter().find(|c| c.tick == done))
    else {
        return;
    };
    let now = fate_game::sim_host::tick_hash(world, done);
    let ok = checkpoint_matches(cp, world, now);
    let mut p = world.resource_mut::<Playback>();
    if ok {
        p.checked += 1;
    } else if p.mismatch.is_none() {
        p.mismatch = Some((done, cp.hash, now));
    }
}

/// Whether `world`, whose state hash is `hash`, is the state `cp` stored:
/// the same state hash and, when the checkpoint holds them, the same
/// per-object hashes (part health and everything else a snapshot carries).
pub fn checkpoint_matches(cp: &Checkpoint, world: &World, hash: u64) -> bool {
    hash == cp.hash && (cp.objects.is_empty() || replica_hashes(world) == cp.objects)
}
