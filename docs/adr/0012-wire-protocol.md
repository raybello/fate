# ADR 0012: Wire protocol for Phase 3 multiplayer

- **Status:** Proposed (FATE-54)
- **Date:** 2026-12-29

## Context

Phase 3 runs a server-authoritative 60 Hz activity server for up to 30
players (spec 07b §3). Clients predict only their own vehicle (§4) and show
everything else interpolated from snapshots (§5). Spec 07b §1 fixes most of
the wire numbers: 1,200-byte datagrams, a 9-byte header with seq and acks,
smallest-three rotations, 1 mm positions, a 32-snapshot baseline ring, a
priority accumulator and 50 µs to encode a 30-player snapshot for one client.

Three questions were left open:

1. What does the client send, and how exact must it be?
2. How are deltas made so the two ends can never disagree about a baseline?
3. How is a snapshot bigger than one datagram split?

The browser client and the server must also produce identical bytes, so
nothing may depend on the platform's endianness, `usize` or float rounding
mode.

## Decision

1. **The client sends `InputFrame` only, losslessly.** Every input packet
   repeats the last 8 frames, each written against the previous one with a
   changed bit per field. 07b's wire `InputFrame` (12-bit aim angles, a few
   button bits) would round the inputs the client predicted with, so the
   server would simulate a different vehicle. The frame goes out exactly as
   `fate_core::InputFrame` (ADR 0011, including `aim_range`), and costs
   6.9 bytes per frame when driving. The server re-derives every firing
   solution from the aim point (ADR 0011 §6).
2. **Deltas are on quantised integers, and both ends keep the same views.**
   The server quantises each object once per tick (`NetEntity`). For each
   client it then builds the record that client will hold: detail by
   distance, the far 4 mm step and the reference chunk. It compares that
   record with the client's baseline record, and sends only the fields that
   differ, each after a changed bit. The server stores the decoded view it
   expects the client to hold (`ServerConn`), and the client stores the view
   it decoded (`ClientConn`). Both are the same integers, so a delta can
   never drift. The server uses a baseline only when the client has acked
   every datagram of it. A client never acks a datagram it could not
   decode.
3. **A large snapshot splits into parts, each decodable on its own.** Every
   part carries the tick, the baseline and its part number, plus a disjoint
   group of records. Part 0 also carries the removed ids. A normal snapshot
   is one datagram: records that do not fit wait, and their accumulators
   keep growing. A full snapshot, with no baseline, may take up to 3. A
   tick's view becomes a baseline once every part has arrived.
4. **The bit packer is hand-written.** It writes least-significant bit
   first into little-endian bytes, into a buffer the caller owns, and never
   panics: an overflow sets a flag, and `rewind` takes it back. Decoders
   return `DecodeError` on any bad input and are fuzzed.
5. **Numbers live in `data/net.ron`.** The build hash in `Join` is the
   protocol version mixed with a hash of that file. A client whose tables
   differ is kicked with `VersionMismatch`, so a tuning change can never be
   misread silently.
6. **Reliable events use bincode.** They go on the control stream (FATE-55,
   07b §2), so they need no bit packing.

## Consequences

- Smallest three with 10-bit components errs up to 0.24°, not the 0.1°
  07b asks for. 12 bits keep the worst case under 0.1° (measured 0.06°),
  at 6 more bits per moving record (38 in all).
- A steady 30-vehicle snapshot takes about 1,090 bytes, or 33 KB/s at
  30 Hz. A full one takes 2 datagrams. Encoding for one client takes 13 µs
  (median, M-series Mac). CI checks these against `[net]` in
  `perf-budgets.toml`.
- `OwnVehicleState` carries raw f32 bodies (52 bytes each) so a
  reconciliation reset is exact. With about 10 part bodies at 15 Hz that is
  about 8 KB/s more per client. FATE-57 may send it only after a misprediction.
- The protocol crate needs only `fate-core`. The adapter from the game's
  replicated view (FATE-157) adds `fate-game` when it lands.
