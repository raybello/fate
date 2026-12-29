# Servers

!!! abstract "Status"
    [`fate-server-activity`](server-activity.md) runs a match for bot players in its own process
    (FATE-56). `fate-server-world` is still a crate skeleton (Phase 4).

**Role:** `server-activity` hosts instanced activities of 10 to 30 players at 60 Hz; `server-world` hosts a shared open world. Neither links render, audio or ui.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

## One tick loop

`fate_game::sim_host::SimHost` builds a scenario and steps it from player
inputs, one fixed tick at a time, with no client crate and no clock
(FATE-157). `fate-sim-run` and the activity server both use it, so a server's
input log replays through the code that produced it. The clients record hashes
with the same `tick_hash`.

```mermaid
flowchart LR
  log["replay or script"] --> run["fate-sim-run"]
  pkt["player InputFrames"] --> srv["server-activity"]
  run --> host["SimHost::step(inputs)"]
  srv --> host
  host --> app["App: one 60 Hz tick"]
  app --> hash["tick_hash"]
  cli["client input recorder"] --> hash
```
