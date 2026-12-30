//! The client's way from the title screen into a match and back (FATE-60,
//! FATE-61): queue an activity with a garage vehicle, wait, take the join
//! token, play, then read the result and watch the drops arrive.
//!
//! [`MatchFlow`] is the state machine; it does no I/O. It talks to the meta
//! store through a [`LobbyBackend`]: [`StoreBackend`] runs the calls on a
//! [`MetaStore`] in this process (the memory store in tests and the dev
//! host), and the clients have one over the network. The UI shows
//! [`MatchFlow::stage`] and calls [`MatchFlow::queue`],
//! [`MatchFlow::cancel`], [`MatchFlow::playing`] and
//! [`MatchFlow::match_over`]; [`MatchFlow::poll`] says when to connect.
//!
//! ```text
//! Idle -queue-> Queued -claim-> Starting -register-> Ready -connect-> Playing
//!   ^             |cancel                                              |over
//!   |             v                                                    v
//!   +-------- (Idle)                 Results <-result row-- Reporting
//! ```

use std::collections::BTreeSet;

use fate_meta::{
    ActivityId, Inventory, ItemId, ItemView, MatchResultRow, MetaError, MetaStore, RequestId,
    Session, TicketStatus, VehicleId, VehicleView,
};

pub use fate_meta::lobby::{Changes, LobbyBackend};

/// A [`LobbyBackend`] on a store in this process, for session `session`.
pub struct StoreBackend<S> {
    /// The store.
    pub store: S,
    /// The player.
    pub session: Session,
}

impl<S: std::ops::Deref> LobbyBackend for StoreBackend<S>
where
    S::Target: MetaStore,
{
    fn garage(&mut self) -> Result<Vec<VehicleView>, MetaError> {
        pollster::block_on(self.store.garage(&self.session))
    }
    fn enqueue(
        &mut self,
        req: RequestId,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> Result<(), MetaError> {
        pollster::block_on(self.store.enqueue(req, &self.session, activity, vehicle)).map(|_| ())
    }
    fn dequeue(&mut self, req: RequestId) -> Result<(), MetaError> {
        pollster::block_on(self.store.dequeue(req, &self.session))
    }
    fn ticket(&mut self) -> Result<TicketStatus, MetaError> {
        pollster::block_on(self.store.ticket(&self.session))
    }
    fn match_result(&mut self, match_id: u64) -> Result<MatchResultRow, MetaError> {
        pollster::block_on(self.store.match_result(&self.session, match_id))
    }
    fn inventory(&mut self) -> Result<Inventory, MetaError> {
        pollster::block_on(self.store.inventory(&self.session))
    }
}

/// How often the flow asks the store, ms.
pub const POLL_MS: u64 = 500;
/// How long it waits for the result of a match that ended, ms.
pub const RESULT_WAIT_MS: u64 = 60_000;

/// A finished match, as the results screen shows it.
#[derive(Clone, Debug, PartialEq)]
pub struct Results {
    /// The player's stored line, mmr change and receipt.
    pub row: MatchResultRow,
    /// The receipt's items that have shown up in `my_items` so far.
    pub arrived: Vec<ItemView>,
}

impl Results {
    /// Every item the receipt promised is in `my_items`.
    pub fn all_arrived(&self) -> bool {
        self.arrived.len() >= self.row.receipt.items.len()
    }
}

/// Where the player is.
#[derive(Clone, Debug, PartialEq)]
pub enum Stage {
    /// On the title screen, not queued.
    Idle,
    /// Waiting for a match.
    Queued {
        /// The activity.
        activity: ActivityId,
        /// The vehicle brought.
        vehicle: VehicleId,
        /// How long so far, ms (the store's count).
        waited_ms: u64,
    },
    /// Picked: the server is starting.
    Starting {
        /// The match.
        match_id: u64,
    },
    /// The token is here: connect.
    Ready {
        /// The match.
        match_id: u64,
        /// Host and port of the server.
        addr: String,
        /// The signed join token.
        token: Vec<u8>,
    },
    /// In the match.
    Playing {
        /// The match.
        match_id: u64,
    },
    /// The match is over; waiting for the server's report to land.
    Reporting {
        /// The match.
        match_id: u64,
        /// Since when, ms.
        since_ms: u64,
    },
    /// The result.
    Results(Box<Results>),
    /// Something went wrong; back to the title from here.
    Failed(String),
}

/// What [`MatchFlow::poll`] asks the client to do.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Action {
    /// Connect to `addr` with `token` (once per match).
    Connect {
        /// The match.
        match_id: u64,
        /// Host and port.
        addr: String,
        /// The signed join token.
        token: Vec<u8>,
    },
}

