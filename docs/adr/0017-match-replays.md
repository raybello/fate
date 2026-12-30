# 0017: Match replays check themselves (replay format version 4)

- **Status:** Proposed
- **Date:** 2026-12-29
- **Deciders:** Tiny (lead)
- **Plane:** FATE-64; spec 07b §9

## Context

Spec 07b §9 asks every activity match to keep a replay that re-simulates,
so reports can be reviewed and desyncs debugged. `fate-tools replay verify`
should compare the state hashes the server stored and, on a mismatch, print
the first divergent tick and entity. Budgets: about 3 KB/s compressed with
30 players (2 MB for 10 minutes), and 0.1 ms or less of recording per tick.
Format bumps are recorded in an ADR.

Before this, the server wrote a version 3 `.fatereplay` (inputs and terrain
events) and its state hashes in a separate `.hashes` text file. That file
can't name an entity, and a replay without its `.hashes` can't be checked
at all.

## Options

| Option | For | Against |
| --- | --- | --- |
| A. Keep the `.hashes` file beside the replay | No format change | Two files to keep together. No entity in a mismatch. |
| B. Version 4: a match log inside the replay, with a checkpoint every 60 ticks of the state hash and one hash per replicated object | One file checks itself. A mismatch names the objects that differ. Joins and leaves come with it. | The object hashes dominate the size (below) |
| C. Full per-object state at each checkpoint | Shows how an object differs, not only that it does | About 100 B per object per second, so far over 3 KB/s with 30 players |

## Decision

**B.**

- The match log is a section after the events, written only for activity
  servers' match replays. Every other recording keeps its version and its
  bytes, so no golden replay changes.
- An object's hash covers what a snapshot carries for it. That is the
  motion bits, and for a vehicle its driver, LOD tier, wheels, parts, rpm
  and gear (`replica_hashes`).
- Net ids are handed out on the same snapshot ticks in the re-simulation as
  on the server, so the ids line up.
- `verify` stops at the first checkpoint that differs and lists the objects
  whose hashes changed.

## Consequences

- `fate-tools replay verify <file>` needs nothing but the file. Version 1 to
  3 replays still check with `fate-sim-run --check` and their `.hashes`.
- `fate-server-activity --record` on an activity writes version 4. On a bare
  scenario it writes version 3 as before (the golden `server_yard30`).
- A divergence outside the replicated objects (terrain, props) shows the
  tick but no object. The verifier says so.
- **Amended 2026-12-30:** a scene whose rules run on the server's match clock
  needs that clock to play the same match, so version 6 stores each change to
  it ([format](../specs/replay-format.md#version-6-the-match-clock-fate-64)).
  Version 4 replays of Quarry Rush matches do not verify.
- **Follow-ups (FATE-64):**
  - the upload to object storage, `replays/{activity}/{yyyy-mm-dd}/{match_id}.fatereplay.zst` with a 14-day lifecycle, which needs an object storage client: none exists yet;
  - the viewer (`fate-tools replay view`).
- Object hashes could shrink to 32 bits and halve the log if size ever
  matters. At 324 B/s it doesn't.

## Evidence

`fate-server-activity --activity activity.yard_skirmish --unpaced --loss-pct 5 --record`:
30 bot players and 6 parked vehicles, the whole 10-minute match (37,200
ticks with the countdown and results), release build on an M1 Pro.

| | Measured | Budget |
| --- | --- | --- |
| Replay size, 10 minutes | **196 KB** (201,120 bytes) | 2 MB |
| Per second | **324 B/s** | about 3 KB/s |
| Inputs and events alone (version 3, re-recorded by `fate-sim-run`) | 11 KB | |
| Match log (checkpoints and 30 joins) | 185 KB | |
| Checkpoint cost, mean per tick | **0.56 µs** (about 34 µs per checkpoint, once a second) | 0.1 ms |
| `fate-tools replay verify` | ok: 620 checkpoints over 37,200 ticks match, 5 min 14 s | |

Bots change their inputs rarely, so a match of real players has more
input frames. Even at ten times the inputs it stays under a fifth of the
budget.

```vegalite
{"width": "container", "height": 120,
 "title": "10-minute match replay, 30 players (budget 2 MB)",
 "data": {"values": [
   {"part": "inputs and events", "kb": 11},
   {"part": "match log", "kb": 185}
 ]},
 "mark": {"type": "bar", "tooltip": true},
 "encoding": {
   "x": {"field": "kb", "type": "quantitative", "title": "KB", "stack": true, "scale": {"domain": [0, 2048]}},
   "color": {"field": "part", "type": "nominal", "title": null}
 }}
```

A deliberately injected divergence (a vehicle's body pushed up by 0.5 m/s
after tick 130) is caught at the checkpoint at tick 180, naming that vehicle
first (`crates/tools/tests/replay_verify.rs`).
