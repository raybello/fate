# Lag compensation

A shot hits what the shooter saw. The server judges each round against the
vehicles as they were at the shooter's view time, up to 200 ms back
(FATE-59, spec 07b §6). It owns every hit; the client shows a hit marker
only when `HitConfirm` arrives, and predicts only the muzzle flash and the
tracer.

```mermaid
sequenceDiagram
  participant C as Shooter's client
  participant S as Server
  Note over C: draws the target at view tick R (interpolated, FATE-58)
  C->>S: Input for tick T: aim point on the target, fire, view tick R
  Note over S: LagComp: rewind = clamp(R, T − 12, T), abuse guard
  S->>S: tick T: the round's first segment is judged against LagHistory[R]
  S->>S: tick T + k: segment k against LagHistory[R + k], until R + k reaches now
  S-->>C: HitConfirm (shooter), Damage (target and observers)
```

## How it works

- **The history.** `fate_game::lag_comp::LagHistory` (FATE-56) keeps every
  part pose of every tier-0 and tier-1 vehicle for the last 12 ticks. The
  hit boxes on those poses never change; they stay in
  `fate_game::weapons::Hitboxes`.
- **The view tick.** Each input packet carries the server tick the client
  was drawing when it sent its newest frame (`InputPacket::view_tick`), and
  the link's RTT. `fate_server_activity::lagcomp::LagComp` keeps each
  player's lag (the newest frame's tick minus the view tick). For tick $t$
  it rewinds to
  $$r = t - \min(\text{lag}, 12).$$
- **The rewind.** Before each step the server puts
  `fate_game::lag_comp::LagRewind` (shooter vehicle → $r$) in the world. A
  round fired that tick carries $r$. Each tick of its flight is judged
  against the history at $r$, then $r + 1$ and so on, until that catches up
  with now; from then on, against the vehicles as they are. Without the
  resource every round is judged as before, so solo play, the scenarios and
  the goldens are unchanged.

The view lag is about a whole RTT, plus a tick, plus the interpolation
delay. The client sends input half an RTT plus a tick ahead of the server,
and draws what arrived half an RTT ago, less 2 to 4 snapshot intervals. For
example, at 100 ms RTT the lag is $6 + 1 + 4 = 11$ ticks, inside the history.
At 200 ms it is 17 ticks, and the clamp judges the shot 12 ticks back. The
5 ticks the clamp leaves out are the target's motion that the shooter has to
lead.

## In replays

The server records each tick's rewinds in its match replay (format
[version 5](../specs/replay-format.md#version-5-lag-compensation-rewinds-fate-64)):
the shooter's slot and the history tick, after the clamp and the guard.
`replay verify`, the headless runner and the replay viewer put the same
`LagRewind` in the world before each tick, through
`fate_game::lag_comp::apply_rewinds`, and keep the same history after it.
`a_match_with_rewound_hits_replays_to_the_same_hashes` checks the strafe run
at 150 ms: it replays to every checkpoint with its rewinds, and stops
matching them without.

## Abuse guard

A client could claim an old view tick to shoot where a target was. The
lag an RTT explains is $\text{RTT} + 1 + 8$ ticks, 8 being the longest
interpolation delay. A lag more than 2 ticks beyond that for over 5 s cuts
that player's rewind to RTT/2 and logs a warning. An honest lag again lifts
the cut. Example: on a LAN (RTT 2 ms) 9 ticks are explained, so a client
claiming 12 for 5 s is cut to 0.

## Results

`crates/server-activity/tests/lagcomp.rs` uses the scene `test.lagcomp.strafe`:
- a pickup with a Heavy MG;
- a target pickup accelerating at full throttle across its line of fire,
  25 m out;
- snapshots of the target cross `sim_link` (2 % loss, jitter);
- the shooter's client interpolates them with `fate_net::interp` and aims
  1.8 m behind the target's root as drawn, near its tail;
- the server judges the rounds with the rewind and without it.

| RTT, jitter | View lag (max) | Hits with rewind | Hits without |
| --- | --- | --- | --- |
| 0 | 6 ticks | 20 / 20 (100 %) | 20 / 20 |
| 100 ± 10 ms | 11 ticks | 20 / 20 (100 %) | 8 / 20 (40 %) |
| 150 ± 15 ms | 14 ticks (clamped to 12) | 20 / 20 (100 %) | 7 / 20 (35 %) |
| 200 ± 20 ms | 17 ticks (clamped to 12) | 20 / 20 (100 %) | 6 / 20 (30 %) |

FATE-59's budget is 95 % or more of the shots that hit in the shooter's view
confirmed. No honest run trips the guard. At 0 ms the view still trails by
6 ticks (lead and interpolation delay), but the target is slow at that range
of the run, so both versions hit.

`cargo run --release -p fate-server-activity --example lagcomp_bench`, M-series Mac:

| Cost | Measured | Budget (FATE-59) |
| --- | --- | --- |
| Recording the history, 36 vehicles (`server.yard30`), per tick | 0.020 ms | 0.2 ms |
| A rewound hit test, per round | below noise: the strafe scene's step takes 465.8 µs with the rewind and 466.0 µs without, over 54 rounds | 20 µs |

The rewind costs little because it reuses the tick's target list: each
rewound tick only re-poses the parts that a history frame holds.

!!! warning "Differences from Plane (07b §6, FATE-59)"
    - **The rewind follows the round, not only its first tick.** Rounds fly
      at 900 m/s, 15 m a tick, so a first-tick-only rewind would cover
      targets within 15 m. Each tick of flight is judged at the shooter's
      view time plus the ticks flown, which is what the shooter sees the
      round do, until that reaches now.
    - **The view tick goes per input packet, not per InputFrame.** The lag
      changes slowly, and `InputFrame` (the replay format) stays as it is.
      Match replays record the rewinds beside the inputs instead (format
      version 5, FATE-64).
    - **The guard's plausible lag is a whole RTT** (plus a tick plus the
      longest interpolation delay), since the client both leads and trails
      by half an RTT.
    - Drones (`Hitbox` targets) are judged as they are now.
