//! Datagram messages (spec 07b §1): the 9-byte header, `C2S::Input`,
//! `C2S::Ping`, `S2C::TimeSync` and `S2C::OwnVehicleState`. Snapshots are in
//! [`crate::snapshot`], reliable events in [`crate::events`].

use fate_core::InputFrame;

use crate::DecodeError;
use crate::bits::{BitReader, BitWriter};
use crate::config::NetConfig;
use crate::entity::NetId;

/// Protocol version, sent in Join (2: `Input::view_tick`, `Event::MatchPhase`;
/// 3: `Event::WorldState`; 4: `Event::ActivityState`, appended, so every older
/// event keeps its bytes; 5: `Event::Loadout` and `Event::Notice`, appended
/// after it; 6: `Event::Spawn` says where the vehicle is, and the world in
/// `Event::WorldState` names its terrain colliders and soil clumps, and its
/// physics snapshot keeps the joints' pending island edits). Bump it
/// on any change to the layouts in this crate; the data in `data/net.ron` is
/// covered by the build hash.
pub const PROTOCOL_VERSION: u16 = 6;

/// A message that bit-packs itself, optionally as a delta against a
/// baseline of the same type (spec 07b §1, FATE-54).
pub trait NetMessage: Sized {
    /// Writes the message; `base` is what the receiver already holds.
    fn write(&self, w: &mut BitWriter, base: Option<&Self>, cfg: &NetConfig);
    /// Reads a message written against the same `base`.
    fn read(r: &mut BitReader, base: Option<&Self>, cfg: &NetConfig) -> Result<Self, DecodeError>;
}

/// What a datagram carries (the header's first byte).
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum DatagramKind {
    /// C2S: inputs.
    Input = 0,
    /// C2S: clock probe.
    Ping = 1,
    /// S2C: world snapshot (one part of one).
    Snapshot = 2,
    /// S2C: your own vehicle's full state.
    OwnVehicleState = 3,
    /// S2C: clock sync.
    TimeSync = 4,
}

impl DatagramKind {
    fn from_u8(v: u8) -> Result<Self, DecodeError> {
        Ok(match v {
            0 => Self::Input,
            1 => Self::Ping,
            2 => Self::Snapshot,
            3 => Self::OwnVehicleState,
            4 => Self::TimeSync,
            _ => return Err(DecodeError::Invalid("datagram kind")),
        })
    }
}

/// The 9-byte datagram header, little-endian.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct DatagramHeader {
    /// What follows.
    pub kind: DatagramKind,
    /// This datagram's sequence number (wraps).
    pub seq: u16,
    /// The latest seq received from the peer.
    pub ack: u16,
    /// Bit `i`: seq `ack − 1 − i` was received too.
    pub ack_bits: u32,
}

impl DatagramHeader {
    /// Header size, bytes.
    pub const BYTES: usize = 9;

    /// Writes the header into the first 9 bytes of `out`.
    pub fn write(&self, out: &mut [u8]) {
        out[0] = self.kind as u8;
        out[1..3].copy_from_slice(&self.seq.to_le_bytes());
        out[3..5].copy_from_slice(&self.ack.to_le_bytes());
        out[5..9].copy_from_slice(&self.ack_bits.to_le_bytes());
    }

    /// Reads a header; the payload starts at byte 9.
    pub fn read(b: &[u8]) -> Result<Self, DecodeError> {
        if b.len() < Self::BYTES {
            return Err(DecodeError::Eof);
        }
        Ok(Self {
            kind: DatagramKind::from_u8(b[0])?,
            seq: u16::from_le_bytes([b[1], b[2]]),
            ack: u16::from_le_bytes([b[3], b[4]]),
            ack_bits: u32::from_le_bytes([b[5], b[6], b[7], b[8]]),
        })
    }
}

/// Writes one InputFrame, each field after a changed bit against `b`.
/// The frame is lossless: the server must simulate exactly what the client
/// predicted.
pub fn write_input_frame(w: &mut BitWriter, f: &InputFrame, b: &InputFrame) {
    let field = |changed: bool, w: &mut BitWriter, v: u32, n: u32| {
        w.write_bool(changed);
        if changed {
            w.write_bits(v, n);
        }
    };
    field(f.throttle != b.throttle, w, f.throttle as u8 as u32, 8);
    field(f.brake != b.brake, w, u32::from(f.brake), 8);
    field(f.steer != b.steer, w, f.steer as u8 as u32, 8);
    w.write_bool(f.buttons != b.buttons);
    if f.buttons != b.buttons {
        // Few buttons are held: the bit length, then the bits.
        let len = 32 - f.buttons.leading_zeros();
        w.write_bits(len, 6);
        w.write_bits(f.buttons, len);
    }
    field(f.aim_yaw != b.aim_yaw, w, f.aim_yaw as u16 as u32, 16);
    field(f.aim_pitch != b.aim_pitch, w, f.aim_pitch as u16 as u32, 16);
    field(f.aim_range != b.aim_range, w, u32::from(f.aim_range), 16);
}

