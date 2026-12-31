//! Who sits in which player slot, and slots kept for players who dropped.

use std::collections::BTreeSet;
use std::sync::Arc;

use fate_meta::BroughtVehicle;

use crate::link::ConnId;

/// Who a player is: the account their join token names.
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Token(pub u64);

/// What a checked join token lets a connection do. [`crate::door::Door`] makes
/// one from the bytes a client presents.
#[derive(Clone, Debug, PartialEq)]
pub struct Pass {
    /// Who.
    pub token: Token,
    /// The vehicle they bring, by its id in the meta store.
    pub vehicle: Option<u64>,
    /// What that vehicle is and carries, as the store had it.
    pub brought: Option<Arc<BroughtVehicle>>,
    /// The team they were drafted into, if the activity has teams.
    pub team: Option<u8>,
    /// Good for a first join: the join token had not expired. A player who
    /// has a slot gets it back either way.
    pub fresh: bool,
}

impl Pass {
    /// A pass for a player in this process, who needs no join token.
    pub fn local(id: u64) -> Self {
        Self {
            token: Token(id),
            vehicle: None,
            brought: None,
            team: None,
            fresh: true,
        }
    }
}

/// A slot.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Slot {
    /// Nobody's.
    Empty,
    /// A connected player's.
    Connected {
        /// Who.
        token: Token,
        /// On which connection.
        conn: ConnId,
    },
    /// Kept for a player who dropped.
    Held {
        /// Who.
        token: Token,
        /// The first tick it is nobody's again.
        until: u32,
    },
}

/// A join that worked.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Joined {
    /// The player's slot.
    pub slot: usize,
    /// The next tick the server runs.
    pub tick: u32,
    /// It was their slot already.
    pub rejoined: bool,
}

/// Why a connection does not play.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// Every slot is taken.
    Full,
    /// The match is under way, and this player was not in it or came back
    /// too late.
    Started,
    /// The same player joined on another connection.
    Replaced,
    /// The join token has expired, or its player used it and stayed away
    /// longer than their slot was kept.
    Expired,
}

/// The slots.
#[derive(Clone, Debug)]
pub struct Sessions {
    slots: Vec<Slot>,
    teams: Vec<Option<u8>>,
    grace: u32,
    /// Everyone who has had a slot: a join token is good for one.
    seated: BTreeSet<Token>,
}

impl Sessions {
    /// An empty slot for each entry of `teams`, on that team, kept `grace`
    /// ticks for a player who drops.
    pub fn new(teams: Vec<Option<u8>>, grace: u32) -> Self {
        Self {
            slots: vec![Slot::Empty; teams.len()],
            teams,
            grace,
            seated: BTreeSet::new(),
        }
    }

    /// The slots, by player index.
    pub fn slots(&self) -> &[Slot] {
        &self.slots
    }

    /// A slot's team, if the activity has teams.
    pub fn team(&self, slot: usize) -> Option<u8> {
        self.teams.get(slot).copied().flatten()
    }

    /// Players connected.
    pub fn connected(&self) -> usize {
        self.slots
            .iter()
            .filter(|s| matches!(s, Slot::Connected { .. }))
            .count()
    }

    /// Slots that belong to somebody, connected or not.
    pub fn occupied(&self) -> usize {
        self.slots.iter().filter(|s| **s != Slot::Empty).count()
    }

    /// The slot of `conn`.
    pub fn slot_of(&self, conn: ConnId) -> Option<usize> {
        self.slots
            .iter()
            .position(|s| matches!(s, Slot::Connected { conn: c, .. } if *c == conn))
    }

    /// Seats `pass` on `conn` at `tick`. A player who has a slot gets it
    /// back at any time; the second value is the connection they left open,
    /// if any. New players get the lowest empty slot of their team while
    /// `open`.
    pub fn join(
        &mut self,
        conn: ConnId,
        pass: &Pass,
        tick: u32,
        open: bool,
    ) -> Result<(Joined, Option<ConnId>), Refusal> {
        let token = pass.token;
        let theirs = self.slots.iter().position(
            |s| matches!(s, Slot::Connected { token: t, .. } | Slot::Held { token: t, .. } if *t == token),
        );
        let (slot, rejoined) = match theirs {
            Some(i) => (i, true),
            None if !open => return Err(Refusal::Started),
            None if !pass.fresh || self.seated.contains(&token) => return Err(Refusal::Expired),
            None => {
                let fits = |i: usize| pass.team.is_none() || self.teams[i] == pass.team;
                let empty =
                    (0..self.slots.len()).find(|&i| self.slots[i] == Slot::Empty && fits(i));
                (empty.ok_or(Refusal::Full)?, false)
            }
        };
        let replaced = match self.slots[slot] {
            Slot::Connected { conn: old, .. } if old != conn => Some(old),
            _ => None,
        };
        self.slots[slot] = Slot::Connected { token, conn };
        self.seated.insert(token);
        let joined = Joined {
            slot,
            tick,
            rejoined,
        };
        Ok((joined, replaced))
    }

