//! Plays a replay back inside an [`App`] that steps itself (FATE-64 part 2):
//! the client's replay viewer, and tests that play a match back the way the
//! viewer does.
//!
//! [`install`] adds two fixed-step systems to an app whose scenario is
//! already built:
//!
//! - **Before each tick** (`FixedPreUpdate`): the recorded inputs for every
//!   player, the terrain events, the vehicles players brought (FATE-60), and
//!   the server's lag-compensation rewinds (FATE-59). These are what the activity server applied.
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
//! hashes. It also keeps the match's wrecks as the server credits them
//! ([`Playback::wrecks`]), for the viewer's activity panel.

use std::sync::Arc;

use bevy_ecs::message::{MessageCursor, Messages};
use bevy_ecs::prelude::*;
use fate_core::{App, CurrentInputs, FixedPostUpdate, FixedPreUpdate, Tick};
use fate_game::damage::VehicleWrecked;
use fate_game::lag_comp::{LagHistory, apply_rewinds};
use fate_game::replicate::{NetIds, SNAPSHOT_EVERY, replica_hashes};
use fate_game::terrain::feed_replay_world;
use fate_game::vehicle::DriverInput;
use fate_game::weapons::{KILL_CREDIT_TICKS, LastHits};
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
    /// Vehicles wrecked so far, in tick order.
    pub wrecks: Vec<Wreck>,
    cursor: MessageCursor<VehicleWrecked>,
}

/// A wrecked vehicle, credited as the activity server credits it: to the
/// last player who hit it within [`KILL_CREDIT_TICKS`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Wreck {
    /// The tick.
    pub tick: u32,
    /// The driver's slot, if a player drove it.
    pub victim: Option<usize>,
    /// The slot credited with it.
    pub by: Option<usize>,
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
        wrecks: Vec::new(),
        cursor: MessageCursor::default(),
    });
    app.fixed.add_systems((
        before_tick.in_set(FixedPreUpdate),
        after_tick.after(FixedPostUpdate),
    ));
}

fn before_tick(world: &mut World) {
    let t = world.resource::<Tick>().0;
    world.resource_scope(|world, p: Mut<Playback>| {
        // The vehicles players brought (version 7), in their slots. One that
        // does not build here shows as a mismatch at the next checkpoint.
        let _ = p.replay.apply_loadouts(world, t);
        world.insert_resource(CurrentInputs(p.replay.inputs_at(t)));
        feed_replay_world(world, &p.swaps, &p.replay.events_at(t));
        apply_rewinds(world, &p.replay.rewinds_at(t));
        // The server's match clock (version 6): the scene's waves, respawns
        // and scoring run on it, so the viewer plays the match that was.
        p.replay.apply_clock(world, t);
    });
}

fn after_tick(world: &mut World) {
    let t = world.resource::<Tick>().0;
    let done = t + 1;
    LagHistory::record(world, done);
    note_wrecks(world, t);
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

fn note_wrecks(world: &mut World, tick: u32) {
    world.resource_scope(|world, mut p: Mut<Playback>| {
        let Some(m) = world.get_resource::<Messages<VehicleWrecked>>() else {
            return;
        };
        let slot = |e: Entity| world.get::<DriverInput>(e).map(|d| d.0);
        let hits = world.get_resource::<LastHits>();
        let new: Vec<Wreck> = p
            .cursor
            .read(m)
            .map(|w| Wreck {
                tick,
                victim: slot(w.vehicle),
                by: hits
                    .and_then(|l| l.0.get(&w.vehicle))
                    .filter(|(_, at)| tick.saturating_sub(*at) <= KILL_CREDIT_TICKS)
                    .and_then(|(shooter, _)| slot(*shooter)),
            })
            .collect();
        p.wrecks.extend(new);
    });
}

/// Whether `world`, whose state hash is `hash`, is the state `cp` stored:
/// the same state hash and, when the checkpoint holds them, the same
/// per-object hashes (part health and everything else a snapshot carries).
pub fn checkpoint_matches(cp: &Checkpoint, world: &World, hash: u64) -> bool {
    hash == cp.hash && (cp.objects.is_empty() || replica_hashes(world) == cp.objects)
}
