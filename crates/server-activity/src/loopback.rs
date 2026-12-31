//! Bots in the server's own process, over a link that can lose packets.
//!
//! The bots play the scenario's script, or in Scrapyard Brawl drive and shoot
//! by what the last snapshot shows them, as a player would. Every tick each one sends its last
//! [`REDUNDANCY`] inputs, up to [`LEAD`] ticks ahead of the server, as a
//! real client will (07b §1, §4). Losses come from a seeded stream, so a run
//! repeats exactly.

use std::sync::Arc;

use fate_core::rng::{self, Rng as _};
use fate_core::{App, InputFrame, Tick, WorldOrigin};
use fate_game::activity::BotInputs;
use fate_game::brawl::{BrawlDef, BrawlRun};
use fate_game::replicate::{Detail, Motion};
use fate_game::scenarios::{self, BrawlBot, BrawlView, Scenario};

use crate::link::{ConnId, InputPacket, Link, LinkEvent, Reply, Snapshot};
use crate::server::HOLD;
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
    /// Scrapyard Brawl's rules and bots, when that is the scenario.
    brawl: Option<(BrawlDef, Vec<BrawlBot>)>,
    /// What each bot joins with, and the slot it got.
    seats: Vec<(Pass, usize)>,
    /// Every slot's inputs by tick, from tick 0.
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
    /// What the server told each bot's player: (bot, text).
    pub notices: Vec<(usize, String)>,
}

impl BotLink {
    /// `bots` bots playing `scenario`'s script, losing a share `loss` (0 to
    /// 1) of their packets. `None` if there is no such scenario.
    pub fn new(scenario: &str, bots: usize, loss: f32, seed: u64) -> Option<Self> {
        // A script may depend on the seed, which it gets when its scene is
        // built. The scene itself is not needed.
        let mut script = scenarios::make(scenario)?;
        let mut app = App::new();
        script.build(&mut app, seed);
        let brawl = app.world.get_resource::<BrawlRun>().map(|run| {
            let all = usize::from(script.players());
            (run.def.clone(), BrawlBot::team_sheet(&run.def, all, seed))
        });
        Some(Self {
            script,
            live: None,
            brawl,
            seats: (0..bots).map(|n| (Pass::local(n as u64), n)).collect(),
            sent: Vec::new(),
            loss,
            seed,
            tick: 0,
            packets: 0,
            lost: 0,
            snapshots: 0,
            last: None,
            notices: Vec::new(),
        })
    }

    /// Joins with `passes`, one for each bot, instead of local ones.
    pub fn with_passes(mut self, passes: Vec<Pass>) -> Self {
        self.seats = passes
            .into_iter()
            .enumerate()
            .map(|(n, p)| (p, n))
            .collect();
        self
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
        self.seats.len()
    }

    /// What the bots meant to do on `tick`.
    pub fn intended(&self, tick: u32) -> Option<&[InputFrame]> {
        self.sent.get(tick as usize).map(Vec::as_slice)
    }
}

/// What the Brawl bots do on `tick`, going by snapshot `s`.
fn brawl_inputs(
    def: &BrawlDef,
    bots: &mut [BrawlBot],
    s: Option<&Snapshot>,
    tick: u32,
) -> Vec<InputFrame> {
    let origin = WorldOrigin::default();
    let seen: Vec<(usize, &Motion)> = s
        .into_iter()
        .flat_map(|s| &s.replicas)
        .filter_map(|r| match &r.detail {
            Detail::Vehicle(v) => Some((v.driver?, &r.motion)),
            _ => None,
        })
        .collect();
    bots.iter_mut()
        .map(|bot| {
            let Some((_, me)) = seen.iter().find(|(d, _)| *d == bot.slot) else {
                return HOLD;
            };
            let team = def.team(bot.slot);
            let (enemies, friends) = seen
                .iter()
                .filter(|(d, _)| *d != bot.slot)
                .map(|(d, m)| (*d, origin.to_local(m.pos)))
                .partition(|(d, _)| def.team(*d) != team);
            let view = BrawlView {
                tick,
                pos: origin.to_local(me.pos),
                rot: me.rot,
                vel: me.lin_vel,
                enemies,
                friends,
            };
            bot.input(def, &view)
        })
        .collect()
}

/// Packet `n` is lost by a draw from random stream `LOSS_STREAM + n`, far
/// from the simulation's own streams.
const LOSS_STREAM: u64 = 1 << 32;

impl Link for BotLink {
    fn receive(&mut self, out: &mut Vec<LinkEvent>) {
        // No bot will consume the script or its growing redundancy history.
        if self.seats.is_empty() {
            return;
        }
        if self.tick == 0 {
            // Everyone joins at once. Without teams, they get the slot of
            // their number.
            out.extend(
                self.seats
                    .iter()
                    .zip(0..)
                    .map(|((pass, _), n)| LinkEvent::Join {
                        conn: ConnId(n),
                        pass: pass.clone(),
                    }),
            );
        }
        let newest = self.tick + LEAD;
        while self.sent.len() <= newest as usize {
            let t = Tick(self.sent.len() as u32);
            let frames = match (&mut self.brawl, &self.live) {
                (Some((def, bots)), _) => brawl_inputs(def, bots, self.last.as_deref(), t.0),
                (None, Some(live)) => (live.0)(),
                (None, None) => self.script.inputs(t),
            };
            self.sent.push(frames);
        }
        let first = (newest + 1).saturating_sub(REDUNDANCY as u32);
        for (player, (_, slot)) in self.seats.iter().enumerate() {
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
                    .filter_map(|f| f.get(*slot).copied())
                    .collect(),
                view_tick: None,
                rtt_ms: None,
            };
            out.push(LinkEvent::Input(ConnId(player as u64), packet));
        }
        self.tick += 1;
    }

    fn reply(&mut self, conn: ConnId, reply: Reply) {
        let bot = conn.0 as usize;
        match reply {
            Reply::Accepted(j) => {
                if let Some(seat) = self.seats.get_mut(bot) {
                    seat.1 = j.slot;
                }
            }
            Reply::Notice(text) => self.notices.push((bot, text)),
            Reply::Refused(_) => {}
        }
    }

    fn send(&mut self, snapshot: &Arc<Snapshot>) {
        self.snapshots += 1;
        self.last = Some(snapshot.clone());
    }
}