/// One player's way through the lobby. See the module docs.
#[derive(Clone, Debug)]
pub struct MatchFlow {
    stage: Stage,
    /// Items owned before the match, to tell the drops.
    before: BTreeSet<ItemId>,
    last_poll_ms: Option<u64>,
    connect_sent: Option<u64>,
    /// A ticket row has been seen since queueing.
    ticket_seen: bool,
    nonce: u128,
    seq: u64,
}

impl MatchFlow {
    /// Idle. `nonce` keeps this player's request ids apart from another
    /// run's (the store remembers them): a clock reading will do.
    pub fn new(nonce: u128) -> Self {
        Self {
            stage: Stage::Idle,
            before: BTreeSet::new(),
            last_poll_ms: None,
            connect_sent: None,
            ticket_seen: false,
            nonce,
            seq: 0,
        }
    }

    /// Where the player is.
    pub fn stage(&self) -> &Stage {
        &self.stage
    }

    fn request(&mut self) -> RequestId {
        self.seq += 1;
        (self.nonce << 32) ^ u128::from(self.seq)
    }

    /// Queues for `activity` with `vehicle`.
    pub fn queue(
        &mut self,
        b: &mut dyn LobbyBackend,
        activity: ActivityId,
        vehicle: VehicleId,
    ) -> Result<(), MetaError> {
        self.before = b.inventory()?.items.iter().map(|i| i.id).collect();
        let req = self.request();
        b.enqueue(req, activity, vehicle)?;
        self.stage = Stage::Queued {
            activity,
            vehicle,
            waited_ms: 0,
        };
        self.last_poll_ms = None;
        self.ticket_seen = false;
        Ok(())
    }

    /// Leaves the queue. Only while queued: once picked, the match is on.
    pub fn cancel(&mut self, b: &mut dyn LobbyBackend) -> Result<(), MetaError> {
        if !matches!(self.stage, Stage::Queued { .. }) {
            return Err(MetaError::Conflict);
        }
        let req = self.request();
        b.dequeue(req)?;
        self.stage = Stage::Idle;
        Ok(())
    }

    /// The client joined the server: the match is on.
    pub fn playing(&mut self) {
        if let Stage::Ready { match_id, .. } = self.stage {
            self.stage = Stage::Playing { match_id };
        }
    }

    /// The match ended (or the client left it) at `now_ms`: wait for the
    /// result.
    pub fn match_over(&mut self, now_ms: u64) {
        if let Stage::Ready { match_id, .. } | Stage::Playing { match_id } = self.stage {
            self.stage = Stage::Reporting {
                match_id,
                since_ms: now_ms,
            };
            self.last_poll_ms = None;
        }
    }

    /// Waits for the result of `match_id`, played before this flow existed
    /// (the web page reloads into the match and back, FATE-60).
    pub fn resume_reporting(&mut self, match_id: u64, now_ms: u64) {
        self.stage = Stage::Reporting {
            match_id,
            since_ms: now_ms,
        };
        self.last_poll_ms = None;
    }

    /// Back to the title from the results or a failure.
    pub fn done(&mut self) {
        if matches!(self.stage, Stage::Results(_) | Stage::Failed(_)) {
            self.stage = Stage::Idle;
        }
    }

    /// Takes in what changed: every call with a backend that pushes, else
    /// at most every [`POLL_MS`]. A result is asked for at most every
    /// [`POLL_MS`] either way.
    pub fn poll(&mut self, b: &mut dyn LobbyBackend, now_ms: u64) -> Option<Action> {
        let changes = b.update();
        if let Some(e) = changes.as_ref().and_then(|c| c.refused.clone())
            && matches!(self.stage, Stage::Queued { .. } | Stage::Starting { .. })
        {
            self.stage = Stage::Failed(format!("matchmaking: {e}"));
            return None;
        }
        let due = self
            .last_poll_ms
            .is_none_or(|l| now_ms.saturating_sub(l) >= POLL_MS);
        let pushed = changes.is_some();
        if !pushed && !due {
            return None;
        }
        if due {
            self.last_poll_ms = Some(now_ms);
        }
        match self.stage.clone() {
            Stage::Queued { .. } | Stage::Starting { .. } => self.poll_ticket(b, pushed),
            Stage::Reporting { match_id, since_ms } if due => {
                self.poll_result(b, match_id, since_ms, now_ms);
                None
            }
            Stage::Results(r)
                if !r.all_arrived() && changes.as_ref().is_none_or(|c| c.items || due) =>
            {
                self.poll_drops(b, *r);
                None
            }
            _ => None,
        }
    }

