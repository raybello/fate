//! `.fatereplay` format, versions 1 and 2 (spec 06a §6; full layout in
//! `docs/specs/replay-format.md`).
//!
//! The file is one zstd frame (level 9) wrapping:
//!
//! ```text
//! b"FATEREPL"                 8 bytes
//! u16 LE format version       = 1
//! u16 LE header length        bytes of the bincode header that follows
//! header (bincode, standard)  build_hash [u8; 20], seed u64, scenario String,
//!                             tick_rate u16, start_tick u32, player_count u8
//! u32 LE frame count
//! frames (bincode, standard)  per frame: tick delta (varint u32), then
//!                             player_count × InputFrame
//! ```
//!
//! Frames are sparse: one is written only when some player's input changes,
//! and inputs hold until the next frame. The writer always writes a frame at
//! the last tick, so the final frame's tick marks the end of the recording.
//!
//! Version 2 (FATE-29) appends terrain events after the frames:
//!
//! ```text
//! u32 LE event count
//! events (bincode, standard)  per event: tick delta (varint u32), then a
//!                             TerrainEvent (Edit or ColliderSwap)
//! ```
//!
//! A replay with no events is written as version 1, so existing recordings
//! and their bytes are unchanged; readers accept both.

use std::io::Read;

use bincode::config::{Configuration, standard};
use fate_core::InputFrame;
use fate_game::terrain::TerrainEvent;
use serde::{Deserialize, Serialize};

/// The crate's package name, used by tools and logs.
pub const CRATE_NAME: &str = env!("CARGO_PKG_NAME");

/// Package names of the internal crates this crate depends on, in
/// dependency order. Checked against the rules by `crates/tools/tests/dependency_rules.rs`.
pub const INTERNAL_DEPS: &[&str] = &[
    fate_core::CRATE_NAME,
    fate_world::CRATE_NAME,
    fate_game::CRATE_NAME,
];

/// File magic.
pub const MAGIC: &[u8; 8] = b"FATEREPL";
/// Newest format version: 3 adds `InputFrame::aim_range` (FATE-143);
/// 2 adds terrain events (FATE-29).
pub const VERSION: u16 = 3;
/// Version with terrain events and v1 input frames (no `aim_range`).
pub const VERSION_WITH_EVENTS: u16 = 2;
/// The version written when a replay has no terrain events and no `aim_range`.
pub const VERSION_NO_EVENTS: u16 = 1;
/// zstd level used when writing.
pub const ZSTD_LEVEL: i32 = 9;

/// Legacy v1/v2 wire layout of [`InputFrame`] (before `aim_range`).
#[derive(Copy, Clone, Debug, Default, Serialize, Deserialize)]
struct InputFrameV1 {
    throttle: i8,
    brake: u8,
    steer: i8,
    buttons: u32,
    aim_yaw: i16,
    aim_pitch: i16,
}

impl From<InputFrameV1> for InputFrame {
    fn from(v: InputFrameV1) -> Self {
        Self {
            throttle: v.throttle,
            brake: v.brake,
            steer: v.steer,
            buttons: v.buttons,
            aim_yaw: v.aim_yaw,
            aim_pitch: v.aim_pitch,
            aim_range: 0,
        }
    }
}

impl From<InputFrame> for InputFrameV1 {
    fn from(f: InputFrame) -> Self {
        Self {
            throttle: f.throttle,
            brake: f.brake,
            steer: f.steer,
            buttons: f.buttons,
            aim_yaw: f.aim_yaw,
            aim_pitch: f.aim_pitch,
        }
    }
}

fn cfg() -> Configuration {
    standard()
}

/// Errors reading or writing a replay.
#[derive(Debug, thiserror::Error)]
pub enum ReplayError {
    /// zstd or I/O failure.
    #[error("replay I/O: {0}")]
    Io(#[from] std::io::Error),
    /// The decompressed data does not start with `FATEREPL`.
    #[error("not a .fatereplay file (bad magic)")]
    BadMagic,
    /// The file was written by a different format version.
    #[error("unsupported replay format version {found} (this build reads versions 1 to {VERSION})")]
    Version {
        /// Version found in the file.
        found: u16,
    },
    /// The data ended early or a field did not decode.
    #[error("corrupt replay: {0}")]
    Corrupt(String),
}

/// Replay header.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Header {
    /// Git commit of the build that recorded it.
    pub build_hash: [u8; 20],
    /// World seed.
    pub seed: u64,
    /// Scenario id, for example `smoke.pickup1`.
    pub scenario: String,
    /// Ticks per second (60).
    pub tick_rate: u16,
    /// First tick of the recording.
    pub start_tick: u32,
    /// Players per frame.
    pub player_count: u8,
}