    /// `conn` is gone: its slot is kept until the grace runs out. Returns
    /// the slot.
    pub fn lost(&mut self, conn: ConnId, tick: u32) -> Option<usize> {
        let i = self.slot_of(conn)?;
        if let Slot::Connected { token, .. } = self.slots[i] {
            self.slots[i] = Slot::Held {
                token,
                until: tick.saturating_add(self.grace),
            };
        }
        Some(i)
    }

    /// Empties the slots whose grace is over at `tick` and returns them.
    pub fn expire(&mut self, tick: u32) -> Vec<usize> {
        let mut out = Vec::new();
        for (i, s) in self.slots.iter_mut().enumerate() {
            if matches!(s, Slot::Held { until, .. } if tick >= *until) {
                *s = Slot::Empty;
                out.push(i);
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: Pass = pass(10);
    const B: Pass = pass(20);
    const C: Pass = pass(30);

    const fn pass(id: u64) -> Pass {
        Pass {
            token: Token(id),
            vehicle: None,
            brought: None,
            team: None,
            fresh: true,
        }
    }

    fn sessions(players: usize) -> Sessions {
        Sessions::new(vec![None; players], 100)
    }

    fn slot(r: Result<(Joined, Option<ConnId>), Refusal>) -> usize {
        r.expect("joins").0.slot
    }

    #[test]
    fn a_dropped_player_gets_their_slot_back_within_the_grace() {
        let mut s = sessions(2);
        assert_eq!(slot(s.join(ConnId(1), &A, 0, true)), 0);
        assert_eq!(slot(s.join(ConnId(2), &B, 0, true)), 1);
        assert_eq!(s.lost(ConnId(1), 50), Some(0));
        assert_eq!((s.connected(), s.occupied()), (1, 2));
        assert!(s.expire(149).is_empty());
        let (j, replaced) = s.join(ConnId(3), &A, 149, false).expect("in time");
        assert_eq!((j.slot, j.rejoined, replaced), (0, true, None));
        assert!(s.expire(1000).is_empty(), "a connected slot never expires");
    }

    #[test]
    fn a_slot_is_given_up_when_the_grace_ends() {
        let mut s = sessions(1);
        s.join(ConnId(1), &A, 0, true).expect("joins");
        s.lost(ConnId(1), 50);
        assert_eq!(s.expire(150), [0]);
        assert_eq!(s.join(ConnId(2), &A, 150, false), Err(Refusal::Started));
        assert_eq!(s.occupied(), 0);
    }

    #[test]
    fn a_kept_slot_is_not_given_to_somebody_else() {
        let mut s = sessions(1);
        s.join(ConnId(1), &A, 0, true).expect("joins");
        s.lost(ConnId(1), 0);
        assert_eq!(s.join(ConnId(2), &B, 1, true), Err(Refusal::Full));
    }

    #[test]
    fn a_second_connection_takes_over_the_first() {
        let mut s = sessions(2);
        s.join(ConnId(1), &A, 0, true).expect("joins");
        let (j, replaced) = s.join(ConnId(2), &A, 5, false).expect("takes over");
        assert_eq!((j.slot, replaced), (0, Some(ConnId(1))));
        assert_eq!(s.lost(ConnId(1), 6), None, "the old one owns nothing");
        assert_eq!(s.connected(), 1);
    }

    #[test]
    fn a_token_is_good_for_one_slot_and_expires() {
        let mut s = sessions(2);
        let late = Pass { fresh: false, ..A };
        assert_eq!(s.join(ConnId(1), &late, 0, true), Err(Refusal::Expired));
        s.join(ConnId(1), &A, 0, true).expect("in time");
        s.lost(ConnId(1), 10);
        // Coming back within the grace needs no fresh token.
        let (j, _) = s.join(ConnId(2), &late, 50, true).expect("their slot");
        assert!(j.rejoined);
        s.lost(ConnId(2), 60);
        s.expire(160);
        assert_eq!(s.join(ConnId(3), &A, 161, true), Err(Refusal::Expired));
    }

    #[test]
    fn players_sit_with_their_team() {
        let mut s = Sessions::new(vec![Some(0), Some(0), Some(1), Some(1)], 100);
        let on = |id, team| Pass {
            team: Some(team),
            ..pass(id)
        };
        assert_eq!(slot(s.join(ConnId(1), &on(1, 1), 0, true)), 2);
        assert_eq!(slot(s.join(ConnId(2), &on(2, 0), 0, true)), 0);
        assert_eq!(slot(s.join(ConnId(3), &on(3, 1), 0, true)), 3);
        assert_eq!(s.join(ConnId(4), &on(4, 1), 0, true), Err(Refusal::Full));
    }

    #[test]
    fn strangers_cannot_join_a_running_match() {
        let mut s = sessions(2);
        s.join(ConnId(1), &A, 0, true).expect("joins");
        assert_eq!(s.join(ConnId(2), &C, 9, false), Err(Refusal::Started));
    }
}
