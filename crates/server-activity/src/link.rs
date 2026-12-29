//! The seam between the server and its players' connections.

use std::sync::Arc;

use fate_core::InputFrame;
use fate_game::replicate::{NetChanges, Replica};

/// Inputs from one player: consecutive ticks from `first_tick`. A client
/// repeats its recent frames in every packet, so a lost one costs nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct InputPacket {
    /// Player slot. The connection sets it, never the client.
    pub player: usize,
    /// The tick of `frames[0]`.
    pub first_tick: u32,
    /// One frame per tick.
    pub frames: Vec<InputFrame>,
}

/// The replicated state after a tick, before any per-client selection or
/// quantisation (FATE-54).
#[derive(Clone, Debug, PartialEq)]
pub struct Snapshot {
    /// Completed ticks.
    pub tick: u32,
    /// Ids that appeared or went since the last snapshot.
    pub changes: NetChanges,
    /// Every replicated object, in id order.
    pub replicas: Vec<Replica>,
}

/// Connections to the players, polled by the simulation thread. Neither call
/// may block.
pub trait Link {
    /// Moves the packets that have arrived into `out`.
    fn receive(&mut self, out: &mut Vec<InputPacket>);
    /// Sends a snapshot to every player.
    fn send(&mut self, snapshot: &Arc<Snapshot>);
}