    fn poll_ticket(&mut self, b: &mut dyn LobbyBackend, pushed: bool) -> Option<Action> {
        let t = match b.ticket() {
            Ok(t) => t,
            // The store is unreachable for now: ask again.
            Err(MetaError::Backend(_)) => return None,
            Err(e) => {
                self.stage = Stage::Failed(format!("matchmaking: {e}"));
                return None;
            }
        };
        match t {
            TicketStatus::Queued { waited_ms, .. } => {
                self.ticket_seen = true;
                if let Stage::Queued {
                    activity, vehicle, ..
                } = self.stage
                {
                    self.stage = Stage::Queued {
                        activity,
                        vehicle,
                        waited_ms,
                    };
                }
            }
            TicketStatus::Starting { match_id } => {
                self.ticket_seen = true;
                self.stage = Stage::Starting { match_id };
            }
            TicketStatus::Ready {
                match_id,
                addr,
                token,
            } => {
                self.ticket_seen = true;
                self.stage = Stage::Ready {
                    match_id,
                    addr: addr.clone(),
                    token: token.clone(),
                };
                if self.connect_sent != Some(match_id) {
                    self.connect_sent = Some(match_id);
                    return Some(Action::Connect {
                        match_id,
                        addr,
                        token,
                    });
                }
            }
            // A pushed ticket can lag the enqueue: no row yet is no news.
            TicketStatus::None if pushed && !self.ticket_seen => {}
            // The server never came up and the match was closed.
            TicketStatus::None => {
                self.stage = Stage::Failed("the match could not start".into());
            }
        }
        None
    }

    fn poll_result(&mut self, b: &mut dyn LobbyBackend, match_id: u64, since: u64, now: u64) {
        match b.match_result(match_id) {
            Ok(row) => self.poll_drops(
                b,
                Results {
                    row,
                    arrived: Vec::new(),
                },
            ),
            // Not reported yet.
            Err(MetaError::NotFound | MetaError::Backend(_)) => {
                if now.saturating_sub(since) > RESULT_WAIT_MS {
                    self.stage = Stage::Failed("no result for this match".into());
                }
            }
            Err(e) => self.stage = Stage::Failed(format!("results: {e}")),
        }
    }

