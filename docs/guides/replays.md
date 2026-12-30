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

An activity writes a **match replay** (format version 4, or 6 when the
activity's scene runs on the match clock, as Quarry Rush does). It holds:
- every tick's applied inputs for all players, and the terrain events;
- joins and leaves (slot, account, tick);
- when play started, with how many players, and when it ended (version 6);
- a checkpoint every 60 ticks: the state hash, and one hash per replicated
  object.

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

It re-simulates headless and compares each checkpoint. At the first one
that differs it stops and exits 1, naming the objects whose hashes changed:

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

## Still to come

- **Viewer:** `fate-tools replay view` will use the native renderer with a
  free camera, a timeline scrubber and player picking.
- **Report flow:** a player report carries the match id and a timestamp,
  and an admin opens the replay at that time.