/// One frame: the tick it takes effect and every player's input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Frame {
    /// Absolute tick (relative to `start_tick`).
    pub tick: u32,
    /// One input per player.
    pub inputs: Vec<InputFrame>,
}

/// A decoded replay.
#[derive(Clone, Debug, PartialEq)]
pub struct Replay {
    /// Header.
    pub header: Header,
    /// Frames in ascending tick order.
    pub frames: Vec<Frame>,
    /// Terrain events with their ticks, in ascending tick order (version 2).
    pub events: Vec<(u32, TerrainEvent)>,
}

impl Replay {
    /// Ticks covered: the last frame's tick plus one, or 0 if empty.
    pub fn ticks(&self) -> u32 {
        self.frames.last().map_or(0, |f| f.tick + 1)
    }

    /// Inputs in effect at `tick`, for a player count from the header.
    /// Before the first frame every input is neutral.
    pub fn inputs_at(&self, tick: u32) -> Vec<InputFrame> {
        let idx = self.frames.partition_point(|f| f.tick <= tick);
        match idx {
            0 => vec![InputFrame::default(); usize::from(self.header.player_count)],
            i => self.frames[i - 1].inputs.clone(),
        }
    }

    /// Encodes and compresses.
    pub fn to_bytes(&self) -> Result<Vec<u8>, ReplayError> {
        let enc = |e: bincode::error::EncodeError| ReplayError::Corrupt(e.to_string());
        let header = bincode::serde::encode_to_vec(&self.header, cfg()).map_err(enc)?;
        let header_len = u16::try_from(header.len())
            .map_err(|_| ReplayError::Corrupt("header longer than 64 KiB".into()))?;
        let frame_count = u32::try_from(self.frames.len())
            .map_err(|_| ReplayError::Corrupt("too many frames".into()))?;

        let mut raw = Vec::with_capacity(64 + self.frames.len() * 8);
        raw.extend_from_slice(MAGIC);
        let has_aim_range = self
            .frames
            .iter()
            .any(|f| f.inputs.iter().any(|i| i.aim_range != 0));
        let version = if has_aim_range {
            VERSION
        } else if self.events.is_empty() {
            VERSION_NO_EVENTS
        } else {
            VERSION_WITH_EVENTS
        };
        raw.extend_from_slice(&version.to_le_bytes());
        raw.extend_from_slice(&header_len.to_le_bytes());
        raw.extend_from_slice(&header);
        raw.extend_from_slice(&frame_count.to_le_bytes());
        let mut prev = 0u32;
        for f in &self.frames {
            if f.tick < prev || f.inputs.len() != usize::from(self.header.player_count) {
                return Err(ReplayError::Corrupt(format!(
                    "bad frame at tick {}",
                    f.tick
                )));
            }
            raw.extend(bincode::encode_to_vec(f.tick - prev, cfg()).map_err(enc)?);
            for i in &f.inputs {
                if version >= 3 {
                    raw.extend(bincode::serde::encode_to_vec(i, cfg()).map_err(enc)?);
                } else {
                    let v1 = InputFrameV1::from(*i);
                    raw.extend(bincode::serde::encode_to_vec(v1, cfg()).map_err(enc)?);
                }
            }
            prev = f.tick;
        }
        if version >= 2 {
            let n = u32::try_from(self.events.len())
                .map_err(|_| ReplayError::Corrupt("too many events".into()))?;
            raw.extend_from_slice(&n.to_le_bytes());
            let mut prev = 0u32;
            for (tick, ev) in &self.events {
                if *tick < prev {
                    return Err(ReplayError::Corrupt(format!(
                        "event out of order at tick {tick}"
                    )));
                }
                raw.extend(bincode::encode_to_vec(tick - prev, cfg()).map_err(enc)?);
                raw.extend(bincode::serde::encode_to_vec(ev, cfg()).map_err(enc)?);
                prev = *tick;
            }
        }
        Ok(zstd::encode_all(raw.as_slice(), ZSTD_LEVEL)?)
    }

