//! The single-producer, single-consumer byte ring between the browser's
//! network worker and the game (FATE-55, spec 07b §2). The worker reads
//! WebTransport datagrams off the main thread and writes them here; the game
//! drains them each frame without a `postMessage` per datagram. Its twin in
//! JavaScript is `crates/transport/web/ring.js`: change both together.
//!
//! Layout of one ring in a SharedArrayBuffer:
//!
//! | Bytes | Field |
//! | --- | --- |
//! | 0–3 | head: bytes ever written (u32, wraps) |
//! | 4–7 | tail: bytes ever read (u32, wraps) |
//! | 8–11 | capacity of the data area, a power of two |
//! | 12–15 | records dropped because the ring was full |
//! | 16… | data |
//!
//! A record is a u32 little-endian word, `kind << 24 | length`, then the
//! payload, padded to 4 bytes. The writer publishes a record by storing the
//! new head (`Atomics.store`, which orders the payload before it), then
//! wakes the reader (`Atomics.notify` on the head).

/// Word index of the head.
pub const HEAD: u32 = 0;
/// Word index of the tail.
pub const TAIL: u32 = 1;
/// Word index of the capacity.
pub const CAPACITY: u32 = 2;
/// Word index of the dropped count.
pub const DROPPED: u32 = 3;
/// Bytes before the data area.
pub const HEADER_BYTES: u32 = 16;

/// Record kinds.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum RecordKind {
    /// A fate-net datagram.
    Datagram = 0,
    /// A reliable event's bincode bytes.
    Event = 1,
    /// Worker status, UTF-8 JSON (`{"connected":…}`, `{"closed":…}`,
    /// `{"rtt_ms":…}`).
    Status = 2,
}

impl RecordKind {
    fn from_u32(v: u32) -> Option<Self> {
        match v {
            0 => Some(Self::Datagram),
            1 => Some(Self::Event),
            2 => Some(Self::Status),
            _ => None,
        }
    }
}

/// Shared memory as a ring sees it: atomic words in the header and plain
/// bytes in the data area.
pub trait Shared {
    /// Atomically loads header word `i`.
    fn load(&self, i: u32) -> u32;
    /// Atomically stores header word `i`.
    fn store(&self, i: u32, v: u32);
    /// Wakes a waiter on header word `i`.
    fn notify(&self, i: u32);
    /// Copies data bytes from `off` (already reduced modulo the capacity,
    /// and not running past its end).
    fn read(&self, off: u32, out: &mut [u8]);
    /// Copies bytes into the data area at `off`, as for `read`.
    fn write(&self, off: u32, src: &[u8]);
}

fn padded(len: u32) -> u32 {
    4 + len.div_ceil(4) * 4
}

/// One end of a ring.
pub struct Ring<S: Shared> {
    mem: S,
    cap: u32,
}

impl<S: Shared> Ring<S> {
    /// Opens a ring whose header already holds its capacity.
    pub fn new(mem: S) -> Self {
        let cap = mem.load(CAPACITY);
        debug_assert!(cap.is_power_of_two());
        Self { mem, cap }
    }

    fn copy_in(&self, at: u32, src: &[u8]) {
        let off = at & (self.cap - 1);
        let first = (self.cap - off).min(src.len() as u32) as usize;
        self.mem.write(off, &src[..first]);
        if first < src.len() {
            self.mem.write(0, &src[first..]);
        }
    }

    fn copy_out(&self, at: u32, out: &mut [u8]) {
        let off = at & (self.cap - 1);
        let first = (self.cap - off).min(out.len() as u32) as usize;
        self.mem.read(off, &mut out[..first]);
        if first < out.len() {
            self.mem.read(0, &mut out[first..]);
        }
    }

    /// Writes a record. False (and counted as dropped) when it does not fit.
    pub fn push(&self, kind: RecordKind, payload: &[u8]) -> bool {
        let len = payload.len() as u32;
        let need = padded(len);
        let head = self.mem.load(HEAD);
        let tail = self.mem.load(TAIL);
        if len >= 1 << 24 || need > self.cap - head.wrapping_sub(tail) {
            self.mem
                .store(DROPPED, self.mem.load(DROPPED).wrapping_add(1));
            return false;
        }
        let word = ((kind as u32) << 24) | len;
        self.copy_in(head, &word.to_le_bytes());
        self.copy_in(head.wrapping_add(4), payload);
        self.mem.store(HEAD, head.wrapping_add(need));
        self.mem.notify(HEAD);
        true
    }

