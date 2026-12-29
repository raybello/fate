//! Framing (spec 07b §2), with no I/O:
//!
//! - **Control stream** (WebTransport): each reliable event is a `u16`
//!   little-endian length, then that many bytes of
//!   [`fate_net::events::encode_event`].
//! - **WebSocket fallback**: each binary message starts with a channel byte,
//!   0 for a datagram (the bytes of a fate-net datagram) or 1 for a
//!   reliable event (its event bytes, no length: a WebSocket message is
//!   already framed).

use fate_net::events::{Event, decode_event, encode_event};

/// Largest event body on the control stream.
pub const MAX_EVENT_BYTES: usize = u16::MAX as usize;

/// A framing error.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum FrameError {
    /// An event is bigger than a `u16` length allows.
    #[error("event of {0} bytes is too large to frame")]
    TooLarge(usize),
    /// A frame did not decode.
    #[error("bad frame: {0}")]
    Bad(&'static str),
}

/// Appends one control-stream frame for `e` to `out`.
pub fn write_control(e: &Event, out: &mut Vec<u8>) -> Result<(), FrameError> {
    let body = encode_event(e);
    if body.len() > MAX_EVENT_BYTES {
        return Err(FrameError::TooLarge(body.len()));
    }
    out.extend_from_slice(&(body.len() as u16).to_le_bytes());
    out.extend_from_slice(&body);
    Ok(())
}

/// Reassembles control-stream frames from stream reads of any size.
#[derive(Debug, Default)]
pub struct ControlDecoder {
    buf: Vec<u8>,
}

impl ControlDecoder {
    /// Adds bytes read from the stream.
    pub fn push(&mut self, bytes: &[u8]) {
        self.buf.extend_from_slice(bytes);
    }

    /// The next complete event, if one has arrived. A frame that does not
    /// decode is an error, after which the stream should be closed.
    pub fn next_event(&mut self) -> Option<Result<Event, FrameError>> {
        if self.buf.len() < 2 {
            return None;
        }
        let n = usize::from(u16::from_le_bytes([self.buf[0], self.buf[1]]));
        if self.buf.len() < 2 + n {
            return None;
        }
        let e = decode_event(&self.buf[2..2 + n]).map_err(|_| FrameError::Bad("event"));
        self.buf.drain(..2 + n);
        Some(e)
    }

    /// Bytes waiting for the rest of their frame.
    pub fn pending(&self) -> usize {
        self.buf.len()
    }
}

/// The channel byte of a WebSocket message.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Channel {
    /// A datagram's bytes, unreliable on WebTransport.
    Datagram = 0,
    /// A reliable event.
    Reliable = 1,
}

/// A WebSocket message carrying a datagram.
pub fn ws_datagram(datagram: &[u8]) -> Vec<u8> {
    let mut v = Vec::with_capacity(1 + datagram.len());
    v.push(Channel::Datagram as u8);
    v.extend_from_slice(datagram);
    v
}

/// A WebSocket message carrying a reliable event.
pub fn ws_event(e: &Event) -> Vec<u8> {
    let body = encode_event(e);
    let mut v = Vec::with_capacity(1 + body.len());
    v.push(Channel::Reliable as u8);
    v.extend_from_slice(&body);
    v
}

/// What a WebSocket message carried.
#[derive(Clone, Debug, PartialEq)]
pub enum WsPayload<'a> {
    /// A datagram's bytes.
    Datagram(&'a [u8]),
    /// A reliable event.
    Event(Event),
}

/// Splits a WebSocket message by its channel byte.
pub fn ws_parse(msg: &[u8]) -> Result<WsPayload<'_>, FrameError> {
    match msg.split_first() {
        Some((0, rest)) => Ok(WsPayload::Datagram(rest)),
        Some((1, rest)) => decode_event(rest)
            .map(WsPayload::Event)
            .map_err(|_| FrameError::Bad("event")),
        Some(_) => Err(FrameError::Bad("channel byte")),
        None => Err(FrameError::Bad("empty message")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fate_net::NetId;

    #[test]
    fn control_frames_reassemble_from_any_split() {
        let events = [
            Event::Chat {
                player: 1,
                text: "hello".into(),
            },
            Event::Despawn { id: NetId(9) },
            Event::TerrainEdit {
                seq: 4,
                edit: vec![7; 300],
            },
        ];
        let mut bytes = Vec::new();
        for e in &events {
            write_control(e, &mut bytes).unwrap();
        }
        for chunk in [1, 2, 3, 7, 64, bytes.len()] {
            let mut d = ControlDecoder::default();
            let mut got = Vec::new();
            for c in bytes.chunks(chunk) {
                d.push(c);
                while let Some(e) = d.next_event() {
                    got.push(e.unwrap());
                }
            }
            assert_eq!(got, events);
            assert_eq!(d.pending(), 0);
        }
    }

    #[test]
    fn websocket_messages_carry_a_channel_byte() {
        let d = ws_datagram(&[1, 2, 3]);
        assert_eq!(d[0], 0);
        assert_eq!(ws_parse(&d).unwrap(), WsPayload::Datagram(&[1, 2, 3]));
        let e = Event::Wreck { vehicle: NetId(3) };
        assert_eq!(ws_parse(&ws_event(&e)).unwrap(), WsPayload::Event(e));
        assert!(ws_parse(&[]).is_err());
        assert!(ws_parse(&[9, 1]).is_err());
        assert!(ws_parse(&[1, 0xFF, 0xFF]).is_err());
    }

    #[test]
    fn garbage_never_panics_the_decoders() {
        let mut d = ControlDecoder::default();
        let mut x = 0x1234_5678u32;
        for _ in 0..20_000 {
            x ^= x << 13;
            x ^= x >> 17;
            x ^= x << 5;
            let b = x.to_le_bytes();
            d.push(&b[..(x % 5) as usize]);
            while let Some(r) = d.next_event() {
                let _ = r;
            }
            let _ = ws_parse(&b);
        }
    }
}