/// Reads a frame written by [`write_input_frame`].
pub fn read_input_frame(r: &mut BitReader, b: &InputFrame) -> Result<InputFrame, DecodeError> {
    let mut f = *b;
    if r.read_bool()? {
        f.throttle = r.read_bits(8)? as u8 as i8;
    }
    if r.read_bool()? {
        f.brake = r.read_bits(8)? as u8;
    }
    if r.read_bool()? {
        f.steer = r.read_bits(8)? as u8 as i8;
    }
    if r.read_bool()? {
        let len = r.read_bits(6)?;
        if len > 32 {
            return Err(DecodeError::Invalid("button length"));
        }
        f.buttons = r.read_bits(len)?;
    }
    if r.read_bool()? {
        f.aim_yaw = r.read_bits(16)? as u16 as i16;
    }
    if r.read_bool()? {
        f.aim_pitch = r.read_bits(16)? as u16 as i16;
    }
    if r.read_bool()? {
        f.aim_range = r.read_bits(16)? as u16;
    }
    Ok(f)
}

/// C2S: the client's inputs for `first_tick` onwards, oldest first. Every
/// packet repeats the last `input_redundancy` frames, so a lost packet costs
/// nothing.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Input {
    /// The tick of `frames[0]`.
    pub first_tick: u32,
    /// Up to 8 consecutive frames.
    pub frames: Vec<InputFrame>,
    /// The server tick the client was drawing when it sent the newest
    /// frame, its interpolation delay included: where the server judges
    /// this player's shots (lag compensation, FATE-59).
    pub view_tick: Option<u32>,
}

impl NetMessage for Input {
    fn write(&self, w: &mut BitWriter, _base: Option<&Self>, _cfg: &NetConfig) {
        w.write_bits(self.first_tick, 32);
        let n = self.frames.len().clamp(1, 8);
        w.write_bits(n as u32 - 1, 3);
        let mut prev = InputFrame::default();
        for f in self.frames.iter().take(n) {
            write_input_frame(w, f, &prev);
            prev = *f;
        }
        if self.frames.is_empty() {
            write_input_frame(w, &prev, &prev);
        }
        w.write_bool(self.view_tick.is_some());
        if let Some(v) = self.view_tick {
            w.write_bits(v, 32);
        }
    }

    fn read(
        r: &mut BitReader,
        _base: Option<&Self>,
        _cfg: &NetConfig,
    ) -> Result<Self, DecodeError> {
        let first_tick = r.read_bits(32)?;
        let n = r.read_bits(3)? + 1;
        let mut frames = Vec::with_capacity(n as usize);
        let mut prev = InputFrame::default();
        for _ in 0..n {
            prev = read_input_frame(r, &prev)?;
            frames.push(prev);
        }
        let view_tick = if r.read_bool()? {
            Some(r.read_bits(32)?)
        } else {
            None
        };
        Ok(Self {
            first_tick,
            frames,
            view_tick,
        })
    }
}

/// C2S: a clock probe.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct Ping {
    /// The client's clock, µs (wraps).
    pub client_time_us: u32,
}

impl NetMessage for Ping {
    fn write(&self, w: &mut BitWriter, _: Option<&Self>, _: &NetConfig) {
        w.write_bits(self.client_time_us, 32);
    }
    fn read(r: &mut BitReader, _: Option<&Self>, _: &NetConfig) -> Result<Self, DecodeError> {
        Ok(Self {
            client_time_us: r.read_bits(32)?,
        })
    }
}

/// S2C: the server clock, answering a [`Ping`].
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeSync {
    /// The server's current tick.
    pub server_tick: u32,
    /// The server's clock, µs.
    pub server_time_us: u64,
    /// The `client_time_us` of the ping this answers, for the RTT.
    pub echo_client_time_us: u32,
}

impl NetMessage for TimeSync {
    fn write(&self, w: &mut BitWriter, _: Option<&Self>, _: &NetConfig) {
        w.write_bits(self.server_tick, 32);
        w.write_u64(self.server_time_us);
        w.write_bits(self.echo_client_time_us, 32);
    }
    fn read(r: &mut BitReader, _: Option<&Self>, _: &NetConfig) -> Result<Self, DecodeError> {
        Ok(Self {
            server_tick: r.read_bits(32)?,
            server_time_us: r.read_u64()?,
            echo_client_time_us: r.read_bits(32)?,
        })
    }
}

