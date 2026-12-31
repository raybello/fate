# World persistence

FATE-47, spec 07a §7: a solo world is saved as its seed plus, per chunk, a log of small edit records,
compacted now and then into an SDF snapshot. The code is `crates/world/src/persist.rs`, the numbers
are in `data/world_saves.ron`, and the web client's IndexedDB store is `crates/client-web/src/idb.rs`.

Only player worlds and settlements keep their edits. Activity maps reset every run (owner rule):
their stores refuse to append, and their `WorldData` neither quantises nor journals.

!!! info "Differences from Plane (FATE-47, spec 07a §7)"
    - **Local only, for now.** The stores are in memory (tests), on disk (desktop) and in IndexedDB
      (web). The backend's `fate-meta` (FATE-42) hosts the same calls, with snapshots in object
      storage behind signed URLs; a `RemoteWorldStore` over it is the server's part. Uploading
      every 10 s and MinIO in the dev stack come with it.
    - **The seam gained `chunks(world)`**, the chunks with edits or a snapshot, so a save opens
      without scanning the world. `fate-meta` added it in PR 77.
    - **Quantised on apply only in worlds that persist** (decided with Tiny). A saved edit is
      quantised (1/64 m, its rotation to about 0.005 rad), so a reloaded world matches the live
      one only if the live edit was quantised the same way before it applied. Activity maps and
      test scenes keep exact edits, so no golden replay changed.
    - **zstd at ruzstd's fastest level**, not level 9: the pure-Rust encoder gives the same bytes on
      every platform and in wasm. Typical snapshots are 296 B, against a 12 KB budget.
    - **Coarser LODs** replay the saved edits still in a log. Edits already compacted into a
      snapshot show at LOD 0, where colliders and nearby meshes are.
    - **A local store prunes at once** when it stores a snapshot; a server waits 24 h.
    - **Loading budget** (3 ms for a snapshot plus 256 edits) is met for shovel digs, 2.40 ms. The
      test session's heavier mix of fills, paint, smoothing and boxes takes 3.16 ms. Compaction at
      256 edits bounds it.

## The edit record

An edit is stored as 16 bytes, relative to the chunk whose log holds it. The bytes are opaque to a
server.

| Bytes | Field | Encoding |
| --- | --- | --- |
| 0–5 | Position from the chunk's corner | `i16` × 3, 1/64 m (±512 m) |
| 6–8 | Size | `u8` × 3, 1/16 m (to 15.9 m) |
| 9 | Brush and op | brush in bits 0–1 and 4–5: 0 sphere, 1 box, 2 capsule, 3 blade, and from FATE-133 4 cone, 5 stroke, 6 island; op (add, remove, smooth, paint) in bits 2–3 |
| 10 | Material | `u8` |
| 11–12 | Yaw | `u16`, [−π, π) |
| 13 | Pitch | `i8`, [−π/2, π/2] |
| 14 | Roll | `i8`, [−π, π] |
| 15 | Strength | `u8`, tool strength against material hardness, 255 = full (FATE-133; every older record holds 255) |

An edit goes into the log of every LOD 0 chunk its brush can change, with its position relative to
each. The chunk grid is a whole number of 1/64 m steps (16 m = 1,024 steps), so every copy decodes to
the same absolute edit, and each chunk loads on its own: its snapshot, then its own edits.

