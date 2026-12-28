//! Profiling spans (FATE-131): named phases that the frame profiler times
//! (`fate-client-native --perf-capture`, and the web build's profile).
//!
//! [`span`] opens a tracing span only when fate-core is built with its
//! `perf` feature; otherwise it is a zero-sized guard and compiles away. So
//! shipping builds carry no spans: the web's tracing layer would turn every
//! span into a `performance.measure` entry that the page keeps forever.
//!
//! The spans are named `prof` with one field, `phase`; the profiler keys its
//! totals by the phase.

/// An open span; it closes when dropped.
#[must_use = "a span closes when it is dropped"]
pub struct Span {
    #[cfg(feature = "perf")]
    _span: tracing::span::EnteredSpan,
}

/// Opens the span `phase` (`"terrain residency"`) until the guard drops.
#[inline]
pub fn span(phase: &'static str) -> Span {
    #[cfg(feature = "perf")]
    {
        Span {
            _span: tracing::info_span!("prof", phase).entered(),
        }
    }
    #[cfg(not(feature = "perf"))]
    {
        let _ = phase;
        Span {}
    }
}
