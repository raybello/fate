//! Link statistics (spec 07b §2): RTT, loss and jitter, shown in the HUD,
//! which warns above 200 ms RTT.
//!
//! Loss and jitter come from the fate-net header of each datagram that
//! arrives: the seq gives the loss over the last 256 datagrams, and the
//! spacing of arrivals gives the jitter (RFC 3550's estimator). The RTT
//! comes from the transport (QUIC measures it) or from pings.

use fate_net::ack::seq_newer;
use fate_net::messages::DatagramHeader;

/// Which transport a link runs on.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub enum TransportKind {
    /// WebTransport over QUIC.
    #[default]
    WebTransport,
    /// The WebSocket fallback.
    WebSocket,
    /// An in-process simulated link.
    Sim,
}

/// The RTT above which the HUD warns, ms.
pub const RTT_WARN_MS: f32 = 200.0;

/// One link's numbers.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct LinkStats {
    /// Which transport.
    pub kind: TransportKind,
    /// Smoothed round-trip time, ms.
    pub rtt_ms: f32,
    /// Share of the peer's recent datagrams that never arrived, 0 to 1.
    pub loss: f32,
    /// Inter-arrival jitter, ms.
    pub jitter_ms: f32,
    /// Datagrams sent.
    pub datagrams_out: u64,
    /// Datagrams received.
    pub datagrams_in: u64,
    /// Datagrams that could not be sent (too large, or the link closed).
    pub datagrams_dropped: u64,
    /// Payload bytes sent (datagrams and events).
    pub bytes_out: u64,
    /// Payload bytes received.
    pub bytes_in: u64,
    /// Reliable events sent.
    pub events_out: u64,
    /// Reliable events received.
    pub events_in: u64,
    /// Bytes this end put on the wire (UDP payload, so QUIC headers, acks
    /// and keep-alives included); WebTransport only.
    pub wire_bytes_out: u64,
}

impl LinkStats {
    /// True when the HUD should warn about the connection.
    pub fn rtt_warning(&self) -> bool {
        self.rtt_ms > RTT_WARN_MS
    }
}

/// Window of seqs the loss is measured over.
const WINDOW: u16 = 256;

/// Updates [`LinkStats`] from arriving datagrams.
#[derive(Clone, Debug, Default)]
pub struct StatsTracker {
    /// The numbers so far.
    pub stats: LinkStats,
    newest: Option<u16>,
    /// Seqs from the first one seen to the newest.
    spanned: u32,
    /// Bit `i` of word `w`: seq `newest − (64w + i)` arrived.
    seen: [u64; 4],
    last_arrival_us: Option<u64>,
    last_gap_us: Option<f64>,
    jitter_us: f64,
}

impl StatsTracker {
    /// A tracker for a link of `kind`.
    pub fn new(kind: TransportKind) -> Self {
        Self {
            stats: LinkStats {
                kind,
                ..Default::default()
            },
            ..Default::default()
        }
    }

    fn mark(&mut self, back: u16) {
        let (w, b) = (usize::from(back / 64), back % 64);
        self.seen[w] |= 1 << b;
    }

    fn shift(&mut self, by: u16) {
        if by >= WINDOW {
            self.seen = [0; 4];
            return;
        }
        // Shift the 256-bit window towards older seqs by `by`.
        let words = usize::from(by / 64);
        let bits = u32::from(by % 64);
        let mut out = [0u64; 4];
        for i in (0..4).rev() {
            if i < words {
                continue;
            }
            let src = i - words;
            let mut v = self.seen[src] << bits;
            if bits > 0 && src > 0 {
                v |= self.seen[src - 1] >> (64 - bits);
            }
            out[i] = v;
        }
        self.seen = out;
    }

    /// Records a datagram that arrived at `now_us`.
    pub fn on_datagram(&mut self, bytes: &[u8], now_us: u64) {
        self.stats.datagrams_in += 1;
        self.stats.bytes_in += bytes.len() as u64;
        if let Some(prev) = self.last_arrival_us {
            let gap = now_us.saturating_sub(prev) as f64;
            if let Some(last) = self.last_gap_us {
                let d = (gap - last).abs();
                self.jitter_us += (d - self.jitter_us) / 16.0;
            }
            self.last_gap_us = Some(gap);
        }
        self.last_arrival_us = Some(now_us);
        self.stats.jitter_ms = (self.jitter_us / 1000.0) as f32;
        let Ok(h) = DatagramHeader::read(bytes) else {
            return;
        };
        match self.newest {
            None => {
                self.newest = Some(h.seq);
                self.spanned = 1;
                self.mark(0);
            }
            Some(n) if seq_newer(h.seq, n) => {
                let by = h.seq.wrapping_sub(n);
                self.spanned = self.spanned.saturating_add(u32::from(by));
                self.shift(by);
                self.newest = Some(h.seq);
                self.mark(0);
            }
            Some(n) => {
                let back = n.wrapping_sub(h.seq);
                if back < WINDOW {
                    self.mark(back);
                }
            }
        }
        // Only seqs that could have arrived count: the window, or fewer
        // early on. The newest 8 are left out, as they may be reordered.
        let span = self.spanned.min(u32::from(WINDOW));
        if span > 8 {
            let mut got = 0u32;
            for back in 8..span as u16 {
                let (w, b) = (usize::from(back / 64), back % 64);
                got += ((self.seen[w] >> b) & 1) as u32;
            }
            self.stats.loss = 1.0 - got as f32 / (span - 8) as f32;
        }
    }

    /// Records a datagram sent.
    pub fn on_send(&mut self, bytes: usize) {
        self.stats.datagrams_out += 1;
        self.stats.bytes_out += bytes as u64;
    }

    /// Sets the RTT, ms.
    pub fn set_rtt_ms(&mut self, rtt: f32) {
        self.stats.rtt_ms = rtt;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_net::messages::DatagramKind;

    fn datagram(seq: u16) -> Vec<u8> {
        let mut b = vec![0u8; 20];
        DatagramHeader {
            kind: DatagramKind::Snapshot,
            seq,
            ack: 0,
            ack_bits: 0,
        }
        .write(&mut b);
        b
    }

    #[test]
    fn loss_and_jitter_follow_the_seqs_and_arrivals() {
        let mut t = StatsTracker::new(TransportKind::Sim);
        // Every 10th datagram lost, arrivals 33 ms apart ± 4 ms.
        for s in 0..1_000u16 {
            if s % 10 == 3 {
                continue;
            }
            let jit = if s % 2 == 0 { 4_000 } else { 0 };
            t.on_datagram(&datagram(s), u64::from(s) * 33_333 + jit);
        }
        assert!((t.stats.loss - 0.1).abs() < 0.01, "loss {}", t.stats.loss);
        // ±4 ms offsets make every gap differ by 8 ms; the lost ones add more.
        assert!(
            t.stats.jitter_ms > 4.0 && t.stats.jitter_ms < 16.0,
            "jitter {}",
            t.stats.jitter_ms
        );
        assert_eq!(t.stats.datagrams_in, 900);
    }

    #[test]
    fn a_clean_link_across_the_wrap_has_no_loss() {
        let mut t = StatsTracker::new(TransportKind::Sim);
        for i in 0..600u32 {
            let s = (65_000 + i) as u16;
            t.on_datagram(&datagram(s), u64::from(i) * 1000);
        }
        assert_eq!(t.stats.loss, 0.0);
        let mut w = LinkStats {
            rtt_ms: 250.0,
            ..Default::default()
        };
        assert!(w.rtt_warning());
        w.rtt_ms = 80.0;
        assert!(!w.rtt_warning());
    }
}
