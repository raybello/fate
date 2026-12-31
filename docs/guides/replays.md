# Match replays

Every activity match keeps a replay that re-simulates exactly (FATE-64, spec
07b §9). Use it to review a player report or to find a desync. The format is
in [Replay format](../specs/replay-format.md#version-4-the-match-log-fate-64),
and the decision in [ADR 0017](../adr/0017-match-replays.md).

## Recording

The activity server records when it is given `--record`:

```sh
fate-server-activity --activity activity.yard_skirmish --record match.fatereplay
```

An activity writes a **match replay** (format version 4; 5 when a shot was
lag-compensated; 6 when the activity's scene runs on the match clock, as Quarry
Rush does). It holds:
- every tick's applied inputs for all players, and the terrain events;
- joins and leaves (slot, account, tick);
- when play started, with how many players, and when it ended (version 6);
- the garage vehicles players brought (version 7);
- a checkpoint every 60 ticks: the state hash, and one hash per replicated
  object;
- version 5 and 6: each tick's [lag-compensation](../architecture/lag-compensation.md)
  rewinds, as (shooter slot, history tick) pairs, so rewound hits replay exactly.

A bare scenario (`--activity server.yard30`) writes a version 3 replay and a
`.hashes` file, as the golden recordings do. The run report on stdout gives
`replay_bytes` and `checkpoint_us_per_tick`.

## Checking a replay

```sh
fate-tools replay verify match.fatereplay
```

```text
match 0 of activity.yard_skirmish (server.yard30, seed 1): 620 checkpoints, 30 joins and leaves
ok: 620 checkpoints over 37200 ticks match
```

It re-simulates headless, with the recorded rewinds, and compares each
checkpoint: the state hash and every object's hash. The state hash covers the
physics only, so a hit that damages a part without moving it shows only in
the object hashes, which hold part health. At the first checkpoint that
differs it stops and exits 1, naming the objects whose hashes changed:

```text
diverged at tick 180: state hash <stored> stored, <now> now
  net id <n>: <vehicle id> (slot 3) (stored <hash>, now <hash>)
```

The tick is the first checkpoint after the divergence, so the cause lies in
the 60 ticks before it. If no object is named, the difference is in state
that isn't replicated (terrain, props). A replay recorded under another
build may diverge only because the simulation changed. The header has a
field for the build's commit, which the server leaves at zero for now, so
verify a replay with the build that recorded it. A changed activity file is noted, but it doesn't
stop the check.

```mermaid
flowchart LR
  file["match.fatereplay"] --> sim["re-simulate from the header's scenario and seed"]
  sim --> cp{"checkpoint every 60 ticks"}
  cp -->|hash matches| sim
  cp -->|hash differs| diff["diff the object hashes"] --> out["tick + objects, exit 1"]
  sim -->|end| ok["ok, exit 0"]
```

A Quarry Rush replay of version 4 has no match clock and stops matching at the
first wave. It cannot be repaired: record the match again.

Older replays (versions 1 to 3) have no stored checkpoints. Check them with
`fate-sim-run --replay <file> --check <file>.hashes`.

## Size and cost

A 10-minute match with 30 players is about 196 KB, or 324 B/s, against the
2 MB budget. Checkpoints cost about 34 µs once a second (ADR 0017 has the
measurements).

## Upload

With `FATE_S3_ENDPOINT` set (and `FATE_S3_BUCKET`, `FATE_S3_ACCESS_KEY`,
`FATE_S3_SECRET_KEY`), the server PUTs each match replay to
`replays/{activity}/{yyyy-mm-dd}/{match_id}.fatereplay.zst` at the end of the
match, signed with AWS Signature Version 4. The bucket's lifecycle rule
deletes replays after 14 days. The [dev stack](dev-stack.md) runs it end to
end: a bot match uploads its replay, which is read back and verified.

## Watching a replay

The native client opens a match replay from a file or from the store:

```sh
fate-client-native --replay match.fatereplay
fate-client-native --replay s3://fate-replays/replays/activity.yard_skirmish/2026-12-30/41.fatereplay.zst
fate-client-native --replay match.fatereplay --replay-at 1200 --follow 3   # open at tick 1200 on slot 3
```

An `s3://bucket/key` URL reads the store from `FATE_S3_ENDPOINT`,
`FATE_S3_ACCESS_KEY` and `FATE_S3_SECRET_KEY`, as the server's upload does.
The scene and seed come from the replay's header.

![The viewer following slot 0 near the end of a 30-player bot match](../assets/img/replays/viewer-follow-slot0.png)

| Control | What it does |
| --- | --- |
| Timeline | Drag or click to go to a tick |
| Back 5 s, Forward 5 s | Jump |
| Play, Pause | Pause or play; Play at the end starts again from tick 0 |
| 0.25× to 8× | Playback speed |
| A player row | The chase camera follows that slot's vehicle |
| Free camera | Back to the orbit camera |

The panel shows the match's state at the tick on screen:
- each slot's account, team, whether it is in, dropped or left (from the
  match log), its part health and its speed;