    /// Reads the next record into `out` (cleared first). `None` when empty.
    /// A corrupt record empties the ring.
    pub fn pop(&self, out: &mut Vec<u8>) -> Option<RecordKind> {
        let head = self.mem.load(HEAD);
        let tail = self.mem.load(TAIL);
        if head == tail {
            return None;
        }
        let mut w = [0u8; 4];
        self.copy_out(tail, &mut w);
        let word = u32::from_le_bytes(w);
        let len = word & 0x00FF_FFFF;
        let kind = RecordKind::from_u32(word >> 24);
        let need = padded(len);
        if kind.is_none() || need > head.wrapping_sub(tail) {
            self.mem.store(TAIL, head);
            return None;
        }
        out.clear();
        out.resize(len as usize, 0);
        self.copy_out(tail.wrapping_add(4), out);
        self.mem.store(TAIL, tail.wrapping_add(need));
        kind
    }

    /// Records dropped because the ring was full.
    pub fn dropped(&self) -> u32 {
        self.mem.load(DROPPED)
    }
}

/// Plain memory for tests and native use.
#[derive(Debug)]
pub struct LocalShared {
    words: [std::cell::Cell<u32>; 4],
    data: std::cell::RefCell<Vec<u8>>,
}

impl LocalShared {
    /// A ring's memory with `cap` data bytes (a power of two).
    pub fn new(cap: u32) -> Self {
        assert!(cap.is_power_of_two());
        let s = Self {
            words: Default::default(),
            data: std::cell::RefCell::new(vec![0; cap as usize]),
        };
        s.words[CAPACITY as usize].set(cap);
        s
    }
}

impl Shared for &LocalShared {
    fn load(&self, i: u32) -> u32 {
        self.words[i as usize].get()
    }
    fn store(&self, i: u32, v: u32) {
        self.words[i as usize].set(v);
    }
    fn notify(&self, _: u32) {}
    fn read(&self, off: u32, out: &mut [u8]) {
        let d = self.data.borrow();
        out.copy_from_slice(&d[off as usize..off as usize + out.len()]);
    }
    fn write(&self, off: u32, src: &[u8]) {
        self.data.borrow_mut()[off as usize..off as usize + src.len()].copy_from_slice(src);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn records_wrap_around_the_end_and_keep_their_order() {
        let mem = LocalShared::new(64);
        let w = Ring::new(&mem);
        let r = Ring::new(&mem);
        let mut out = Vec::new();
        for round in 0..200u32 {
            let a: Vec<u8> = (0..(round % 13) as u8).collect();
            let b = vec![round as u8; 9];
            assert!(w.push(RecordKind::Datagram, &a));
            assert!(w.push(RecordKind::Event, &b));
            assert_eq!(r.pop(&mut out), Some(RecordKind::Datagram));
            assert_eq!(out, a);
            assert_eq!(r.pop(&mut out), Some(RecordKind::Event));
            assert_eq!(out, b);
            assert_eq!(r.pop(&mut out), None);
        }
    }

    #[test]
    fn a_full_ring_drops_and_counts() {
        let mem = LocalShared::new(32);
        let w = Ring::new(&mem);
        assert!(w.push(RecordKind::Datagram, &[1; 12]));
        assert!(w.push(RecordKind::Datagram, &[2; 12]));
        assert!(!w.push(RecordKind::Datagram, &[3; 1]));
        assert_eq!(w.dropped(), 1);
        let mut out = Vec::new();
        assert_eq!(Ring::new(&mem).pop(&mut out), Some(RecordKind::Datagram));
        assert!(w.push(RecordKind::Status, b"{}"));
    }

    #[test]
    fn a_corrupt_record_empties_the_ring() {
        let mem = LocalShared::new(32);
        let w = Ring::new(&mem);
        w.push(RecordKind::Datagram, &[1, 2, 3]);
        (&mem).write(0, &[0xFF, 0xFF, 0xFF, 0x7F]);
        let mut out = Vec::new();
        assert_eq!(Ring::new(&mem).pop(&mut out), None);
        assert_eq!((&mem).load(TAIL), (&mem).load(HEAD));
    }
}