    /// The receipt's items that are in `my_items` now and were not before
    /// the match.
    fn poll_drops(&mut self, b: &mut dyn LobbyBackend, mut r: Results) {
        if let Ok(inv) = b.inventory() {
            let promised: BTreeSet<ItemId> = r.row.receipt.items.iter().map(|i| i.id).collect();
            r.arrived = inv
                .items
                .into_iter()
                .filter(|i| promised.contains(&i.id) && !self.before.contains(&i.id))
                .collect();
        }
        self.stage = Stage::Results(Box::new(r));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_meta::{GrantReceipt, PlayerResult};

    /// A store that answers from fields.
    #[derive(Default)]
    struct Fake {
        ticket: Option<TicketStatus>,
        result: Option<MatchResultRow>,
        items: Vec<ItemView>,
        queued: u32,
        left: u32,
        /// Some: a backend with subscriptions, and what it pushes next.
        push: Option<Changes>,
    }

    impl LobbyBackend for Fake {
        fn garage(&mut self) -> Result<Vec<VehicleView>, MetaError> {
            Ok(Vec::new())
        }
        fn enqueue(&mut self, _: RequestId, a: ActivityId, _: VehicleId) -> Result<(), MetaError> {
            self.queued += 1;
            self.ticket = Some(TicketStatus::Queued {
                activity: a,
                waited_ms: 0,
            });
            Ok(())
        }
        fn dequeue(&mut self, _: RequestId) -> Result<(), MetaError> {
            self.left += 1;
            Ok(())
        }
        fn ticket(&mut self) -> Result<TicketStatus, MetaError> {
            self.ticket.clone().ok_or(MetaError::NotFound)
        }
        fn match_result(&mut self, _: u64) -> Result<MatchResultRow, MetaError> {
            self.result.clone().ok_or(MetaError::NotFound)
        }
        fn inventory(&mut self) -> Result<Inventory, MetaError> {
            Ok(Inventory {
                items: self.items.clone(),
                materials: Vec::new(),
                patterns: Vec::new(),
            })
        }
        fn update(&mut self) -> Option<Changes> {
            self.push.as_mut().map(std::mem::take)
        }
    }

    fn item(id: ItemId) -> ItemView {
        ItemView {
            id,
            archetype: fate_meta::ArchetypeId::of("tire.mud"),
            rarity: fate_meta::Rarity::Common,
            perks: Vec::new(),
            tuning: Vec::new(),
            condition: 1000,
            origin: None,
            sandbox: false,
            equipped_on: None,
            source: fate_meta::ItemSource::Drop,
            chip_stats: Vec::new(),
        }
    }

    #[test]
    fn queue_wait_connect_play_and_see_the_drops_arrive() {
        let mut b = Fake {
            items: vec![item(1)],
            ..Default::default()
        };
        let duel = ActivityId::of("activity.net_duel");
        let mut f = MatchFlow::new(7);
        f.queue(&mut b, duel, 3).expect("queues");
        b.ticket = Some(TicketStatus::Queued {
            activity: duel,
            waited_ms: 2_500,
        });
        assert_eq!(f.poll(&mut b, 0), None);
        assert!(matches!(
            f.stage(),
            Stage::Queued {
                waited_ms: 2_500,
                ..
            }
        ));
        assert_eq!(f.poll(&mut b, 100), None, "not yet: every 500 ms");
        b.ticket = Some(TicketStatus::Ready {
            match_id: 9,
            addr: "127.0.0.1:4433".into(),
            token: vec![1, 2],
        });
        let connect = f.poll(&mut b, 600);
        assert!(matches!(connect, Some(Action::Connect { match_id: 9, .. })));
        assert_eq!(f.poll(&mut b, 1200), None, "connect once");
        f.playing();
        f.match_over(5_000);
        assert_eq!(f.poll(&mut b, 5_000), None);
        assert!(
            matches!(f.stage(), Stage::Reporting { .. }),
            "not reported yet"
        );
        let mut row = MatchResultRow {
            match_id: 9,
            activity: duel,
            duration_s: 45,
            line: PlayerResult::new(5, 100),
            mmr_before: 1000,
            mmr_after: 1012,
            receipt: GrantReceipt {
                account: 5,
                items: vec![item(2), item(3)],
                materials: Vec::new(),
                refused: Vec::new(),
            },
        };
        row.line.role = "driver".into();
        b.result = Some(row);
        b.items.push(item(2));
        f.poll(&mut b, 5_600);
        let Stage::Results(r) = f.stage() else {
            panic!("{:?}", f.stage())
        };
        assert_eq!(r.arrived.len(), 1, "one of the two drops is in my_items");
        b.items.push(item(3));
        f.poll(&mut b, 6_200);
        let Stage::Results(r) = f.stage() else {
            panic!()
        };
        assert!(r.all_arrived());
        f.done();
        assert_eq!(f.stage(), &Stage::Idle);
    }

    #[test]
    fn cancel_leaves_the_queue_only_while_queued() {
        let mut b = Fake::default();
        let mut f = MatchFlow::new(1);
        f.queue(&mut b, ActivityId::of("a"), 1).expect("queues");
        f.cancel(&mut b).expect("leaves");
        assert_eq!((f.stage(), b.left), (&Stage::Idle, 1));
        assert_eq!(f.cancel(&mut b), Err(MetaError::Conflict));
        f.queue(&mut b, ActivityId::of("a"), 1).expect("queues");
        b.ticket = Some(TicketStatus::Starting { match_id: 4 });
        f.poll(&mut b, 0);
        assert_eq!(f.cancel(&mut b), Err(MetaError::Conflict), "picked already");
    }

    #[test]
    fn a_match_that_never_starts_fails_back_to_the_title() {
        let mut b = Fake::default();
        let mut f = MatchFlow::new(1);
        f.queue(&mut b, ActivityId::of("a"), 1).expect("queues");
        b.ticket = Some(TicketStatus::None);
        f.poll(&mut b, 0);
        assert!(matches!(f.stage(), Stage::Failed(_)));
        f.done();
        assert_eq!(f.stage(), &Stage::Idle);
    }

    #[test]
    fn a_pushing_backend_is_read_every_frame_and_a_refusal_fails() {
        let mut b = Fake {
            push: Some(Changes::default()),
            ..Default::default()
        };
        let mut f = MatchFlow::new(3);
        f.queue(&mut b, ActivityId::of("a"), 1).expect("queues");
        // The ticket row has not arrived: still queued, not failed.
        b.ticket = Some(TicketStatus::None);
        f.poll(&mut b, 0);
        assert!(matches!(f.stage(), Stage::Queued { .. }), "{:?}", f.stage());
        // Pushed: no half-second wait between reads.
        b.ticket = Some(TicketStatus::Starting { match_id: 2 });
        f.poll(&mut b, 10);
        assert!(matches!(f.stage(), Stage::Starting { match_id: 2 }));
        // A refused call fails the queue.
        b.push = Some(Changes {
            refused: Some(MetaError::Conflict),
            ..Default::default()
        });
        f.poll(&mut b, 20);
        assert!(matches!(f.stage(), Stage::Failed(_)));
    }
}
