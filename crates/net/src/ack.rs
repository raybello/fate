//! Sequence numbers and acks (spec 07b §1): every datagram carries its own
//! `seq` and acks the peer's latest `seq` plus the 32 before it in
//! `ack_bits`, so one datagram that gets through acks up to 33.
//!
//! Sequence numbers are `u16` and wrap; [`seq_newer`] compares them across
//! the wrap.

/// True when `a` is newer than `b`, across the `u16` wrap.
pub fn seq_newer(a: u16, b: u16) -> bool {
    a != b && a.wrapping_sub(b) < 0x8000
}

/// How many local seqs are remembered for ack bookkeeping.
const SENT_WINDOW: usize = 256;

/// One side's seq/ack state.
#[derive(Clone, Debug)]
pub struct AckTracker {
    next_seq: u16,
    /// Latest seq received from the peer, and the 32 before it.
    remote: Option<u16>,
    remote_bits: u32,
    /// Local seqs sent and not yet acked, by `seq % SENT_WINDOW`.
    pending: [Option<u16>; SENT_WINDOW],
}

impl Default for AckTracker {
    fn default() -> Self {
        Self {
            next_seq: 0,
            remote: None,
            remote_bits: 0,
            pending: [None; SENT_WINDOW],
        }
    }
}

impl AckTracker {
    /// The seq the next datagram gets, and records it as sent.
    pub fn next_seq(&mut self) -> u16 {
        let s = self.next_seq;
        self.next_seq = s.wrapping_add(1);
        self.pending[usize::from(s) % SENT_WINDOW] = Some(s);
        s
    }

    /// `(ack, ack_bits)` to put in the next header. `ack` is 0 with no bits
    /// set before anything arrives.
    pub fn ack_fields(&self) -> (u16, u32) {
        (self.remote.unwrap_or(0), self.remote_bits)
    }

    /// Records that the peer's datagram `seq` arrived (call only for ones
    /// that were accepted). Returns false for a duplicate or one older than
    /// the 32-wide window.
    pub fn on_receive(&mut self, seq: u16) -> bool {
        match self.remote {
            None => {
                self.remote = Some(seq);
                self.remote_bits = 0;
                true
            }
            Some(latest) if seq_newer(seq, latest) => {
                let shift = u32::from(seq.wrapping_sub(latest));
                self.remote_bits = if shift > 32 {
                    0
                } else {
                    // The old latest becomes bit `shift - 1`.
                    let moved = if shift == 32 {
                        0
                    } else {
                        self.remote_bits << shift
                    };
                    moved | (1u32 << (shift - 1))
                };
                self.remote = Some(seq);
                true
            }
            Some(latest) => {
                let back = u32::from(latest.wrapping_sub(seq));
                if back == 0 || back > 32 {
                    return false;
                }
                let bit = 1u32 << (back - 1);
                let fresh = self.remote_bits & bit == 0;
                self.remote_bits |= bit;
                fresh
            }
        }
    }

    /// Applies the acks in a header from the peer and calls `acked` once per
    /// local seq newly acknowledged.
    pub fn on_acks(&mut self, ack: u16, ack_bits: u32, mut acked: impl FnMut(u16)) {
        let mut take = |s: u16| {
            let slot = &mut self.pending[usize::from(s) % SENT_WINDOW];
            if *slot == Some(s) {
                *slot = None;
                acked(s);
            }
        };
        // An ack can only name a seq we sent.
        if !seq_newer(ack, self.next_seq.wrapping_sub(1)) {
            take(ack);
            for i in 0..32u16 {
                if ack_bits & (1 << i) != 0 {
                    take(ack.wrapping_sub(i + 1));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seq_comparison_wraps() {
        assert!(seq_newer(1, 0));
        assert!(seq_newer(0, 65_535));
        assert!(!seq_newer(65_535, 0));
        assert!(!seq_newer(5, 5));
    }

    #[test]
    fn acks_cover_the_last_33_and_report_each_seq_once() {
        let mut a = AckTracker::default();
        let mut b = AckTracker::default();
        let seqs: Vec<u16> = (0..40).map(|_| a.next_seq()).collect();
        // b receives every other one, out of order.
        for &s in seqs.iter().rev().step_by(2) {
            b.on_receive(s);
        }
        assert!(!b.on_receive(39), "duplicate");
        let (ack, bits) = b.ack_fields();
        assert_eq!(ack, 39);
        let mut got = Vec::new();
        a.on_acks(ack, bits, |s| got.push(s));
        got.sort();
        let want: Vec<u16> = (7..40).filter(|s| s % 2 == 1).collect();
        assert_eq!(got, want);
        let mut again = Vec::new();
        a.on_acks(ack, bits, |s| again.push(s));
        assert!(again.is_empty());
    }

    #[test]
    fn receive_window_survives_the_wrap() {
        let mut b = AckTracker::default();
        b.on_receive(65_534);
        b.on_receive(1);
        let (ack, bits) = b.ack_fields();
        assert_eq!(ack, 1);
        assert_eq!(bits, 1 << 2); // 65_534 is three behind 1
    }
}
