# Net protocol

`fate-net` is the Phase 3 wire protocol (FATE-54, spec 07b §1): message
types, a bit packer, per-field quantisation from `data/net.ron`, delta
compression against acked baselines, and versioning. It does no I/O. The
transport (FATE-55) moves its datagrams, the activity server (FATE-56)
builds snapshots with it, and the client decodes them for prediction
(FATE-57) and interpolation (FATE-58). Its decisions are in
[ADR 0012](../adr/0012-wire-protocol.md), and the architecture is in the
[Phase 3 spec](../specs/phase-3.md#netcode-architecture-fate-54-to-fate-59).

| Module | What it holds |
| --- | --- |
| `bits` | `BitWriter` and `BitReader`: least-significant bit first, little-endian, into a caller's buffer, never allocating. `mark` and `rewind`, order-k Exp-Golomb codes. |
| `ack` | Wrapping `u16` seqs, `ack` and `ack_bits`, and the acks each side has had back. |
| `config` | `NetConfig`, parsed from `data/net.ron`, and its wire hash. |
| `entity` | `EntityState` (physical), `NetEntity` (quantised), record write and read. |
| `messages` | The 9-byte header, `Input`, `Ping`, `TimeSync`, `OwnVehicleState`, the `NetMessage` trait. |
| `snapshot` | `Snapshot` parts and views. |
| `session` | `ServerConn` (per client: baseline ring, priority accumulator, input queue) and `ClientConn`. |
| `events` | Reliable events, the build hash and the `Join` check. Protocol version 3 added `WorldState`: the world, in pieces, for a player who joins after the start (FATE-57); version 4 appended `ActivityState` (FATE-63). Version 5 appended `Loadout`, the [vehicle a player brings](matchmaking.md#the-vehicle-a-player-brings), and `Notice`, a line for one player to read (FATE-60). Version 6 put the vehicle's place in `Spawn`, for a respawn a client follows, and the terrain's collider bodies and soil clumps in the world in `WorldState`, whose physics snapshot also keeps the joints' pending island edits (FATE-62). |
| `activity` | `ActivityState`, the activity HUD's record, and the client's read-only `ActivityView` (FATE-63). |
| `sim_link` | A seeded link with latency, jitter, loss and duplicates. |
| `synth` | The synthetic 30-vehicle match for the benchmark, the size tests and the charts. |

## Datagram

Every datagram is 1,200 bytes or less, which leaves headroom under QUIC's
path MTU. It starts with a byte-aligned header, and a bit-packed body follows.

| Byte | Field | Type |
| --- | --- | --- |
| 0 | kind: 0 Input, 1 Ping, 2 Snapshot, 3 OwnVehicleState, 4 TimeSync | u8 |
| 1–2 | seq, this datagram's number (wraps) | u16 LE |
| 3–4 | ack, the newest seq received from the peer | u16 LE |
| 5–8 | ack_bits: bit $i$ set means seq $\text{ack} - 1 - i$ arrived too | u32 LE |

The body is written least-significant bit first. For example, 1 in one
bit then `0x1234` in 16 bits gives the bytes `69 24 00`.

## Snapshot

Each snapshot part is decodable on its own:

| Field | Bits |
| --- | --- |
| tick | 32 |
| has baseline | 1 |
| baseline age, tick minus baseline tick (if it has one) | 16 |
| part, parts − 1 | 2 + 2 |
| removed count | Exp-Golomb, k = 0 |
| removed ids, ascending: the first id, then each gap − 1 | Exp-Golomb, k = 2, each |
| each record: a 1, the id gap − 1, then the record | 1 + Exp-Golomb, k = 2, + record |
| end | 1 (a 0) |

A record is written against what the client holds for that id: the
baseline's record, or a blank one for a new id. Every field group follows
a changed bit and goes only if it changed:

| Group | Present | Bits when changed |
| --- | --- | --- |
| kind | new ids only (no changed bit) | 3 |
| detail level | always | 2 |
| position | always | 1 (chunk changed) + 3 × 16 chunk if so, + 3 × 16 (or 3 × 14 far) |
| rotation | always | 2 + 3 × 12 |
| linear velocity | detail has velocity | 3 × 11, + 32 for each escaped axis |
| angular velocity | detail has velocity | 3 × 10 |
| wheel count | vehicle, detail has wheels | 4 |
| each wheel | vehicle, detail has wheels | spin 8 + steer 8 + compression 8 |
| engine | vehicle, detail has engine | rpm 8 + gear 4 |
| detached mask | vehicle, detail has parts | 32 |
| vital health | vehicle, detail has parts | 4 (count) + 4 per part |

The reference chunk stays the same while the position is within its reach.
So a vehicle sends its chunk only after it has travelled about 32 m, not
on every 16 m chunk crossing.

### Worked example: one moving vehicle

A tier-1 pickup on a steady curve, against a baseline two ticks old,
changes its position, rotation, linear velocity, six wheels and engine
rpm. Its angular velocity and parts hold still:

$$
\underbrace{1 + 3}_{\text{next, id gap}} + \underbrace{1}_{\text{detail}} + \underbrace{1 + 1 + 48}_{\text{position}} + \underbrace{1 + 38}_{\text{rotation}} + \underbrace{1 + 33}_{\text{linear}} + \underbrace{1}_{\text{angular}} + \underbrace{1 + 6 \times 25}_{\text{wheels}} + \underbrace{1 + 12}_{\text{engine}} + \underbrace{2}_{\text{parts}} = 295 \text{ bits} \approx 37 \text{ bytes}
$$

Thirty of them take about 1,110 bytes with the headers. The synthetic match
measures 1,087, because a few wheels hold still too. That is one datagram
per snapshot at 30 Hz, or 33 KB/s.

## Quantisation

--8<-- "reference/generated/net-quant.md"

Position is absolute: chunk-local millimetres from the server's `WorldPos`,
independent of its floating origin. With $p$ the position in mm and $c$ the
reference chunk:

$$
\text{wire} = \operatorname{round}\!\left(\frac{p - 16\,000\,c}{s}\right), \qquad s = 1 \text{ mm within 150 m, else } 4 \text{ mm}
$$

For example, a vehicle at 14.802331 m inside chunk 0 is $p = 14\,802$ mm.
Its nearest chunk origin is chunk 1, so the near lane sends
$14\,802 - 16\,000 = -1\,198$. The far lane sends
$\operatorname{round}(-1\,198 / 4) = -300$, which decodes to 14.800 m.

!!! warning "Differences from Plane (07b §1)"
    - **Rotation: smallest three with 12-bit components, 38 bits, not 10-bit
      (32 bits).** With 10 bits the worst-case error is 0.24°, which fails
      07b's own criterion of 0.1° or less. 12 bits give 0.06° (accepted by
      Tiny, 2026-12-29).
    - **Far positions are 14 bits per axis at 4 mm**, the same ±32 m reach as
      the 16-bit 1 mm lane, rather than 16 bits at 4 mm.
    - **`InputFrame` goes out losslessly**, not as 07b's compact frame with
      12-bit aim angles. The server must simulate exactly what the client
      predicted. It still averages 6.9 bytes a frame.

Rotation sends the three smallest quaternion components. The largest is
made positive and rebuilt as $\sqrt{1 - a^2 - b^2 - c^2}$. Each component
lies in $\pm 1/\sqrt{2}$, so 12 bits give a step of $1.73 \times 10^{-4}$
and a worst-case error of 0.06°.

## Bytes per snapshot

The synthetic match (`fate_net::synth`): $n$ six-wheeled vehicles with
parts, each driving its own circle inside a 120 m disc, as seen by player 0.

--8<-- "reference/generated/net-bytes.md"

## Acks, baselines and loss

```mermaid
sequenceDiagram
  participant S as ServerConn
  participant C as ClientConn
  S->>C: seq 40: Snapshot tick 100 (baseline 96)
  S--xC: seq 41: Snapshot tick 102 (lost)
  C->>S: Input, ack 40
  Note over S: tick 100 acked whole, so it is the newest baseline
  S->>C: seq 42: Snapshot tick 104 (baseline 100)
  Note over C: view 100 held, decodes
  Note over S,C: nothing acked for 60 ticks: full snapshot, up to 3 parts
```

- The server keeps the last 32 views it sent per client, each as the
  client will hold it, and the seq of every datagram. An ack marks that
  part as held, and a view all of whose parts are held can be a baseline.
- The client keeps 36 views. A part whose baseline it does not hold is
  refused with `MissingBaseline` and **not acked**, so the server never
  builds on a view the client lacks.
- Reordered, late and duplicated parts are harmless: each applies once to
  its own tick's view.

The integration test `deltas_converge_under_the_ci_link` runs 30 vehicles
for 20 s over `sim_link` at 100 ms ± 20 ms with 2 % loss each way. Every
snapshot the client completes is identical to the view the server
recorded, and the server's newest acked baseline stays within 30 ticks.

## Activity state (protocol 4)

An activity's HUD reads one generic record, `ActivityState`, which the
activity server builds from its `ActivityRules` on every snapshot tick
(FATE-63). It goes reliably, as `Event::ActivityState`, when it differs
from the last one sent, and again to a client whose snapshot falls back to
a full one, so a client that joins or loses its baseline always has it.

| Field | What it holds |
| --- | --- |
| `activity` | The activity's config id |
| `phase`, `phase_until` | Lobby, Countdown, Running, Ended or Closed, and the tick it ends |
| `teams` | `{team, score}` for every team a player is on |
| `players` | Per slot: team, role (a data id), contribution, kills, deaths, connected |
| `quota` | `{done, target}`, if the activity has a shared quota |
| `wave` | `{started, next_at, warn_from, alive}`, if it has enemy waves |
| `feed` | The latest six wrecks: `{tick, by, victim}` |
| `fields` | Activity-specific `{key, value}` pairs |
| `winner_team`, `outcome` | Once the match is decided |

Every time in it is a deadline in server ticks, never seconds left, so the
record changes only when something happens: a wreck, a delivery, a wave or
a phase change. The client counts down against its own estimate of the
server tick. A server builds it in the rules' `hud_state`, which is
defaulted, so an activity adds only what it shows.

```mermaid
sequenceDiagram
  participant R as ActivityRules
  participant S as ActivityServer
  participant L as NetLink
  participant C as Client (NetPlay)
  S->>R: hud_state(&mut state)
  S->>L: Snapshot { activity }
  L-->>C: Event::ActivityState (changed, or full snapshot)
  C->>C: ActivityView (read-only) → HUD
```

A 12-player record with roles, a quota, a wave clock and a full feed is
261 bytes (`a_twelve_player_record_is_small`). Brawl sends one
per wreck and at most one a second for damage, Quarry Rush one per delivery
or wave, so it costs far less than a snapshot a second.

`Event::ActivityState` is appended to the event enum, so every older event
keeps its bytes (the variant index is the first byte; a test pins them).
A client of an older protocol is kicked at `Join` with `VersionMismatch`.

## Performance

`cargo run --release -p fate-net --example net_bench` runs a 30-player match
for 300 snapshots per client. CI checks the result against `[net]` in
`perf-budgets.toml`:

| Metric | Budget | M-series Mac |
| --- | --- | --- |
| Encode one client's snapshot, median | 50 µs | 13 µs |
| Decode it, median | 50 µs | 10 µs |
| Full snapshot, datagrams | 3 | 2 |
| Steady snapshot, bytes | 1,200 | 1,087 |
| Bytes per InputFrame, driving | 7.5 | 6.9 |

## Tests

`crates/net/tests/protocol.rs`:

- proptest round trips of every message, snapshots with and without a
  baseline, and every reliable event;
- quantisation error: 0.5 mm or less near, 2.5 mm far, 0.1° rotation;
- a stale baseline is refused, and a full snapshot goes after 1 s without
  an ack;
- convergence under loss, jitter, reordering and duplicates;
- the 07b size budgets;
- 50,000 random datagrams into every decoder with no panic.

A cargo-fuzz target (`crates/net/fuzz`) runs for 10 minutes nightly.
