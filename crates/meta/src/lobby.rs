//! The calls a client's lobby makes for one signed-in player (FATE-60):
//! the garage, the queue, the ticket, the match result and `my_items`.
//!
//! `fate_net::lobby::MatchFlow` runs on any [`LobbyBackend`]. A backend
//! that answers at once (a store in the same process, the dev lobby over
//! TCP) leaves [`LobbyBackend::update`] at its default, and the flow asks
//! for the ticket every half second. A backend with subscriptions
//! (`fate_meta_spacetime::lobby::SpacetimeLobby`) answers reads from what
//! the server pushed, sends calls without waiting for them, and says in
//! [`LobbyBackend::update`] what changed.

use serde::{Deserialize, Serialize};

use crate::wire::{Call, Reply};
use crate::{
    ActivityId, Inventory, MatchResultRow, MetaError, RequestId, TicketStatus, VehicleId,
    VehicleView,
};

/// What changed since the last [`LobbyBackend::update`].
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Changes {
    /// The ticket (`my_ticket`).
    pub ticket: bool,
    /// The items (`my_items`).
    pub items: bool,
    /// The garage (`my_garage`).
    pub garage: bool,
    /// A call that was sent without waiting came back refused.
    pub refused: Option<MetaError>,
}

/// The lobby's calls, for one signed-in player.
pub trait LobbyBackend {
    /// A connection status to show while lobby operations are unavailable.
    fn connection_status(&self) -> Option<String> {
        None
    }
    /// The player's vehicles.
    fn garage(&mut self) -> Result<Vec<VehicleView>, MetaError>;
    /// Joins `activity`'s queue with `vehicle`. A pushing backend returns
    /// once the call is sent; a refusal comes in [`Changes::refused`].
    fn enqueue(
        &mut self,
        req: RequestId,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> Result<(), MetaError>;
    /// Leaves the queue (sent the same way).
    fn dequeue(&mut self, req: RequestId) -> Result<(), MetaError>;
    /// Where the player is between queueing and playing.
    fn ticket(&mut self) -> Result<TicketStatus, MetaError>;
    /// The player's line in a reported match. A pushing backend asks and
    /// answers `NotFound` until the answer is in.
    fn match_result(&mut self, match_id: u64) -> Result<MatchResultRow, MetaError>;
    /// The player's items (`my_items`).
    fn inventory(&mut self) -> Result<Inventory, MetaError>;
    /// Handles what arrived (a connection's messages) and says what
    /// changed. `None` for a backend without subscriptions: poll it.
    fn update(&mut self) -> Option<Changes> {
        None
    }
}

/// A lobby that is somewhere else, reached by [`crate::wire`] calls: over a
/// socket, or in another wasm module. Every one is a [`LobbyBackend`];
/// [`answer`] is the other end.
pub trait CallLobby {
    /// Runs one call.
    fn call(&mut self, call: Call) -> Result<Reply, MetaError>;
    /// [`LobbyBackend::connection_status`].
    fn status(&self) -> Option<String> {
        None
    }
    /// [`LobbyBackend::update`].
    fn changes(&mut self) -> Option<Changes> {
        None
    }
}

fn unexpected<T>(reply: &Reply) -> Result<T, MetaError> {
    Err(MetaError::Backend(format!("unexpected reply {reply:?}")))
}

impl<L: CallLobby> LobbyBackend for L {
    fn connection_status(&self) -> Option<String> {
        self.status()
    }
    fn garage(&mut self) -> Result<Vec<VehicleView>, MetaError> {
        match self.call(Call::Garage)? {
            Reply::Garage(g) => Ok(g),
            r => unexpected(&r),
        }
    }
    fn enqueue(
        &mut self,
        req: RequestId,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> Result<(), MetaError> {
        match self.call(Call::Enqueue {
            req,
            activity,
            vehicle,
        })? {
            // A store answers with the ticket, a pushing lobby once it sent
            // the call.
            Reply::Ticket(_) | Reply::Unit => Ok(()),
            r => unexpected(&r),
        }
    }
    fn dequeue(&mut self, req: RequestId) -> Result<(), MetaError> {
        match self.call(Call::Dequeue { req })? {
            Reply::Unit => Ok(()),
            r => unexpected(&r),
        }
    }
    fn ticket(&mut self) -> Result<TicketStatus, MetaError> {
        match self.call(Call::Ticket)? {
            Reply::TicketStatus(t) => Ok(t),
            r => unexpected(&r),
        }
    }
    fn match_result(&mut self, match_id: u64) -> Result<MatchResultRow, MetaError> {
        match self.call(Call::MatchResult { match_id })? {
            Reply::MatchResult(row) => Ok(*row),
            r => unexpected(&r),
        }
    }
    fn inventory(&mut self) -> Result<Inventory, MetaError> {
        match self.call(Call::Inventory)? {
            Reply::Inventory(i) => Ok(i),
            r => unexpected(&r),
        }
    }
    fn update(&mut self) -> Option<Changes> {
        self.changes()
    }
}

/// Runs a [`CallLobby`]'s call on `lobby`. Calls that are not a lobby's are
/// refused.
pub fn answer(lobby: &mut impl LobbyBackend, call: Call) -> Result<Reply, MetaError> {
    match call {
        Call::Garage => lobby.garage().map(Reply::Garage),
        Call::Enqueue {
            req,
            activity,
            vehicle,
        } => lobby
            .enqueue(req, activity, vehicle)
            .map(|()| Reply::Unit),
        Call::Dequeue { req } => lobby.dequeue(req).map(|()| Reply::Unit),
        Call::Ticket => lobby.ticket().map(Reply::TicketStatus),
        Call::MatchResult { match_id } => lobby
            .match_result(match_id)
            .map(|row| Reply::MatchResult(Box::new(row))),
        Call::Inventory => lobby.inventory().map(Reply::Inventory),
        _ => Err(MetaError::Unauthorized),
    }
}
