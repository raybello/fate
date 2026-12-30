//! Bots in the server's own process, over a link that can lose packets.
//!
//! The bots play the scenario's script. Every tick each one sends its last
//! [`REDUNDANCY`] inputs, up to [`LEAD`] ticks ahead of the server, as a
//! real client will (07b §1, §4). Losses come from a seeded stream, so a run
//! repeats exactly.

use std::sync::Arc;

use fate_core::rng::{self, Rng as _};
use fate_core::{App, InputFrame, Tick};
use fate_game::activity::BotInputs;
use fate_game::scenarios::{self, Scenario};

use crate::link::{ConnId, InputPacket, Link, LinkEvent, Reply, Snapshot};
use crate::session::Pass;

/// Frames per packet (07b §1).
pub const REDUNDANCY: usize = 8;
/// How many ticks ahead of the server the newest frame is.
pub const LEAD: u32 = 3;

/// The bots and their link.
pub struct BotLink {
    script: Box<dyn Scenario>,
    /// The scene's own bots, when they read the world ([`BotInputs`]).
    live: Option<BotInputs>,
    bots: usize,
    /// Every bot's inputs by tick, from tick 0.
    sent: Vec<Vec<InputFrame>>,
    loss: f32,
    seed: u64,
    tick: u32,
    /// Packets sent.
    pub packets: u64,
    /// Packets lost.
    pub lost: u64,
    /// Snapshots received.
    pub snapshots: u64,
    /// The newest snapshot.
    pub last: Option<Arc<Snapshot>>,
}

impl BotLink {
    /// `bots` bots playing `scenario`'s script, losing a share `loss` (0 to
    /// 1) of their packets. `None` if there is no such scenario.
    pub fn new(scenario: &str, bots: usize, loss: f32, seed: u64) -> Option<Self> {
        // A script may depend on the seed, which it gets when its scene is
        // built. The scene itself is not needed.
        let mut script = scenarios::make(scenario)?;
        script.build(&mut App::new(), seed);
        Some(Self {
            script,
            live: None,
            bots,
            sent: Vec::new(),
            loss,
            seed,
            tick: 0,
            packets: 0,
            lost: 0,
            snapshots: 0,
            last: None,
        })
    }

    /// The same bots playing what the scene's own bots choose each tick
    /// (`live`, read from the server's world), instead of a script.
    pub fn live(
        scenario: &str,
        live: BotInputs,
        bots: usize,
        loss: f32,
        seed: u64,
    ) -> Option<Self> {
        let mut link = Self::new(scenario, bots, loss, seed)?;
        link.live = Some(live);
        Some(link)
    }

    /// How many bots there are.
    pub fn bots(&self) -> usize {
        self.bots
    }

    /// What the bots meant to do on `tick`.
    pub fn intended(&self, tick: u32) -> Option<&[InputFrame]> {
        self.sent.get(tick as usize).map(Vec::as_slice)
    }
}

/// Packet `n` is lost by a draw from random stream `LOSS_STREAM + n`, far
/// from the simulation's own streams.
const LOSS_STREAM: u64 = 1 << 32;

impl Link for BotLink {
    fn receive(&mut self, out: &mut Vec<LinkEvent>) {
        // No bot will consume the script or its growing redundancy history.
        if self.bots == 0 {
            return;
        }
        if self.tick == 0 {
            // Everyone joins at once, and gets the slot of their number.
            out.extend((0..self.bots as u64).map(|n| LinkEvent::Join {
                conn: ConnId(n),
                pass: Pass::local(n),
            }));
        }
        let newest = self.tick + LEAD;
        while self.sent.len() <= newest as usize {
            let t = Tick(self.sent.len() as u32);
            let frames = match &self.live {
                Some(live) => (live.0)(),
                None => self.script.inputs(t),
            };
            self.sent.push(frames);
        }
        let first = (newest + 1).saturating_sub(REDUNDANCY as u32);
        for player in 0..self.bots {
            self.packets += 1;
            let draw = rng::stream(self.seed, LOSS_STREAM + self.packets).next_u32();
            if (draw as f32 / u32::MAX as f32) < self.loss {
                self.lost += 1;
                continue;
            }
            let packet = InputPacket {
                first_tick: first,
                frames: self.sent[first as usize..=newest as usize]
                    .iter()
                    .filter_map(|f| f.get(player).copied())
                    .collect(),
                view_tick: None,
                rtt_ms: None,
            };
            out.push(LinkEvent::Input(ConnId(player as u64), packet));
        }
        self.tick += 1;
    }

    fn reply(&mut self, _: ConnId, _: Reply) {}

    fn send(&mut self, snapshot: &Arc<Snapshot>) {
        self.snapshots += 1;
        self.last = Some(snapshot.clone());
    }
}
