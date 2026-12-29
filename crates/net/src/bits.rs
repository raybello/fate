//! The bit packer (spec 07b §1): [`BitWriter`] and [`BitReader`].
//!
//! Bits go least-significant first into little-endian bytes, so a stream is
//! the same on every platform and the wasm build. The writer fills a buffer
//! the caller owns and never allocates. Writing past the end sets an
//! overflow flag instead of panicking, and [`BitWriter::rewind`] takes back
//! everything after a mark, which is how the snapshot packer stops at the
//! datagram budget.

use crate::DecodeError;

/// Writes bits into a caller-owned byte buffer.
#[derive(Debug)]
pub struct BitWriter<'a> {
    buf: &'a mut [u8],
    /// Bits written so far.
    pos: usize,
    /// Capacity in bits.
    cap: usize,
    overflow: bool,
}

/// A position in a [`BitWriter`], for [`BitWriter::rewind`].
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct Mark(usize);

impl<'a> BitWriter<'a> {
    /// A writer over `buf`, which it clears first.
    pub fn new(buf: &'a mut [u8]) -> Self {
        buf.fill(0);
        let cap = buf.len() * 8;
        Self {
            buf,
            pos: 0,
            cap,
            overflow: false,
        }
    }

    /// Bits written.
    pub fn bits(&self) -> usize {
        self.pos
    }

    /// Bytes written, rounded up.
    pub fn bytes(&self) -> usize {
        self.pos.div_ceil(8)
    }

    /// Bits still free.
    pub fn bits_left(&self) -> usize {
        self.cap - self.pos
    }

    /// True once a write did not fit.
    pub fn overflowed(&self) -> bool {
        self.overflow
    }

    /// The current position.
    pub fn mark(&self) -> Mark {
        Mark(self.pos)
    }

    /// Takes back every bit written after `m` and clears the overflow flag.
    pub fn rewind(&mut self, m: Mark) {
        if m.0 >= self.pos {
            self.overflow = false;
            return;
        }
        let first = m.0 / 8;
        let keep = m.0 % 8;
        self.buf[first] &= ((1u16 << keep) - 1) as u8;
        let end = self.bytes().min(self.buf.len());
        self.buf[first + 1..end].fill(0);
        self.pos = m.0;
        self.overflow = false;
    }

    /// The bytes written so far.
    pub fn as_bytes(&self) -> &[u8] {
        &self.buf[..self.bytes()]
    }

    /// Writes the low `n` bits of `v` (`n` ≤ 32).
    #[inline]
    pub fn write_bits(&mut self, mut v: u32, mut n: u32) {
        debug_assert!(n <= 32);
        if n == 0 {
            return;
        }
        if self.pos + n as usize > self.cap {
            self.overflow = true;
            self.pos = self.cap;
            return;
        }
        if n < 32 {
            v &= (1u32 << n) - 1;
        }
        while n > 0 {
            let byte = self.pos / 8;
            let off = (self.pos % 8) as u32;
            let take = (8 - off).min(n);
            let mask = ((1u32 << take) - 1) as u8;
            self.buf[byte] |= ((v as u8) & mask) << off;
            v >>= take;
            self.pos += take as usize;
            n -= take;
        }
    }

    /// Writes one bit.
    #[inline]
    pub fn write_bool(&mut self, b: bool) {
        self.write_bits(u32::from(b), 1);
    }

    /// Writes a 64-bit value.
    pub fn write_u64(&mut self, v: u64) {
        self.write_bits(v as u32, 32);
        self.write_bits((v >> 32) as u32, 32);
    }

    /// Writes `v` as an `n`-bit two's complement number (`v` must fit).
    #[inline]
    pub fn write_signed(&mut self, v: i32, n: u32) {
        debug_assert!(
            n == 32 || (-(1i64 << (n - 1))..(1i64 << (n - 1))).contains(&i64::from(v)),
            "{v} does not fit in {n} signed bits"
        );
        self.write_bits(v as u32, n);
    }

    /// Writes `v` as an order-`k` exponential-Golomb code: small numbers
    /// take few bits (0 takes `k + 1`).
    pub fn write_golomb(&mut self, v: u32, k: u32) {
        let x = u64::from(v) + (1u64 << k);
        let len = 64 - x.leading_zeros(); // ≥ k + 1
        let zeros = len - 1 - k;
        self.write_bits(0, zeros.min(32));
        if zeros > 32 {
            self.write_bits(0, zeros - 32);
        }
        // `len` ≤ 33 bits, most-significant first: the leading 1, then the rest.
        if len > 32 {
            self.write_bits(1, 1);
            self.write_bits((x as u32).reverse_bits(), 32);
        } else {
            self.write_bits((x as u32).reverse_bits() >> (32 - len), len);
        }
    }

    /// The bytes written, or an error if a write overflowed.
    pub fn finish(&self) -> Result<usize, EncodeError> {
        if self.overflow {
            Err(EncodeError::Overflow)
        } else {
            Ok(self.bytes())
        }
    }
}

/// The cost in bits of [`BitWriter::write_golomb`] for `v`.
pub fn golomb_bits(v: u32, k: u32) -> u32 {
    let x = u64::from(v) + (1u64 << k);
    let len = 64 - x.leading_zeros();
    2 * len - 1 - k
}

/// Encoding failed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum EncodeError {
    /// The message did not fit in the buffer.
    #[error("message does not fit in the buffer")]
    Overflow,
}