- the joins, leaves and wrecks so far. Wrecks are credited as the server
  credits them: to the last player who hit the vehicle within 5 s;
- the hash check: each checkpoint the server stored is checked as playback
  passes it, so the viewer shows when what it draws stops being the match
  that was played.

![Opened at tick 1200 following slot 3: 20 of 30 checkpoints already checked](../assets/img/replays/viewer-seek-follow-slot3.png)

```mermaid
flowchart LR
  src["file or s3:// URL"] --> dec["Replay::from_bytes"]
  dec --> scene["the header's scene and seed, no script"]
  scene --> pb["fate_replay::playback: inputs, terrain events, rewinds before each tick"]
  pb --> chk["after each tick: lag history, net ids, checkpoint check, wrecks"]
  chk --> panel["fate_ui::replay panel"]
  panel -->|seek forward| pb
  panel -->|seek back| scene
```

A replay holds inputs, not states. Going forward steps the simulation, and
going back rebuilds the scene and steps from tick 0 to the tick, so a seek
back late in a long match takes as long as simulating up to it headless.
The same `playback` module runs in two tests:
- `a_reported_match_replays_in_the_viewer_to_the_same_hashes`
  (`crates/server-activity/tests/loopback.rs`): a 30-player bot match the
  activity server recorded matches every checkpoint;
- `a_match_with_rewound_hits_replays_to_the_same_hashes`
  (`crates/server-activity/tests/lagcomp.rs`): a match with rewound hits at
  150 ms matches with its rewinds, and diverges without them.

In the full client, a 30-second `activity.yard_skirmish` recording plays to
29 of its 30 checkpoints by tick 1750, all matching:

| Run | Ticks | Checkpoints matched |
| --- | --- | --- |
| `--replay m41.fatereplay --frames 600` | 600 | 10 of 30 |
| `--replay m41.fatereplay --replay-at 1200 --follow 3 --frames 30` | 1229 | 20 of 30 |
| `--replay m41.fatereplay --frames 1750` | 1750 | 29 of 30 |

!!! warning "Differences from Plane (07b §9, FATE-64)"
    - **The viewer is the native client (`--replay`), not
      `fate-tools replay view`.** The tools crate may not depend on the
      renderer (the dependency rules keep render, audio and ui out of the
      headless crates), and the client already draws every scene. The
      native client now depends on `fate-replay`. The web client still
      leaves it out, so zstd stays out of the wasm.
    - **Activity state is what the replay can rebuild:** the match log's
      sessions, the world's vehicles and the wrecks credited from it. The
      server's scores and phase are not in the replay. The rules that keep
      them live in the server crate, which the client may not depend on.
    - **Checkpoints now compare the object hashes too**, in `replay verify`
      as in the viewer. The state hash alone missed damage that moves
      nothing. No hash changed, so no golden moved.

## Still to come

- **Report flow:** a player report carries the match id and a timestamp,
  and an admin opens the replay at that time (`--replay-at`).