FATE-133's edits are all ordinary records. A crater is its bowl (or cavity) and rim mounds. A
detached island is removed by island records (brush 6), one per connected piece per chunk, each
stored in every chunk log that holds its seed sample, so a chunk that loads alone clears exactly
what the live world cleared ([Detached islands](world.md#detached-islands-and-bridges-fate-133)).
Island records are made only by the simulation; a server must refuse one from a client.

## The store

```rust
pub trait WorldStore {
    fn create_world(&mut self, seed: u64, gen_version: u32, kind: WorldKind, profile: WorldProfile) -> Result<WorldId, StoreError>;
    fn world(&mut self, id: &WorldId) -> Result<Option<WorldMeta>, StoreError>;
    fn chunks(&mut self, id: &WorldId) -> Result<Vec<ChunkKey>, StoreError>;
    fn append_edits(&mut self, id: &WorldId, chunk: ChunkKey, from_seq: u64, edits: &[EditRecord]) -> Result<Append, StoreError>;
    fn edits_since(&mut self, id: &WorldId, chunk: ChunkKey, from_seq: u64) -> Result<Vec<(u64, EditRecord)>, StoreError>;
    fn put_snapshot(&mut self, id: &WorldId, chunk: ChunkKey, upto_seq: u64, bytes: &[u8]) -> Result<(), StoreError>;
    fn snapshot(&mut self, id: &WorldId, chunk: ChunkKey) -> Result<Option<(u64, Vec<u8>)>, StoreError>;
    fn prune(&mut self, id: &WorldId, chunk: ChunkKey, upto_seq: u64) -> Result<(), StoreError>;
}
```

| Call | Local stores | `fate-meta` (later, through `RemoteWorldStore`) |
| --- | --- | --- |
| `create_world` | Assigns `local-<n>` | Assigns the server id. A local world that goes online takes it (`remap`) |
| `chunks` | Chunks with a log or a snapshot | `chunks(auth, world)` |
| `append_edits` | Refused for activity maps; `Conflict` unless `from_seq` is the next seq | Same, with `Locked` for activity maps |
| `edits_since` | Inclusive, after the newest snapshot | Inclusive, after the newest snapshot; returns `next_seq` |
| `put_snapshot` | Stores the FCHK bytes; `upto_seq` inclusive and below the next seq | Stores an object key; the bytes go to object storage |
| `prune` | Drops the edits at once | No-op: the server prunes 24 h after the snapshot |

Sequence numbers are per chunk and 0-based: a chunk's next seq is its number of edits, and an append
must start exactly there. On a conflict the journal fetches the other edits, folds them in and
tries again.

| Store | Where | Layout |
| --- | --- | --- |
| `MemoryWorldStore` | Tests, and the web cache | Worlds by id, chunks by coordinate |
| `FileWorldStore` | Desktop | `<world>/world.ron`; `<x>_<y>_<z>.log` (`"FEDL"`, format, base seq, records); `<x>_<y>_<z>.<upto>.fchk` (the newest snapshot). Writes go through a temporary file and a rename |
| `IdbWorldStore` | Web | IndexedDB `fate` version 2: `world_meta` (RON per world) and `world_chunks` (one record per chunk, `<world>/<x>_<y>_<z>`), read into a `MemoryWorldStore` before a scene starts and written through on every change |

## Journal, compaction and loading

```mermaid
flowchart LR
  E[Edit applied] -->|persistent world| Q[Quantised]
  Q --> P["Pending records, per chunk it touches"]
  P -->|"every 10 s or 64 edits"| A[append_edits]
  A -->|"over 256 since the snapshot"| S["put_snapshot (FCHK), then prune"]
  A -->|offline| P
  L[Open the world] --> C["chunks(world)"] --> X["snapshot + edits_since"] --> B["Build: snapshot or generator, saved edits, session edits"]
```

- **Journal.** `WorldData::apply` in a persistent world quantises the edit and queues its record in
  every chunk it touches. `tick_save` flushes when it is due; `save_now` flushes at once (autosave,
  quit). A chunk whose store call fails keeps its records, so an offline journal is sent once the
  store answers.
- **Compaction.** A chunk with more than 256 edits since its snapshot, and nothing pending, is
  built, encoded as an FCHK snapshot covering its edits, stored, and its log pruned. A snapshot
  taken mid-session already contains that session's edits, so the chunk remembers how many it
  folded in and does not apply them twice (smoothing is not idempotent).
- **Loading.** `SavedWorld::open` reads every chunk's snapshot and its edits since. A world keeps
  the generator version it was made with (`GEN_VERSION`, 2 since FATE-133's caves): an older world
  opens and generates its untouched chunks as that version did, so version 1 worlds have no caves.
  Only a world from a newer generator refuses to load, asking for a game update. A LOD 0
  chunk builds from its snapshot or the generator, then its saved edits, then this session's.

--8<-- "reference/generated/world-saves-rules.md"

A chunk's log is $L(n) = 13 + 16\,n$ bytes for $n$ records. Worked example: the 1,000-edit session in
the budget test writes $13 + 16 \times 1000 = 16{,}013$ bytes, a quarter of the 64 KB budget. A busy
chunk never holds more than one compaction limit plus one flush: $13 + 16 \times (256 + 64) = 5{,}133$
bytes, then its snapshot (2,283 B in the compaction test).

--8<-- "reference/generated/world-saves-chart.md"

## Tests

`cargo test --release -p fate-world --test persist`:

| Test | Checks | Result |
| --- | --- | --- |
| `a_record_is_16_bytes_and_round_trips` | 16 bytes; quantising twice changes nothing; the copy in a neighbour's log decodes to the same edit | pass |
| `a_dig_session_reloads_identically` (Test 1) | 2,000 scripted edits saved and the world reopened: every touched chunk's hash and the world hash match, memory and file stores | pass, 36 chunks |
| `compaction_keeps_the_world_identical` (Test 2) | 400 edits in one chunk compact into a snapshot (seq 0–399, 2,283 B), the log is pruned, and reloading matches, also with an edit after the snapshot | pass |
| `an_offline_journal_catches_up` (Test 3) | 375 records kept while offline, flushed when the store is back, and the reload matches | pass |
| `activity_maps_keep_no_edits_and_other_generators_refuse_to_load` | Activity appends refused; a newer generator version refuses to open | pass |
| `sequence_numbers_follow_the_seam` | Next seq, conflicts, inclusive `edits_since`, snapshot bounds, `chunks`, `remap` | pass |
| `craters_and_islands_survive_a_save` (`--test islands`, FATE-133) | A bridge blown at both ends in a persistent world: the crater records and the island records that drop the span save and reopen to the same terrain | pass |
| `a_version_1_save_opens_and_replays_without_caves` (`--test caves`, FATE-133) | A world saved by generator version 1 reopens on its own ground, without caves | pass |
| `the_budgets_hold` | Record 16 B; snapshots 296 B on average (max 870 B); 1,000 edits 16,013 B; snapshot plus 256 digs 2.40 ms | pass |
