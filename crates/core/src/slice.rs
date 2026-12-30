//! Work cut into slices of a frame (FATE-65): the single-threaded web client
//! builds a scene behind its menu, a few milliseconds per frame.
//!
//! Sliced work does the same steps in the same order whatever the slice, so
//! a clock decides only *when* a step runs, never what it does: a scene
//! built in slices and one built whole ([`Slice::WHOLE`], every native build
//! and server) are the same world.

/// How long sliced work may go on for.
#[derive(Copy, Clone, Debug)]
pub struct Slice {
    /// A clock in ms and when to stop on it; `None` never stops.
    until: Option<(fn() -> f64, f64)>,
}

impl Slice {
    /// All of it, now.
    pub const WHOLE: Self = Self { until: None };

    /// Until `end_ms` on `clock`.
    pub fn until(clock: fn() -> f64, end_ms: f64) -> Self {
        Self {
            until: Some((clock, end_ms)),
        }
    }

    /// Whether this is [`Slice::WHOLE`]: the work can take its fastest path,
    /// such as the job pool.
    pub fn is_whole(&self) -> bool {
        self.until.is_none()
    }

    /// The time is up. Ask after a step, not before, so that every slice
    /// gets something done.
    pub fn over(&self) -> bool {
        self.until.is_some_and(|(clock, end)| clock() >= end)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slice_ends_on_its_clock() {
        assert!(Slice::WHOLE.is_whole() && !Slice::WHOLE.over());
        assert!(!Slice::until(|| 1.0, 2.0).over());
        assert!(Slice::until(|| 2.0, 2.0).over());
    }
}
