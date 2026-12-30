//! The match's phases.
//!
//! ```text
//! Lobby -> Countdown -> Running -> Ended -> Closed
//!   \___________\__________\_______________/   nobody left, or too few came
//! ```

use fate_core::TICK_HZ;
use fate_game::activity::ActivityDef;

/// Where the match is. `until` is the first tick after the phase.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Phase {
    /// Players join; vehicles hold still.
    Lobby {
        /// When the wait ends.
        until: u32,
    },
    /// Everyone is in; vehicles hold still.
    Countdown {
        /// When it starts.
        until: u32,
    },
    /// The match.
    Running {
        /// When time runs out, if it does.
        until: Option<u32>,
    },
    /// Over: vehicles hold still while players read the result.
    Ended {
        /// Why.
        reason: EndReason,
        /// When the server closes.
        until: u32,
    },
    /// The instance can exit.
    Closed {
        /// Why.
        reason: EndReason,
    },
}

/// Why a match ended.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum EndReason {
    /// A side reached the winning score.
    Score,
    /// Time ran out.
    Time,
    /// Every player left.
    Abandoned,
    /// Too few players came.
    TooFewPlayers,
}

impl Phase {
    /// Whether players control their vehicles.
    pub fn playing(self) -> bool {
        matches!(self, Self::Running { .. })
    }

    /// Whether new players may join.
    pub fn open(self) -> bool {
        matches!(self, Self::Lobby { .. } | Self::Countdown { .. })
    }

    /// A name for logs and metrics.
    pub fn name(self) -> &'static str {
        match self {
            Self::Lobby { .. } => "lobby",
            Self::Countdown { .. } => "countdown",
            Self::Running { .. } => "running",
            Self::Ended { .. } => "ended",
            Self::Closed { .. } => "closed",
        }
    }
}

/// What the phases depend on, at the start of a tick.
#[derive(Copy, Clone, Debug, Default)]
pub struct Census {
    /// Player slots.
    pub slots: usize,
    /// Players connected.
    pub connected: usize,
    /// Slots taken, counting those kept for dropped players.
    pub occupied: usize,
    /// The rules say the match is decided.
    pub decided: bool,
}

/// The shortest time between a player's join and the start of a match with
/// known players, ticks. The client learns its slot and the start from the
/// server in that time, and catches up with it on hold inputs (FATE-57).
pub const JOIN_LEAD: u32 = TICK_HZ / 2;

/// The phase machine.
#[derive(Clone, Debug)]
pub struct Lifecycle {
    phase: Phase,
    min_players: usize,
    /// Players on their way, when that is known.
    expected: Option<usize>,
    countdown: u32,
    duration: Option<u32>,
    results: u32,
    /// See [`Lifecycle::playing`].
    playing: Option<(u32, Option<u32>)>,
}

/// Seconds as ticks.
pub fn ticks(s: f32) -> u32 {
    (s * TICK_HZ as f32).round() as u32
}

impl Lifecycle {
    /// A lobby opened at tick 0.
    pub fn new(def: &ActivityDef) -> Self {
        Self {
            phase: Phase::Lobby {
                until: ticks(def.join_wait_s),
            },
            min_players: def.min_players,
            expected: None,
            countdown: ticks(def.countdown_s),
            duration: def.duration_s.map(ticks),
            results: ticks(def.results_s),
            playing: None,
        }
    }

    /// The lobby is full at `players`, and that many are enough to start.
    /// The countdown is then no shorter than [`JOIN_LEAD`].
    pub fn expect_players(&mut self, players: usize) {
        self.expected = Some(players.max(1));
        self.min_players = self.min_players.min(players.max(1));
        self.countdown = self.countdown.max(JOIN_LEAD);
    }

    /// A new player joined at `tick`: a countdown about to end waits for
    /// them.
    pub fn joined(&mut self, tick: u32) {
        if let Phase::Countdown { until } = &mut self.phase {
            *until = (*until).max(tick + JOIN_LEAD);
            self.playing = Some((*until, None));
        }
    }

    /// The first tick players control their vehicles and the first they no
    /// longer do, as far as either is known.
    pub fn playing(&self) -> Option<(u32, Option<u32>)> {
        self.playing
    }

    /// Spend a lobby interval without advancing simulation time. A free
    /// run has no join deadline and can wait indefinitely for its first driver.
    pub(crate) fn wait_for_first_join(&mut self) -> bool {
        let Phase::Lobby { until } = &mut self.phase else {
            return false;
        };
        if *until == 0 {
            return self.min_players == 0;
        }
        *until -= 1;
        true
    }

    /// The phase now.
    pub fn phase(&self) -> Phase {
        self.phase
    }

    /// Moves to the phase `tick` runs in and returns each phase entered. A
    /// phase of no length is passed through at once.
    pub fn advance(&mut self, tick: u32, c: Census) -> Vec<Phase> {
        let mut entered = Vec::new();
        while let Some(next) = self.next(tick, c) {
            self.phase = next;
            self.playing = match (next, self.playing) {
                (Phase::Countdown { until }, _) => Some((until, None)),
                (Phase::Running { until }, _) => Some((tick, until)),
                // Perhaps sooner than the time limit.
                (Phase::Ended { .. }, Some((from, _))) => Some((from, Some(tick))),
                (_, known) => known,
            };
            entered.push(next);
        }
        entered
    }

