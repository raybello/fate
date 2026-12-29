//! The authoritative tick.

use std::sync::Arc;
use std::time::Instant;

use fate_core::TICK_HZ;
use fate_game::replicate::{NetIds, replicas};
use fate_game::sim_host::SimHost;
use fate_replay::{HashLine, Header, Recorder, Replay};

use crate::clock::TickTimes;
use crate::input_queue::{InputQueue, InputStats};
use crate::link::{InputPacket, Link, Snapshot};

/// Players an instance holds at most (design plan).
pub const MAX_PLAYERS: usize = 30;
/// Ticks between snapshots: 30 Hz (07b §1).
pub const SNAPSHOT_EVERY: u32 = 2;
/// Ticks between recorded state hashes (07b §9).
pub const HASH_EVERY: u32 = 60;

/// One activity instance.
pub struct ActivityServer {
    host: SimHost,
    queues: Vec<InputQueue>,
    packets: Vec<InputPacket>,
    recorder: Recorder,
    hashes: Vec<HashLine>,
    /// How long each tick took.
    pub times: TickTimes,
}

impl ActivityServer {
    /// Builds the activity `scenario` with `seed`.
    pub fn new(scenario: &str, seed: u64) -> Result<Self, String> {
        let host =
            SimHost::new(scenario, seed).ok_or_else(|| format!("no activity {scenario:?}"))?;
        let players = usize::from(host.players());
        if players > MAX_PLAYERS {
            return Err(format!(
                "{scenario} has {players} players; an instance holds {MAX_PLAYERS}"
            ));
        }
        let recorder = Recorder::new(Header {
            build_hash: [0; 20],
            seed,
            scenario: scenario.into(),
            tick_rate: TICK_HZ as u16,
            start_tick: 0,
            player_count: host.players(),
        });
        Ok(Self {
            host,
            queues: vec![InputQueue::default(); players],
            packets: Vec::new(),
            recorder,
            hashes: Vec::new(),
            times: TickTimes::default(),
        })
    }

    /// Player slots.
    pub fn players(&self) -> usize {
        self.queues.len()
    }

    /// The next tick to run, which is also how many have run.
    pub fn next_tick(&self) -> u32 {
        self.host.tick().0
    }

    /// The simulation, to read.
    pub fn host(&self) -> &SimHost {
        &self.host
    }

    /// Input counters by player slot.
    pub fn input_stats(&self) -> Vec<InputStats> {
        self.queues.iter().map(|q| q.stats).collect()
    }

    /// Runs one tick: queue what arrived, step on each player's input for
    /// this tick, log it, and send a snapshot on even ticks.
    pub fn tick(&mut self, link: &mut impl Link) {
        let start = Instant::now();
        let t = self.next_tick();
        link.receive(&mut self.packets);
        for p in self.packets.drain(..) {
            let Some(q) = self.queues.get_mut(p.player) else {
                continue;
            };
            for (k, f) in (0u32..).zip(p.frames) {
                let Some(tick) = p.first_tick.checked_add(k) else {
                    break;
                };
                q.push(tick, f, t);
            }
        }
        let inputs: Vec<_> = self.queues.iter_mut().map(|q| q.take(t)).collect();
        self.recorder.record(t, &inputs);
        self.host.step(inputs);
        let world = &mut self.host.app.world;
        if let Some(terrain) = world.get_resource::<fate_game::terrain::Terrain>() {
            self.recorder.record_events(t, terrain.events_at(t));
        }
        let done = t + 1;
        if done.is_multiple_of(SNAPSHOT_EVERY) {
            let changes = NetIds::update(world);
            link.send(&Arc::new(Snapshot {
                tick: done,
                changes,
                replicas: replicas(world),
            }));
        }
        if done.is_multiple_of(HASH_EVERY) {
            self.hashes.push(HashLine {
                tick: done,
                hash: self.host.hash(),
            });
        }
        self.times.record(start.elapsed());
    }

    /// The match so far as a replay, with the state hash every
    /// [`HASH_EVERY`] ticks. `fate-sim-run --replay --check` re-simulates it.
    pub fn finish(self) -> (Replay, Vec<HashLine>) {
        (self.recorder.finish(), self.hashes)
    }
}