    /// Decompresses and decodes, checking magic and version.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, ReplayError> {
        let mut raw = Vec::new();
        zstd::Decoder::new(bytes)?.read_to_end(&mut raw)?;
        let short = || ReplayError::Corrupt("unexpected end of data".into());
        if raw.len() < 12 || &raw[..8] != MAGIC {
            return Err(ReplayError::BadMagic);
        }
        let version = u16::from_le_bytes([raw[8], raw[9]]);
        if !(1..=VERSION).contains(&version) {
            return Err(ReplayError::Version { found: version });
        }
        let header_len = usize::from(u16::from_le_bytes([raw[10], raw[11]]));
        let mut pos = 12;
        let header_bytes = raw.get(pos..pos + header_len).ok_or_else(short)?;
        let dec = |e: bincode::error::DecodeError| ReplayError::Corrupt(e.to_string());
        let (header, _): (Header, usize) =
            bincode::serde::decode_from_slice(header_bytes, cfg()).map_err(dec)?;
        pos += header_len;
        let count_bytes = raw.get(pos..pos + 4).ok_or_else(short)?;
        let count = u32::from_le_bytes([
            count_bytes[0],
            count_bytes[1],
            count_bytes[2],
            count_bytes[3],
        ]);
        pos += 4;

        let mut frames = Vec::with_capacity(count as usize);
        let mut tick = 0u32;
        for _ in 0..count {
            let (delta, n): (u32, usize) =
                bincode::decode_from_slice(raw.get(pos..).ok_or_else(short)?, cfg())
                    .map_err(dec)?;
            pos += n;
            tick = tick
                .checked_add(delta)
                .ok_or_else(|| ReplayError::Corrupt("tick overflow".into()))?;
            let mut inputs = Vec::with_capacity(usize::from(header.player_count));
            for _ in 0..header.player_count {
                let (i, n): (InputFrame, usize) = if version >= 3 {
                    bincode::serde::decode_from_slice(raw.get(pos..).ok_or_else(short)?, cfg())
                        .map_err(dec)?
                } else {
                    let (v1, n): (InputFrameV1, usize) =
                        bincode::serde::decode_from_slice(raw.get(pos..).ok_or_else(short)?, cfg())
                            .map_err(dec)?;
                    (InputFrame::from(v1), n)
                };
                pos += n;
                inputs.push(i);
            }
            frames.push(Frame { tick, inputs });
        }
        let mut events = Vec::new();
        if version >= 2 {
            let count_bytes = raw.get(pos..pos + 4).ok_or_else(short)?;
            let count = u32::from_le_bytes([
                count_bytes[0],
                count_bytes[1],
                count_bytes[2],
                count_bytes[3],
            ]);
            pos += 4;
            let mut tick = 0u32;
            for _ in 0..count {
                let (delta, n): (u32, usize) =
                    bincode::decode_from_slice(raw.get(pos..).ok_or_else(short)?, cfg())
                        .map_err(dec)?;
                pos += n;
                tick = tick
                    .checked_add(delta)
                    .ok_or_else(|| ReplayError::Corrupt("tick overflow".into()))?;
                let (ev, n): (TerrainEvent, usize) =
                    bincode::serde::decode_from_slice(raw.get(pos..).ok_or_else(short)?, cfg())
                        .map_err(dec)?;
                pos += n;
                events.push((tick, ev));
            }
        }
        if pos != raw.len() {
            return Err(ReplayError::Corrupt(format!(
                "{} trailing bytes",
                raw.len() - pos
            )));
        }
        Ok(Self {
            header,
            frames,
            events,
        })
    }

    /// The terrain events at `tick`.
    pub fn events_at(&self, tick: u32) -> Vec<TerrainEvent> {
        let lo = self.events.partition_point(|(t, _)| *t < tick);
        self.events[lo..]
            .iter()
            .take_while(|(t, _)| *t == tick)
            .map(|(_, e)| e.clone())
            .collect()
    }

    /// Every collider swap in the replay, in order.
    pub fn swaps(&self) -> Vec<fate_world::colliders::SwapRecord> {
        self.events
            .iter()
            .filter_map(|(_, e)| match e {
                TerrainEvent::ColliderSwap(r) => Some(*r),
                TerrainEvent::Edit(_) | TerrainEvent::ToolEdit(..) => None,
            })
            .collect()
    }
}

