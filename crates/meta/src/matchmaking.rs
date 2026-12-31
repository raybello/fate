//! Matchmaking (07b §7, FATE-60): what the queue, the orchestrator and the
//! join tokens carry.
//!
//! ```text
//! enqueue -> queued -> claim_match -> starting -> register_instance -> ready
//!              ^                         |                               |
//!              +---- close_match (requeue) ------- close_match -----> released
//! ```

use serde::{Deserialize, Serialize};

use crate::ids::*;
use crate::types::{ItemView, ServerAuth, VehicleView};

/// One player waiting in the queue.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueEntry {
    /// The ticket. Tickets rise, so the lowest has waited longest.
    pub ticket: u64,
    /// What they queue for.
    pub activity: ActivityId,
    /// The vehicle they bring, locked for the run.
    pub vehicle: VehicleId,
    /// When they joined the queue, store time in ms.
    pub enqueued_ms: u64,
    /// Their rating then.
    pub mmr: i32,
}

/// How full one activity's queue is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct QueueDepth {
    /// The activity.
    pub activity: ActivityId,
    /// Players waiting.
    pub waiting: u32,
    /// How long the first of them has waited, ms.
    pub oldest_ms: u64,
}

/// A match's state.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum MatchState {
    /// Players are picked and the server is starting.
    Starting,
    /// The server is up at the match's address.
    Running,
    /// Over, or it never started.
    Closed,
    /// Its result is in (FATE-61): loot rolled, mmr moved. Still holding
    /// its players until the orchestrator closes it. Last, so the stored
    /// codes of the others do not change.
    Reported,
}

/// A match (07a `match_instance`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MatchRow {
    /// The activity.
    pub activity: ActivityId,
    /// Where it is.
    pub state: MatchState,
    /// The orchestrator that claimed it (its `server_key` id).
    pub orchestrator: u32,
    /// The server's address, once running.
    pub addr: String,
    /// When it was claimed, store time in ms.
    pub claimed_ms: u64,
    /// The players, in ticket order.
    pub players: Vec<AccountId>,
    /// The activity server that runs it and alone may report its result
    /// (its `server_key` id), once registered (FATE-61).
    #[serde(default)]
    pub server_id: Option<u32>,
}

/// A player's place in a match that is starting or running.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Seat {
    /// The match.
    pub match_id: u64,
    /// The team; 0 in an activity without teams.
    pub team: u8,
    /// The queue entry it came from, to put back if the server never starts.
    pub entry: QueueEntry,
    /// The signed join token, once the server is up.
    pub token: Vec<u8>,
}

/// The garage vehicle a player brings to a match, as it was when the match
/// claimed them. The run lock keeps it from changing until the match is over.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BroughtVehicle {
    /// The vehicle.
    pub vehicle: VehicleView,
    /// Its fitted items: parts and weapons.
    pub items: Vec<ItemView>,
}

/// A claimed player, for the orchestrator.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ClaimedPlayer {
    /// Who.
    pub account: AccountId,
    /// The vehicle they bring.
    pub vehicle: VehicleId,
    /// Their team.
    pub team: u8,
    /// What that vehicle is and carries. `None` when they no longer own it
    /// in working order: they get the activity's own vehicle.
    pub brought: Option<BroughtVehicle>,
}

/// A claimed match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct MatchClaim {
    /// The match, never reused.
    pub match_id: u64,
    /// The activity.
    pub activity: ActivityId,
    /// Its players, in ticket order.
    pub players: Vec<ClaimedPlayer>,
}

/// Where a player is between queueing and playing (the `my_ticket` view).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum TicketStatus {
    /// Not queued and not in a match.
    None,
    /// Waiting.
    Queued {
        /// The activity.
        activity: ActivityId,
        /// How long so far, ms.
        waited_ms: u64,
    },
    /// Picked; the server is starting.
    Starting {
        /// The match.
        match_id: u64,
    },
    /// Connect to `addr` and present `token`.
    Ready {
        /// The match.
        match_id: u64,
        /// Host and port.
        addr: String,
        /// A [`SignedToken`], encoded.
        token: Vec<u8>,
    },
}

/// Teams for players rated `mmr`, by snake draft: the best goes to team 0,
/// the next two to team 1, the next two to team 0 and so on (with more teams,
/// the order runs up and back down). Equal ratings keep their order. One team
/// or none puts everyone in team 0.
pub fn snake_draft(mmr: &[i32], teams: u8) -> Vec<u8> {
    let mut order: Vec<usize> = (0..mmr.len()).collect();
    order.sort_by_key(|&i| (std::cmp::Reverse(mmr[i]), i));
    let n = usize::from(teams.max(1));
    let mut out = vec![0; mmr.len()];
    for (k, i) in order.into_iter().enumerate() {
        let (round, pick) = (k / n, k % n);
        let team = if round % 2 == 0 { pick } else { n - 1 - pick };
        out[i] = team as u8;
    }
    out
}

/// What lets one player into one match.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct JoinToken {
    /// The match.
    pub match_id: u64,
    /// Who.
    pub account: AccountId,
    /// The vehicle they bring.
    pub vehicle: VehicleId,
    /// The team they play in.
    pub team: u8,
    /// Last moment of a first join, ms since the Unix epoch.
    pub exp_ms: u64,
    /// What `vehicle` is and carries, from the store. The signature covers
    /// it, so the activity server can build it without asking the store.
    pub brought: Option<BroughtVehicle>,
}

/// A token with the orchestrator's signature over
/// [`crate::signing::join_token`].
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SignedToken {
    /// The token.
    pub token: JoinToken,
    /// The signature.
    pub auth: ServerAuth,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_snake_draft_balances_two_teams() {
        // By rating: 1900 1800 1700 1600 1500 1400 go 0 1 1 0 0 1.
        let mmr = [1500, 1900, 1400, 1800, 1600, 1700];
        assert_eq!(snake_draft(&mmr, 2), [0, 0, 1, 1, 0, 1]);
        // Everyone the same: ticket order, and equal teams.
        assert_eq!(snake_draft(&[1000; 4], 2), [0, 1, 1, 0]);
        assert_eq!(snake_draft(&[1, 2, 3], 0), [0, 0, 0]);
        assert_eq!(snake_draft(&[6, 5, 4, 3, 2, 1], 3), [0, 1, 2, 2, 1, 0]);
    }
}
