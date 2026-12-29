//! Who sits in which player slot, and slots kept for players who dropped.

use crate::link::ConnId;

/// Who a player is: the account their join token names (FATE-60 signs and
/// checks it).
#[derive(Copy, Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Token(pub u64);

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
}

/// The slots.
#[derive(Clone, Debug)]
pub struct Sessions {
    slots: Vec<Slot>,
    grace: u32,
}

impl Sessions {
    /// `players` empty slots, each kept `grace` ticks for a player who drops.
    pub fn new(players: usize, grace: u32) -> Self {
        Self {
            slots: vec![Slot::Empty; players],
            grace,
        }
    }

    /// The slots, by player index.
    pub fn slots(&self) -> &[Slot] {
        &self.slots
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

    /// Seats `token` on `conn` at `tick`. A player who has a slot gets it
    /// back at any time; the second value is the connection they left open,
    /// if any. New players get the lowest empty slot while `open`.
    pub fn join(
        &mut self,
        conn: ConnId,
        token: Token,
        tick: u32,
        open: bool,
    ) -> Result<(Joined, Option<ConnId>), Refusal> {
        let theirs = self.slots.iter().position(
            |s| matches!(s, Slot::Connected { token: t, .. } | Slot::Held { token: t, .. } if *t == token),
        );
        let (slot, rejoined) = match theirs {
            Some(i) => (i, true),
            None if !open => return Err(Refusal::Started),
            None => {
                let empty = self.slots.iter().position(|s| *s == Slot::Empty);
                (empty.ok_or(Refusal::Full)?, false)
            }
        };
        let replaced = match self.slots[slot] {
            Slot::Connected { conn: old, .. } if old != conn => Some(old),
            _ => None,
        };
        self.slots[slot] = Slot::Connected { token, conn };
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

    const A: Token = Token(10);
    const B: Token = Token(20);
    const C: Token = Token(30);

    fn slot(r: Result<(Joined, Option<ConnId>), Refusal>) -> usize {
        r.expect("joins").0.slot
    }

    #[test]
    fn a_dropped_player_gets_their_slot_back_within_the_grace() {
        let mut s = Sessions::new(2, 100);
        assert_eq!(slot(s.join(ConnId(1), A, 0, true)), 0);
        assert_eq!(slot(s.join(ConnId(2), B, 0, true)), 1);
        assert_eq!(s.lost(ConnId(1), 50), Some(0));
        assert_eq!((s.connected(), s.occupied()), (1, 2));
        assert!(s.expire(149).is_empty());
        let (j, replaced) = s.join(ConnId(3), A, 149, false).expect("in time");
        assert_eq!((j.slot, j.rejoined, replaced), (0, true, None));
        assert!(s.expire(1000).is_empty(), "a connected slot never expires");
    }

    #[test]
    fn a_slot_is_given_up_when_the_grace_ends() {
        let mut s = Sessions::new(1, 100);
        s.join(ConnId(1), A, 0, true).expect("joins");
        s.lost(ConnId(1), 50);
        assert_eq!(s.expire(150), [0]);
        assert_eq!(s.join(ConnId(2), A, 150, false), Err(Refusal::Started));
        assert_eq!(s.occupied(), 0);
    }

    #[test]
    fn a_kept_slot_is_not_given_to_somebody_else() {
        let mut s = Sessions::new(1, 100);
        s.join(ConnId(1), A, 0, true).expect("joins");
        s.lost(ConnId(1), 0);
        assert_eq!(s.join(ConnId(2), B, 1, true), Err(Refusal::Full));
    }

    #[test]
    fn a_second_connection_takes_over_the_first() {
        let mut s = Sessions::new(2, 100);
        s.join(ConnId(1), A, 0, true).expect("joins");
        let (j, replaced) = s.join(ConnId(2), A, 5, false).expect("takes over");
        assert_eq!((j.slot, replaced), (0, Some(ConnId(1))));
        assert_eq!(s.lost(ConnId(1), 6), None, "the old one owns nothing");
        assert_eq!(s.connected(), 1);
    }

    #[test]
    fn strangers_cannot_join_a_running_match() {
        let mut s = Sessions::new(2, 100);
        s.join(ConnId(1), A, 0, true).expect("joins");
        assert_eq!(s.join(ConnId(2), C, 9, false), Err(Refusal::Started));
    }
}