/// One rigid body's exact state, relative to the message's reference chunk.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct BodyState {
    /// Position from the reference chunk's corner, m.
    pub local: [f32; 3],
    /// Orientation (x, y, z, w).
    pub rot: [f32; 4],
    /// Linear velocity, m/s.
    pub lin_vel: [f32; 3],
    /// Angular velocity, rad/s.
    pub ang_vel: [f32; 3],
}

/// S2C, 15 Hz, to its driver only: the full state of your own vehicle, so
/// prediction (FATE-57) can reset to it exactly. Sent as raw f32 bits, not
/// quantised: a reset to a rounded state would cause the next correction.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct OwnVehicleState {
    /// The tick the state is for.
    pub tick: u32,
    /// The vehicle.
    pub id: NetId,
    /// The chunk every body's `local` is relative to.
    pub chunk: [i16; 3],
    /// Every part body, assembly order (at most 63).
    pub bodies: Vec<BodyState>,
    /// Drivetrain and tyre state words, as the sim lays them out (at most 255).
    pub aux: Vec<u32>,
}

impl NetMessage for OwnVehicleState {
    fn write(&self, w: &mut BitWriter, _: Option<&Self>, _: &NetConfig) {
        w.write_bits(self.tick, 32);
        w.write_bits(self.id.0, 32);
        for c in self.chunk {
            w.write_signed(i32::from(c), 16);
        }
        let n = self.bodies.len().min(63);
        w.write_bits(n as u32, 6);
        for b in &self.bodies[..n] {
            for v in b
                .local
                .iter()
                .chain(&b.rot)
                .chain(&b.lin_vel)
                .chain(&b.ang_vel)
            {
                w.write_bits(v.to_bits(), 32);
            }
        }
        let n = self.aux.len().min(255);
        w.write_bits(n as u32, 8);
        for &v in &self.aux[..n] {
            w.write_bits(v, 32);
        }
    }

    fn read(r: &mut BitReader, _: Option<&Self>, _: &NetConfig) -> Result<Self, DecodeError> {
        let tick = r.read_bits(32)?;
        let id = NetId(r.read_bits(32)?);
        let mut chunk = [0i16; 3];
        for c in &mut chunk {
            *c = r.read_signed(16)? as i16;
        }
        let n = r.read_bits(6)? as usize;
        if r.bits_left() < n * 13 * 32 {
            return Err(DecodeError::Eof);
        }
        let mut bodies = Vec::with_capacity(n);
        let mut f = || -> Result<f32, DecodeError> { Ok(f32::from_bits(r.read_bits(32)?)) };
        for _ in 0..n {
            bodies.push(BodyState {
                local: [f()?, f()?, f()?],
                rot: [f()?, f()?, f()?, f()?],
                lin_vel: [f()?, f()?, f()?],
                ang_vel: [f()?, f()?, f()?],
            });
        }
        let n = r.read_bits(8)? as usize;
        if r.bits_left() < n * 32 {
            return Err(DecodeError::Eof);
        }
        let mut aux = Vec::with_capacity(n);
        for _ in 0..n {
            aux.push(r.read_bits(32)?);
        }
        Ok(Self {
            tick,
            id,
            chunk,
            bodies,
            aux,
        })
    }
}

/// Bytes of a message written alone (no header), for size checks.
pub fn message_bytes<M: NetMessage>(m: &M, base: Option<&M>, cfg: &NetConfig) -> usize {
    let mut buf = vec![0u8; 64 * 1024];
    let mut w = BitWriter::new(&mut buf);
    m.write(&mut w, base, cfg);
    w.bytes()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_is_nine_little_endian_bytes() {
        let h = DatagramHeader {
            kind: DatagramKind::Snapshot,
            seq: 0x0102,
            ack: 0x0304,
            ack_bits: 0x0506_0708,
        };
        let mut b = [0u8; 9];
        h.write(&mut b);
        assert_eq!(b, [2, 0x02, 0x01, 0x04, 0x03, 0x08, 0x07, 0x06, 0x05]);
        assert_eq!(DatagramHeader::read(&b).unwrap(), h);
        assert!(DatagramHeader::read(&b[..8]).is_err());
        b[0] = 99;
        assert!(DatagramHeader::read(&b).is_err());
    }

    #[test]
    fn a_driving_input_frame_is_about_seven_bytes() {
        let cfg = NetConfig::builtin();
        let mut frames = Vec::new();
        for t in 0..8i16 {
            frames.push(InputFrame {
                throttle: 127,
                steer: (t * 9) as i8,
                buttons: 0b101,
                aim_yaw: 1000 + t * 37,
                aim_pitch: -200 + t,
                aim_range: 2400,
                ..Default::default()
            });
        }
        let m = Input {
            view_tick: None,
            first_tick: 1234,
            frames,
        };
        let bytes = message_bytes(&m, None, &cfg);
        // 8 frames whose steer and aim change every tick.
        assert!(bytes <= 8 * 7, "{bytes} B for 8 frames");
    }
}