/// Reads bits written by [`BitWriter`].
#[derive(Debug, Clone)]
pub struct BitReader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> BitReader<'a> {
    /// A reader over `buf`.
    pub fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    /// Bits read so far.
    pub fn bits(&self) -> usize {
        self.pos
    }

    /// Bits not yet read.
    pub fn bits_left(&self) -> usize {
        self.buf.len() * 8 - self.pos
    }

    /// Reads `n` bits (`n` ≤ 32).
    #[inline]
    pub fn read_bits(&mut self, mut n: u32) -> Result<u32, DecodeError> {
        debug_assert!(n <= 32);
        if self.pos + n as usize > self.buf.len() * 8 {
            return Err(DecodeError::Eof);
        }
        let mut v = 0u32;
        let mut shift = 0u32;
        while n > 0 {
            let byte = self.buf[self.pos / 8];
            let off = (self.pos % 8) as u32;
            let take = (8 - off).min(n);
            let bits = (u32::from(byte) >> off) & ((1u32 << take) - 1);
            v |= bits << shift;
            shift += take;
            self.pos += take as usize;
            n -= take;
        }
        Ok(v)
    }

    /// Reads one bit.
    #[inline]
    pub fn read_bool(&mut self) -> Result<bool, DecodeError> {
        Ok(self.read_bits(1)? == 1)
    }

    /// Reads a 64-bit value.
    pub fn read_u64(&mut self) -> Result<u64, DecodeError> {
        let lo = self.read_bits(32)?;
        let hi = self.read_bits(32)?;
        Ok(u64::from(lo) | (u64::from(hi) << 32))
    }

    /// Reads an `n`-bit two's complement number.
    #[inline]
    pub fn read_signed(&mut self, n: u32) -> Result<i32, DecodeError> {
        let v = self.read_bits(n)?;
        if n == 32 {
            return Ok(v as i32);
        }
        let shift = 32 - n;
        Ok(((v << shift) as i32) >> shift)
    }

    /// Reads an order-`k` exponential-Golomb code.
    pub fn read_golomb(&mut self, k: u32) -> Result<u32, DecodeError> {
        let mut zeros = 0u32;
        while !self.read_bool()? {
            zeros += 1;
            if zeros > 32 {
                return Err(DecodeError::Invalid("golomb code too long"));
            }
        }
        let len = zeros + k; // bits after the leading 1
        let rest = if len > 32 {
            return Err(DecodeError::Invalid("golomb code too long"));
        } else if len == 0 {
            0
        } else {
            // Written most-significant first.
            self.read_bits(len)?.reverse_bits() >> (32 - len)
        };
        let x = (1u64 << len) | u64::from(rest);
        let v = x - (1u64 << k);
        u32::try_from(v).map_err(|_| DecodeError::Invalid("golomb value out of range"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_round_trip_across_byte_boundaries() {
        let mut buf = [0u8; 64];
        let mut w = BitWriter::new(&mut buf);
        w.write_bits(5, 3);
        w.write_bits(0xABCD, 16);
        w.write_bool(true);
        w.write_signed(-3, 5);
        w.write_bits(u32::MAX, 32);
        w.write_u64(0x0123_4567_89AB_CDEF);
        for v in [0, 1, 2, 7, 100, 65_535, u32::MAX] {
            w.write_golomb(v, 2);
        }
        let n = w.finish().unwrap();
        let mut r = BitReader::new(&buf[..n]);
        assert_eq!(r.read_bits(3).unwrap(), 5);
        assert_eq!(r.read_bits(16).unwrap(), 0xABCD);
        assert!(r.read_bool().unwrap());
        assert_eq!(r.read_signed(5).unwrap(), -3);
        assert_eq!(r.read_bits(32).unwrap(), u32::MAX);
        assert_eq!(r.read_u64().unwrap(), 0x0123_4567_89AB_CDEF);
        for v in [0, 1, 2, 7, 100, 65_535, u32::MAX] {
            assert_eq!(r.read_golomb(2).unwrap(), v);
        }
    }

    #[test]
    fn golomb_cost_matches_the_writer() {
        for k in 0..5 {
            for v in [0, 1, 3, 17, 1000, u32::MAX] {
                let mut buf = [0u8; 16];
                let mut w = BitWriter::new(&mut buf);
                w.write_golomb(v, k);
                assert_eq!(w.bits() as u32, golomb_bits(v, k), "v {v} k {k}");
            }
        }
    }

    #[test]
    fn the_layout_is_lsb_first_little_endian() {
        let mut buf = [0u8; 4];
        let mut w = BitWriter::new(&mut buf);
        w.write_bits(1, 1);
        w.write_bits(0x1234, 16);
        assert_eq!(w.bytes(), 3);
        assert_eq!(buf, [0x69, 0x24, 0x00, 0x00]);
    }

    #[test]
    fn overflow_is_flagged_and_rewind_takes_it_back() {
        let mut buf = [0u8; 2];
        let mut w = BitWriter::new(&mut buf);
        w.write_bits(0x7F, 7);
        let m = w.mark();
        w.write_bits(0xFFFF, 16);
        assert!(w.overflowed());
        assert_eq!(w.finish(), Err(EncodeError::Overflow));
        w.rewind(m);
        assert!(!w.overflowed());
        w.write_bits(1, 1);
        assert_eq!(w.finish(), Ok(1));
        assert_eq!(buf, [0xFF, 0x00]);
    }

    #[test]
    fn reading_past_the_end_is_an_error() {
        let mut r = BitReader::new(&[0xFF]);
        assert_eq!(r.read_bits(8).unwrap(), 0xFF);
        assert_eq!(r.read_bits(1), Err(DecodeError::Eof));
        assert!(BitReader::new(&[0, 0, 0, 0, 0]).read_golomb(0).is_err());
    }
}
