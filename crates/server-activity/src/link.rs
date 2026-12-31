//! The seam between the server and its players' connections.

use std::sync::Arc;

use fate_core::InputFrame;
use fate_game::garage::Loadout;
use fate_game::replicate::{NetChanges, NetId, Replica};
use fate_net::activity::ActivityState;

use crate::lifecycle::Phase;
use crate::session::{Joined, Pass, Refusal};

/// One connection. The transport numbers them and never reuses a number.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ConnId(pub u64);

/// Inputs from one player: consecutive ticks from `first_tick`. A client
/// repeats its recent frames in every packet, so a lost one costs nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct InputPacket {
    /// The tick of `frames[0]`.
    pub first_tick: u32,
    /// One frame per tick.
    pub frames: Vec<InputFrame>,
    /// The server tick the client was drawing when it sent the newest frame
    /// (its interpolation delay included), for lag-compensated hits
    /// (FATE-59). `None`: no rewind.
    pub view_tick: Option<u32>,
    /// The link's measured round-trip time, ms, for the lag guard.
    pub rtt_ms: Option<f32>,
}

/// What happened on a connection.
#[derive(Clone, Debug, PartialEq)]
pub enum LinkEvent {
    /// A client asks to play. The transport has checked its join token with
    /// [`crate::door::Door`].
    Join {
        /// The new connection.
        conn: ConnId,
        /// Who it is.
        pass: Pass,
    },
    /// The connection closed or timed out.
    Lost(ConnId),
    /// Inputs arrived.
    Input(ConnId, InputPacket),
}

/// The server's answer to one connection.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Reply {
    /// It plays.
    Accepted(Joined),
    /// It plays, and its player should read this.
    Notice(String),
    /// It does not; the transport closes the connection.
    Refused(Refusal),
}

/// The replicated state after a tick, before any per-client selection or
/// quantisation (FATE-54).
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Completed ticks.
    pub tick: u32,
    /// Where the match is.
    pub phase: Phase,
    /// The first tick players control their vehicles and the first they no
    /// longer do, as far as either is known.
    pub playing: Option<(u32, Option<u32>)>,
    /// Ids that appeared or went since the last snapshot.
    pub changes: NetChanges,
    /// Every replicated object, in id order.
    pub replicas: Vec<Replica>,
    /// Rounds that hit a vehicle since the last snapshot, for each
    /// shooter's hit marker (FATE-57).
    pub hits: Vec<NetHit>,
    /// Vehicles wrecked since the last snapshot.
    pub wrecked: Vec<NetId>,
    /// The whole world (`fate_game::rewind::capture_world`) when a player has
    /// joined since the match started.
    pub world: Option<Arc<Vec<u8>>>,
    /// Every vehicle put in place of a scene's one so far, in order: each
    /// client does the same in its world.
    pub loadouts: Arc<Vec<SlotLoadout>>,
    /// What the activity's HUD shows (FATE-63).
    pub activity: Arc<ActivityState>,
}

/// A player's vehicle, in place of the one their slot had
/// ([`fate_game::match_vehicle`]).
#[derive(Clone, Debug, PartialEq)]
pub struct SlotLoadout {
    /// The player's slot.
    pub slot: usize,
    /// The vehicle, its parts and its weapons.
    pub loadout: Loadout,
}

/// A round that hit a vehicle part.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct NetHit {
    /// The vehicle that fired.
    pub shooter: NetId,
    /// The vehicle hit.
    pub target: NetId,
    /// The part hit, in assembly order.
    pub part: usize,
    /// Damage dealt.
    pub damage: f32,
}

/// What went over the link since the start.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Traffic {
    /// Received.
    pub bytes_in: u64,
    /// Sent.
    pub bytes_out: u64,
    /// Snapshots a player did not get because their last one was still being
    /// written.
    pub snapshots_skipped: u64,
}

/// Connections to the players, polled by the simulation thread. No call may
/// block.
pub trait Link {
    /// Moves what has happened into `out`, in order.
    fn receive(&mut self, out: &mut Vec<LinkEvent>);
    /// Answers a join, or closes a connection whose player joined again.
    fn reply(&mut self, conn: ConnId, reply: Reply);
    /// Sends a snapshot to every player.
    fn send(&mut self, snapshot: &Arc<Snapshot>);
    /// Bytes on the wire so far. A link with no wire has none.
    fn traffic(&self) -> Traffic {
        Traffic::default()
    }
}
