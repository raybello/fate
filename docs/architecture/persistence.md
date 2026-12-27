# Persistence

Everything persistent in Fate (accounts, items, perk rolls, materials, world
edit logs and, in Phase 3, matchmaking) goes through the `fate-meta` trait
([meta](meta.md), FATE-42; spec 07a §1). The SpacetimeDB module and its adapter (FATE-43; 07a
§2) implement that trait.

**Hosting.** The data runs on SpacetimeDB Maincloud (Pro plan), as three
databases: meta, world edit logs and matchmaking. CI and development run a
local `spacetime start`, pinned to v2.19.0. The licence reading, the costs per
1k MAU, the memory limits, the latency and the exit path to Postgres are in
[ADR 0010: SpacetimeDB licence and hosting](../adr/0010-spacetimedb-hosting.md).

```mermaid
flowchart LR
  game[fate-game / tools / servers] --> trait[fate-meta: MetaStore]
  trait --> mem[fate-meta-memory<br/>tests, sandbox, balance sim]
  trait --> stdb[fate-meta-spacetime<br/>FATE-43]
  trait -. exit path .-> pg[fate-meta-postgres<br/>if ever needed]
  stdb --> mc[(Maincloud<br/>meta · world logs · matchmaking)]
```

The schema, views and reducers are added here by FATE-43.
