# Headless runner

!!! abstract "Status"
    `fate-sim-run` is a skeleton; FATE-16 builds it out. The interface below is
    the spec ([Phase 0 §6](../specs/phase0.md)).

```text
fate-sim-run --scenario <id> [--seed N] [--ticks N] [--record out.fatereplay]
             [--replay in.fatereplay] [--hash-every 60] [--report json|text]
             [--check golden.hashes]
```

```mermaid
flowchart LR
  scenario["scenario id + seed"] --> run["fate-sim-run<br/>fixed 60 Hz, no window"]
  replay[(".fatereplay<br/>inputs per tick")] --> run
  run --> hashes["state hash every 60 ticks"]
  run --> report["report.json<br/>step time p50/p95/p99, memory"]
  hashes --> golden{"matches<br/>tests/golden/*.hashes?"}
  golden -- no --> fail["CI fails, first diverging tick printed"]
  golden -- yes --> pass["CI passes"]
```

Phase 0 scenarios: `bench.vehicles30`, `smoke.drop` and `smoke.pickup1`.