    fn next(&self, tick: u32, c: Census) -> Option<Phase> {
        // A free run (no minimum) goes on with nobody in it.
        let abandoned = self.min_players > 0 && c.occupied == 0;
        match self.phase {
            Phase::Lobby { until } => {
                let full =
                    c.slots > 0 && c.connected >= self.expected.unwrap_or(c.slots).min(c.slots);
                if full || (tick >= until && c.connected >= self.min_players) {
                    Some(Phase::Countdown {
                        until: tick + self.countdown,
                    })
                } else {
                    (tick >= until).then_some(Phase::Closed {
                        reason: EndReason::TooFewPlayers,
                    })
                }
            }
            Phase::Countdown { .. } | Phase::Running { .. } if abandoned => Some(Phase::Closed {
                reason: EndReason::Abandoned,
            }),
            Phase::Countdown { until } => (tick >= until).then(|| Phase::Running {
                until: self.duration.map(|d| tick + d),
            }),
            Phase::Running { until } => {
                let reason = if c.decided {
                    EndReason::Score
                } else if until.is_some_and(|u| tick >= u) {
                    EndReason::Time
                } else {
                    return None;
                };
                Some(Phase::Ended {
                    reason,
                    until: tick + self.results,
                })
            }
            Phase::Ended { reason, until } => {
                (tick >= until || abandoned).then_some(Phase::Closed { reason })
            }
            Phase::Closed { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_match_never_starts_right_after_a_join() {
        let mut m = Lifecycle::new(&ActivityDef {
            min_players: 1,
            join_wait_s: 1.0,
            duration_s: Some(100.0),
            ..ActivityDef::free_run("test")
        });
        m.expect_players(2);
        assert_eq!(m.advance(60, with(1)), [Phase::Countdown { until: 90 }]);
        assert_eq!(m.playing(), Some((90, None)));
        m.joined(89);
        assert!(m.advance(90, with(2)).is_empty(), "it waits for them");
        assert_eq!(m.playing(), Some((119, None)));
        m.advance(119, with(2));
        assert_eq!(m.playing(), Some((119, Some(6119))));
        let won = Census {
            decided: true,
            ..with(2)
        };
        m.advance(200, won);
        assert_eq!(m.playing(), Some((119, Some(200))));
    }

    /// 60 s lobby, 10 s countdown, 100 s match, 5 s results, 2 to 4 players.
    fn machine() -> Lifecycle {
        Lifecycle::new(&ActivityDef {
            min_players: 2,
            join_wait_s: 60.0,
            countdown_s: 10.0,
            duration_s: Some(100.0),
            results_s: 5.0,
            ..ActivityDef::free_run("test")
        })
    }

    fn with(n: usize) -> Census {
        Census {
            slots: 4,
            connected: n,
            occupied: n,
            decided: false,
        }
    }

    /// A machine that started running at tick 600.
    fn running() -> Lifecycle {
        let mut m = machine();
        m.advance(0, with(4));
        m.advance(600, with(4));
        assert_eq!(m.phase(), Phase::Running { until: Some(6600) });
        m
    }

    #[test]
    fn lobby_to_countdown_when_every_slot_is_filled() {
        let mut m = machine();
        assert!(m.advance(0, with(3)).is_empty());
        assert_eq!(m.advance(90, with(4)), [Phase::Countdown { until: 690 }]);
        assert!(m.phase().open() && !m.phase().playing());
    }

    #[test]
    fn lobby_to_countdown_when_the_wait_ends_with_enough_players() {
        let mut m = machine();
        assert!(m.advance(3599, with(2)).is_empty());
        assert_eq!(m.advance(3600, with(2)), [Phase::Countdown { until: 4200 }]);
    }

    #[test]
    fn lobby_to_closed_when_too_few_come() {
        let mut m = machine();
        let reason = EndReason::TooFewPlayers;
        assert_eq!(m.advance(3600, with(1)), [Phase::Closed { reason }]);
    }

    #[test]
    fn countdown_to_running_on_time() {
        let mut m = machine();
        m.advance(0, with(4));
        assert!(m.advance(599, with(4)).is_empty());
        assert_eq!(
            m.advance(600, with(4)),
            [Phase::Running { until: Some(6600) }]
        );
        assert!(m.phase().playing() && !m.phase().open());
    }

    #[test]
    fn running_to_ended_by_score_or_time() {
        for (tick, decided, reason) in [
            (700, true, EndReason::Score),
            (6600, false, EndReason::Time),
        ] {
            let mut m = running();
            let c = Census { decided, ..with(4) };
            assert!(m.advance(tick - 1, with(4)).is_empty());
            let until = tick + 300;
            assert_eq!(m.advance(tick, c), [Phase::Ended { reason, until }]);
        }
    }

    #[test]
    fn running_to_closed_when_everyone_has_left() {
        let mut m = running();
        // Dropped but still in their grace: the match goes on.
        let dropped = Census {
            connected: 0,
            ..with(1)
        };
        assert!(m.advance(700, dropped).is_empty());
        let reason = EndReason::Abandoned;
        assert_eq!(m.advance(701, with(0)), [Phase::Closed { reason }]);
    }

    #[test]
    fn ended_to_closed_after_the_results() {
        let mut m = running();
        m.advance(6600, with(4));
        assert!(m.advance(6899, with(4)).is_empty());
        let reason = EndReason::Time;
        assert_eq!(m.advance(6900, with(4)), [Phase::Closed { reason }]);
        assert!(m.advance(9999, with(4)).is_empty(), "closed for good");
    }

    #[test]
    fn a_free_run_plays_from_the_first_tick() {
        let mut m = Lifecycle::new(&ActivityDef::free_run("test"));
        m.advance(0, with(0));
        assert_eq!(m.phase(), Phase::Running { until: None });
        assert!(m.advance(1_000_000, with(0)).is_empty());
    }
}
