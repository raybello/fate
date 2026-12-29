//! One player's inputs, waiting for their tick.

use std::collections::BTreeMap;

use fate_core::InputFrame;

/// Inputs further ahead than this are refused, so a client cannot fill the
/// server's memory. It matches the client's prediction ring (07b §4).
pub const MAX_AHEAD: u32 = 128;

/// Counters for one player's inputs.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct InputStats {
    /// Frames that arrived after their tick had run.
    pub late: u64,
    /// Frames refused for being too far ahead.
    pub too_far_ahead: u64,
    /// Ticks run on a repeated input because theirs had not arrived.
    pub repeated: u64,
}

/// Inputs by tick. Packets repeat recent frames, so most arrive several
/// times; the first copy of a tick wins, and a tick that has run cannot be
/// changed.
#[derive(Clone, Debug, Default)]
pub struct InputQueue {
    pending: BTreeMap<u32, InputFrame>,
    last: Option<InputFrame>,
    /// Counters.
    pub stats: InputStats,
}

impl InputQueue {
    /// Queues `frame` for `tick`; `next` is the next tick the server runs.
    pub fn push(&mut self, tick: u32, frame: InputFrame, next: u32) {
        if tick < next {
            self.stats.late += 1;
        } else if tick - next >= MAX_AHEAD {
            self.stats.too_far_ahead += 1;
        } else {
            self.pending.entry(tick).or_insert_with(|| clamp(frame));
        }
    }

    /// Forgets the queued inputs and the last one, and keeps the counters:
    /// somebody new is on the slot, or its player came back.
    pub fn clear(&mut self) {
        self.pending.clear();
        self.last = None;
    }

    /// The input for `tick`: the player's own, or their last one again if it
    /// has not arrived, or no input before their first.
    pub fn take(&mut self, tick: u32) -> InputFrame {
        match self.pending.remove(&tick) {
            Some(f) => self.last = Some(f),
            None if self.last.is_some() => self.stats.repeated += 1,
            None => {}
        }
        self.last.unwrap_or_default()
    }
}

/// Clamps a frame to its documented ranges. Axes run −127..=127, so −128
/// would drive slightly harder than any real client can.
fn clamp(mut f: InputFrame) -> InputFrame {
    f.throttle = f.throttle.max(-127);
    f.steer = f.steer.max(-127);
    f
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(throttle: i8) -> InputFrame {
        InputFrame {
            throttle,
            ..Default::default()
        }
    }

    #[test]
    fn a_missing_input_repeats_the_last_one() {
        let mut q = InputQueue::default();
        assert_eq!(q.take(0), InputFrame::default());
        assert_eq!(q.stats.repeated, 0, "nothing to repeat yet");
        q.push(1, frame(50), 1);
        assert_eq!(q.take(1), frame(50));
        assert_eq!(q.take(2), frame(50));
        assert_eq!(q.stats.repeated, 1);
        q.push(3, frame(9), 3);
        assert_eq!(q.take(3), frame(9));
    }

    #[test]
    fn repeats_and_late_frames_change_nothing() {
        let mut q = InputQueue::default();
        q.push(5, frame(10), 5);
        q.push(5, frame(99), 5);
        assert_eq!(q.take(5), frame(10), "the first copy wins");
        q.push(5, frame(99), 6);
        assert_eq!(q.stats.late, 1);
        assert_eq!(q.take(6), frame(10));
    }

    #[test]
    fn frames_out_of_order_run_on_their_own_ticks() {
        let mut q = InputQueue::default();
        q.push(2, frame(2), 0);
        q.push(0, frame(1), 0);
        assert_eq!(q.take(0), frame(1));
        assert_eq!(q.take(1), frame(1));
        assert_eq!(q.take(2), frame(2));
    }

    #[test]
    fn bad_input_is_clamped_or_refused() {
        let mut q = InputQueue::default();
        q.push(MAX_AHEAD, frame(1), 0);
        q.push(u32::MAX, frame(1), 0);
        assert_eq!(q.stats.too_far_ahead, 2);
        q.push(0, frame(-128), 0);
        assert_eq!(q.take(0), frame(-127));
    }
}