/// Builds a sparse replay tick by tick.
#[derive(Debug)]
pub struct Recorder {
    replay: Replay,
    last: Option<Vec<InputFrame>>,
    last_tick: Option<u32>,
}

impl Recorder {
    /// Starts a recording with this header.
    pub fn new(header: Header) -> Self {
        Self {
            replay: Replay {
                header,
                frames: Vec::new(),
                events: Vec::new(),
            },
            last: None,
            last_tick: None,
        }
    }

    /// Records the inputs used at `tick`. Ticks must be fed in order.
    pub fn record(&mut self, tick: u32, inputs: &[InputFrame]) {
        if self.last.as_deref() != Some(inputs) {
            self.replay.frames.push(Frame {
                tick,
                inputs: inputs.to_vec(),
            });
            self.last = Some(inputs.to_vec());
        }
        self.last_tick = Some(tick);
    }

    /// Records terrain events that happened on `tick`.
    pub fn record_events(&mut self, tick: u32, events: Vec<TerrainEvent>) {
        self.replay
            .events
            .extend(events.into_iter().map(|e| (tick, e)));
    }

    /// Finishes the recording, adding the end-marker frame at the last tick.
    pub fn finish(mut self) -> Replay {
        if let (Some(t), Some(last)) = (self.last_tick, self.last.clone())
            && self.replay.frames.last().map(|f| f.tick) != Some(t)
        {
            self.replay.frames.push(Frame {
                tick: t,
                inputs: last,
            });
        }
        self.replay
    }
}

/// One line of a `.hashes` file.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct HashLine {
    /// Completed ticks when the hash was taken.
    pub tick: u32,
    /// State hash.
    pub hash: u64,
}

/// A replay from a client's play-mode input log (FATE-38), for one player.
pub fn from_input_log(log: &fate_core::InputLog) -> Replay {
    let mut rec = Recorder::new(Header {
        build_hash: [0; 20],
        seed: log.seed,
        scenario: log.scenario.clone(),
        tick_rate: fate_core::TICK_HZ as u16,
        start_tick: 0,
        player_count: 1,
    });
    for t in 0..log.ticks {
        rec.record(t, &[log.frame_at(t)]);
    }
    rec.finish()
}

/// Formats hash lines as `tick hex64`, one per line.
pub fn format_hashes(lines: &[HashLine]) -> String {
    lines
        .iter()
        .map(|l| format!("{} {:016x}\n", l.tick, l.hash))
        .collect()
}

/// Parses a `.hashes` file. Blank lines and `#` comments are ignored.
pub fn parse_hashes(text: &str) -> Result<Vec<HashLine>, String> {
    text.lines()
        .enumerate()
        .filter(|(_, l)| !l.trim().is_empty() && !l.trim_start().starts_with('#'))
        .map(|(n, l)| {
            let mut it = l.split_whitespace();
            let tick = it.next().and_then(|t| t.parse().ok());
            let hash = it.next().and_then(|h| u64::from_str_radix(h, 16).ok());
            match (tick, hash, it.next()) {
                (Some(tick), Some(hash), None) => Ok(HashLine { tick, hash }),
                _ => Err(format!("line {}: expected `tick hex64`, got {l:?}", n + 1)),
            }
        })
        .collect()
}

