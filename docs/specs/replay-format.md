# Replay format (`.fatereplay`, versions 1 to 7)

!!! info "Source"
    Spec 06a §6, implemented in FATE-16, in the `fate-replay` crate since FATE-157 (also `fate_tools::replay`).
    `InputFrame` lives in `fate_core::input`, so clients and `net` share it.

??? warning "Differences from Plane"
    - Version 2 (FATE-29) adds terrain events after the frames. 06a has no terrain events; the FATE-29 item asked for an `EditEvent` frame type and allowed a version bump. The events are one block after the frames, not interleaved with them, so version 1 readers' frame loop is unchanged.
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

## Version 2: terrain events (FATE-29)

A replay that carries terrain events is written as version 2. Its layout is version 1 followed by:

| Offset | Field | Encoding |
| --- | --- | --- |
| after the frames | event count *E* | u32 LE |
| then | *E* events | bincode 2, standard config |

**Event:** the tick delta from the previous event (a varint `u32`; the first is from 0), then a `TerrainEvent`:

| Variant | Payload | Meaning |
| --- | --- | --- |
| `Edit` | `Edit`: brush, size, position (`WorldPos`: i64 chunk + f32 offset), rotation, material, op, seq | An edit from outside the simulation, applied at the start of its tick |
| `ColliderSwap` | `SwapRecord`: tick, chunk, mesh input version | A collider swap; a replay of a live session swaps on the same ticks |

A replay with no events is still written as version 1, so existing recordings keep their exact bytes. Readers accept versions 1 and 2. Edits that the simulation makes itself (soil clumps re-voxelising) are not recorded, because playback makes them again.

```mermaid
packet-beta
  0-7: "magic FATEREPL"
  8-9: "ver=2"
  10-11: "H"
  12-27: "header"
  28-31: "frame count"
  32-47: "frames…"
  48-51: "event count"
  52-63: "events…"
```

## Version 3: aim range (FATE-143)

Version 3 writes each `InputFrame` with its `aim_range` (a `u16` after
`aim_pitch`). It is written only when some frame has a non-zero range, so
older recordings keep versions 1 and 2.

## Version 4: the match log (FATE-64)

An activity server's match replay is written as version 4. Its layout is
version 3 (frames with `aim_range`, then the event section, which may be
empty) followed by:

| Offset | Field | Encoding |
| --- | --- | --- |
| after the events | match log length *L* | u32 LE |
| then | the match log, *L* bytes | bincode 2, standard config |

**`MatchLog`:**

| Field | Type | Meaning |
| --- | --- | --- |
| `match_id` | `u64` | The match (0 for a recording made outside matchmaking) |
| `activity` | `String` | The activity's id |
| `config_hash` | `u64` | `state_hash` of the activity's settings, so `replay verify` notes a changed activity file |
| `sessions` | `Vec<SessionEvent>` | `tick`, `slot`, `account`, `kind` (`Join`, `Lost`: the slot is held, `Left`: the grace ran out) |
| `checkpoints` | `Vec<Checkpoint>` | every 60 ticks: `tick`, the state `hash` (`SimHost::hash`), and `objects`: (net id, hash) for each replicated object |

An object's hash (`fate_game::replicate::replica_hashes`) covers everything
a snapshot carries for it: motion bits, and for a vehicle its driver, LOD
tier, wheels, parts, rpm and gear. Net ids are handed out as the server
snapshots (every `SNAPSHOT_EVERY` = 2 ticks), so a re-simulation that does
the same gets the same ids. `fate-tools replay verify` compares the
checkpoints, and at the first one that differs it names the objects whose
hashes changed.

Only match replays are version 4 or later. Every other recording keeps its
version and its bytes, and readers accept versions 1 to 7. See
[ADR 0017](../adr/0017-match-replays.md).

## Version 5: lag-compensation rewinds (FATE-64)

A match replay in which the server rewound a shot ([lag
compensation](../architecture/lag-compensation.md), FATE-59) is written as
version 5: version 4, followed by the rewinds. A match with no rewound shot
stays version 4, byte for byte.

| Offset | Field | Encoding |
| --- | --- | --- |
| after the match log | rewind entries *N* | u32 LE |
| then, *N* times | ticks since the previous entry (the first since 0) | `u32`, bincode 2 standard config (varint) |
| | that tick's rewinds | bincode 2, standard config: `Vec<(u8, u32)>`, (shooter slot, history tick) |

Before tick *t* runs, playback puts `LagRewind` in the world for *t*'s
entry: each slot's vehicle mapped to its history tick (the clamped view
tick). A tick with no entry has no rewind. After each tick it records the
lag history, as the server does. Without the rewinds, a rewound hit is
judged against the target as it is now, and playback stops matching the
stored checkpoints.

```mermaid
flowchart LR
  v4["version 4 layout"] --> n["u32 N"] --> e1["Δtick varint + bincode Vec(slot, tick)"] --> en["… N entries"]
```


## Version 6: the match clock (FATE-64)

The rules of an activity's scene (Quarry Rush's waves, respawns and quota) run
on its `MatchClock`, which the activity server sets as the match moves through
its phases. A match replay of such a scene is written as version 6: version 5
(its rewind count may be 0), followed by:

| Offset | Field | Encoding |
| --- | --- | --- |
| after the rewinds | the clock's changes | bincode 2, standard config: `Vec<(u32, ClockChange)>`, (tick, the clock as set before that tick) |

**`ClockChange`:**

| Field | Type | Meaning |
| --- | --- | --- |
| `running_from` | `Option<u32>` | The first tick of play |
| `players` | `u32` | Players in the match when it started |
| `over` | `bool` | The match is over: the scene's rules stop |

```mermaid
flowchart LR
  v5["version 5 layout"] --> c0["tick 0: not running"] --> c1["start: running_from, players"] --> c2["end: over"]
```

Playback sets the clock before each tick that has a change. From tick 0 on
the scene leaves the clock alone, as it does on the server. Without it, the scene
starts the match by itself at its offline tick: a Quarry Rush replay then
stopped matching at the first wave. A match in a scene with no `MatchClock`
(`activity.yard_skirmish`) stays version 4, byte for byte.

## Version 7: the players' vehicles (FATE-60)

When a player [brought their own vehicle](../architecture/matchmaking.md#the-vehicle-a-player-brings),
the replay is version 7: version 6 (with no clock changes if the scene has no
clock), followed by:

| Offset | Field | Encoding |
| --- | --- | --- |
| after the clock | the vehicles | bincode 2, standard config: `Vec<(u32, u8, Loadout)>`, (tick, slot, the vehicle and the item at each mount) |

Playback builds each one before its tick runs, in this order. A match in which
nobody brought a vehicle keeps its version and its bytes.

## Playback rules

- The inputs at tick *t* come from the last frame with `tick ≤ t`. Before the
  first frame, every input is neutral.
- The recording covers ticks `0..=last_frame.tick`.
- Terrain events at tick *t* are fed in before tick *t* runs. When a replay
  has any, the scenario's own edit scripts stop (`EditSource::Replay`).
- A reader rejects bad magic, an unknown version (`unsupported replay format
  version N`), truncated data and trailing bytes.

## Size

Sparse frames keep replays tiny: the golden `smoke_pickup1` (20 s) is 136
bytes. The budget is a 10-minute replay under 200 KB. A unit test encodes 10
minutes of one player whose input changes every 6 ticks and asserts it fits.

## Hash files

`<name>.hashes` is plain text with one line per hash interval:
`<completed tick> <hash as 16 hex digits>`, for example `60 28cf71ecca533f87`.
Blank lines and `#` comments are ignored.
