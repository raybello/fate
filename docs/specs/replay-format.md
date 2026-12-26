# Replay format (`.fatereplay`, version 1)

!!! info "Source"
    Spec 06a §6, implemented in FATE-16 as `fate_tools::replay`.
    `InputFrame` lives in `fate_core::input`, so clients and `net` share it.

??? warning "Differences from Plane"
    - 06a gives the layout "before zstd" and says the whole body is zstd level 9.
      This implementation compresses the entire layout, magic included, as a
      single zstd frame. The magic and version are checked after decompressing.
    - Frames are sparse: a frame is written only when some player's input changes,
      and the last tick always gets a frame, so the replay records its own length.
      06a does not say whether frames are dense or sparse.
    - The replay codec lives in `fate-tools`, not `fate-core`, because zstd is a C
      library and `fate-core` must build for wasm32. It moves to a shared crate when
      clients start recording.

## Layout

The file is one zstd frame at level 9. Decompressed, it is:

| Offset | Field | Encoding |
| --- | --- | --- |
| 0 | magic `FATEREPL` | 8 bytes |
| 8 | format version = 1 | u16 LE |
| 10 | header length *H* | u16 LE |
| 12 | header | bincode 2, standard config (varint integers) |
| 12 + *H* | frame count *N* | u32 LE |
| 16 + *H* | *N* frames | bincode 2, standard config |

```mermaid
packet-beta
  0-7: "magic FATEREPL"
  8-9: "ver"
  10-11: "H"
  12-27: "header (bincode, H bytes)"
  28-31: "frame count u32"
  32-63: "frames (bincode)…"
```

**Header**, in field order:

| Field | Type | Meaning |
| --- | --- | --- |
| `build_hash` | `[u8; 20]` | Git commit of the recording build |
| `seed` | `u64` | World seed |
| `scenario` | `String` | Scenario id, for example `smoke.pickup1` |
| `tick_rate` | `u16` | 60 |
| `start_tick` | `u32` | First tick (0 for runner recordings) |
| `player_count` | `u8` | Inputs per frame |

**Frame:** the tick delta from the previous frame (a varint `u32`; the first
frame's delta is from 0), then `player_count` × `InputFrame`:

| Field | Type | Range |
| --- | --- | --- |
| `throttle` | `i8` | −127..127 |
| `brake` | `u8` | 0..255 |
| `steer` | `i8` | −127..127 |
| `buttons` | `u32` | bitfield |
| `aim_yaw` | `i16` | 2π/65536 rad units |
| `aim_pitch` | `i16` | 2π/65536 rad units |

## Playback rules

- The inputs at tick *t* come from the last frame with `tick ≤ t`. Before the
  first frame, every input is neutral.
- The recording covers ticks `0..=last_frame.tick`.
- A reader rejects bad magic, a different version (`unsupported replay format
  version N`), truncated data and trailing bytes.

## Size

Sparse frames keep replays tiny: the golden `smoke_pickup1` (20 s) is 136
bytes. The budget is a 10-minute replay under 200 KB. A unit test encodes 10
minutes of one player whose input changes every 6 ticks and asserts it fits.

## Hash files

`<name>.hashes` is plain text with one line per hash interval:
`<completed tick> <hash as 16 hex digits>`, for example `60 28cf71ecca533f87`.
Blank lines and `#` comments are ignored.