/// The first line where `actual` differs from `expected`, as
/// `(tick, expected, actual)`; `None` means they match. A missing line on
/// either side counts as a difference.
pub fn first_divergence(
    expected: &[HashLine],
    actual: &[HashLine],
) -> Option<(u32, Option<u64>, Option<u64>)> {
    let n = expected.len().max(actual.len());
    (0..n).find_map(|i| {
        let (e, a) = (expected.get(i), actual.get(i));
        if e == a {
            return None;
        }
        let tick = e.or(a).map_or(0, |l| l.tick);
        Some((tick, e.map(|l| l.hash), a.map(|l| l.hash)))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header() -> Header {
        Header {
            build_hash: [7; 20],
            seed: 42,
            scenario: "smoke.pickup1".into(),
            tick_rate: 60,
            start_tick: 0,
            player_count: 2,
        }
    }

    fn frame(throttle: i8, steer: i8) -> Vec<InputFrame> {
        vec![
            InputFrame {
                throttle,
                steer,
                ..Default::default()
            },
            InputFrame {
                brake: 200,
                aim_yaw: -1234,
                ..Default::default()
            },
        ]
    }

    #[test]
    fn round_trip() {
        let mut r = Recorder::new(header());
        for t in 0..600 {
            let throttle = if t < 300 { 100 } else { -20 };
            r.record(t, &frame(throttle, (t / 120) as i8));
        }
        let replay = r.finish();
        assert_eq!(replay.ticks(), 600);
        assert!(
            replay.frames.len() < 12,
            "sparse: {} frames",
            replay.frames.len()
        );
        let bytes = replay.to_bytes().unwrap();
        let back = Replay::from_bytes(&bytes).unwrap();
        assert_eq!(back, replay);
        assert_eq!(back.inputs_at(299)[0].throttle, 100);
        assert_eq!(back.inputs_at(300)[0].throttle, -20);
        assert_eq!(back.inputs_at(599)[1].aim_yaw, -1234);
    }

    #[test]
    fn version_mismatch_is_an_error() {
        let replay = Replay {
            header: header(),
            frames: vec![],
            events: vec![],
        };
        let mut raw = Vec::new();
        zstd::Decoder::new(replay.to_bytes().unwrap().as_slice())
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        let bad = VERSION + 1;
        raw[8..10].copy_from_slice(&bad.to_le_bytes());
        let bytes = zstd::encode_all(raw.as_slice(), 1).unwrap();
        match Replay::from_bytes(&bytes) {
            Err(ReplayError::Version { found }) if found == bad => {}
            other => panic!("expected version error, got {other:?}"),
        }
    }

    #[test]
    fn terrain_events_round_trip_as_version_2() {
        use fate_core::{Vec3, WorldPos};
        use fate_world::colliders::SwapRecord;
        use fate_world::{ChunkCoord, Edit};
        let mut r = Recorder::new(header());
        for t in 0..120 {
            r.record(t, &frame(10, 0));
        }
        let dig = Edit::shovel(WorldPos::new(Default::default(), Vec3::new(1.0, 4.0, -3.0)));
        r.record_events(30, vec![TerrainEvent::Edit(dig)]);
        r.record_events(
            31,
            vec![TerrainEvent::ColliderSwap(SwapRecord {
                tick: 31,
                chunk: ChunkCoord::new(0, 0, -1),
                version: 3,
            })],
        );
        let replay = r.finish();
        let bytes = replay.to_bytes().unwrap();
        let mut raw = Vec::new();
        zstd::Decoder::new(bytes.as_slice())
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(u16::from_le_bytes([raw[8], raw[9]]), 2);
        let back = Replay::from_bytes(&bytes).unwrap();
        assert_eq!(back, replay);
        assert_eq!(back.events_at(30), vec![TerrainEvent::Edit(dig)]);
        assert!(back.events_at(29).is_empty());
        assert_eq!(back.swaps().len(), 1);
    }

    #[test]
    fn a_tool_edit_keeps_its_strength_through_the_replay() {
        // FATE-133: the strength rides in its own event, so the edit's own
        // bytes, and every replay recorded before, stay as they were.
        use fate_core::{Vec3, WorldPos};
        use fate_world::{Edit, EditOp, Material};
        let mut r = Recorder::new(header());
        for t in 0..40 {
            r.record(t, &frame(10, 0));
        }
        let at = |x: f32| WorldPos::new(Default::default(), Vec3::new(x, 4.0, -3.0));
        let scrape =
            Edit::stroke(at(0.0), at(2.0), 0.6, EditOp::Remove, Material::Air).with_strength(90);
        r.record_events(30, vec![TerrainEvent::ToolEdit(scrape, 90)]);
        let back = Replay::from_bytes(&r.finish().to_bytes().unwrap()).unwrap();
        match back.events_at(30).as_slice() {
            [TerrainEvent::ToolEdit(e, 90)] => assert_eq!(e.brush, fate_world::Brush::Stroke),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn replays_without_events_stay_version_1() {
        let mut r = Recorder::new(header());
        r.record(0, &frame(1, 1));
        let bytes = r.finish().to_bytes().unwrap();
        let mut raw = Vec::new();
        zstd::Decoder::new(bytes.as_slice())
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        assert_eq!(u16::from_le_bytes([raw[8], raw[9]]), 1);
    }

    #[test]
    fn bad_magic_and_truncation_are_errors() {
        let bad = zstd::encode_all(&b"NOTAREPLAYFILE"[..], 1).unwrap();
        assert!(matches!(
            Replay::from_bytes(&bad),
            Err(ReplayError::BadMagic)
        ));
        let mut r = Recorder::new(header());
        r.record(0, &frame(1, 1));
        let mut raw = Vec::new();
        zstd::Decoder::new(r.finish().to_bytes().unwrap().as_slice())
            .unwrap()
            .read_to_end(&mut raw)
            .unwrap();
        raw.truncate(raw.len() - 3);
        let bytes = zstd::encode_all(raw.as_slice(), 1).unwrap();
        assert!(matches!(
            Replay::from_bytes(&bytes),
            Err(ReplayError::Corrupt(_))
        ));
    }

    #[test]
    fn hashes_parse_format_and_diverge() {
        let a = vec![
            HashLine { tick: 60, hash: 1 },
            HashLine {
                tick: 120,
                hash: 0xdead,
            },
        ];
        let text = format_hashes(&a);
        assert_eq!(text, "60 0000000000000001\n120 000000000000dead\n");
        assert_eq!(parse_hashes(&text).unwrap(), a);
        let mut b = a.clone();
        assert_eq!(first_divergence(&a, &b), None);
        b[1].hash = 5;
        assert_eq!(first_divergence(&a, &b), Some((120, Some(0xdead), Some(5))));
        assert!(parse_hashes("60 xyz").is_err());
    }

    #[test]
    fn ten_minute_replay_fits_budget() {
        // Budget (FATE-16): a 10-minute replay is under 200 KB compressed.
        // Worst-ish case: one player whose input changes every 6 ticks.
        let mut h = header();
        h.player_count = 1;
        let mut r = Recorder::new(h);
        let mut rng = fate_core::rng::stream(9, fate_core::rng::SCENARIO);
        use fate_core::rng::Rng;
        let mut cur = InputFrame::default();
        for t in 0..36_000u32 {
            if t % 6 == 0 {
                let x = rng.next_u64();
                cur = InputFrame {
                    throttle: (x & 0xff) as i8,
                    steer: ((x >> 8) & 0xff) as i8,
                    brake: if x & (1 << 20) != 0 { 255 } else { 0 },
                    buttons: ((x >> 24) & 0x3) as u32,
                    aim_yaw: (x >> 32) as i16,
                    aim_pitch: (x >> 48) as i16 / 4,
                    aim_range: 0,
                };
            }
            r.record(t, std::slice::from_ref(&cur));
        }
        let bytes = r.finish().to_bytes().unwrap();
        assert!(bytes.len() < 200 * 1024, "{} bytes", bytes.len());
    }

    #[test]
    fn v3_replay_round_trips_aim_range_and_v1_stays_compatible() {
        let mut h = header();
        h.player_count = 1;
        // Zero aim_range writes v1 (backward compatible with existing goldens).
        let r_v1 = Replay {
            header: h.clone(),
            frames: vec![Frame {
                tick: 0,
                inputs: vec![InputFrame {
                    throttle: 50,
                    ..Default::default()
                }],
            }],
            events: Vec::new(),
        };
        let b_v1 = r_v1.to_bytes().unwrap();
        assert_eq!(Replay::from_bytes(&b_v1).unwrap(), r_v1);

        // Non-zero aim_range writes v3 and round-trips exact range.
        let r_v3 = Replay {
            header: h,
            frames: vec![Frame {
                tick: 0,
                inputs: vec![InputFrame {
                    throttle: 50,
                    aim_yaw: 1200,
                    aim_pitch: -300,
                    aim_range: InputFrame::encode_aim_range(123.45),
                    ..Default::default()
                }],
            }],
            events: Vec::new(),
        };
        let b_v3 = r_v3.to_bytes().unwrap();
        assert_eq!(Replay::from_bytes(&b_v3).unwrap(), r_v3);
    }
}
