# Phase 3: multiplayer MVP

Phase 3 runs 30 players in one activity at 60 Hz, in the browser and on
desktop (Plane page 07b). This page is the repo copy of the spec, and it is
canonical for each part once that part lands. Each section lists where it
differs from Plane.

## Packaging and web deployment (FATE-65)

The web build is hosted on Cloudflare (Workers static assets) at `/play/`
(<https://fate.raymondbello11.workers.dev/play/>), with the COOP/COEP headers from
`tools/deploy/web/_headers`, so `SharedArrayBuffer` works for the threaded
build and the browser network worker from the first load. GitHub Pages keeps
a copy as the fallback, isolated by a service worker (`coi.js`,
`coi-sw.js`). CI's `web isolation and sign-in (headless Chrome)` job checks both kinds of
host on every code PR. The docs workflow checks each Cloudflare deploy and
the GitHub Pages copy. See [ADR 0014](../adr/0014-web-hosting.md) for the
measurements: cold load to the title menu at 50 Mbps in a median 2.08 s
against the 5 s budget, and the core wasm at 4.65 MB brotli against 8 MB.

!!! warning "Differences from Plane (07b §11)"
    - **The headers cover `/play/` only:** the docs pages load KaTeX and
      Vega from a CDN, which `require-corp` would block.
    - **On the web `fate.pak` is an index plus content-hashed volumes of
      about 256 KB,** since Cloudflare's static assets ignore range requests
      and cap files at 25 MiB. The client reads by range where the host
      supports it; the desktop pack is one file. Approved by Tiny,
      2026-12-30. See [Asset pack](asset-pack.md).
    - **No brotli precompression:** Cloudflare compresses with brotli itself.
    - **COEP is `require-corp`, as Plane says,** and not `credentialless`.
      Safari does not support `credentialless`, and every asset is
      same-origin anyway.
    - **The host is a Cloudflare Worker serving static assets,** not
      Cloudflare Pages or our own Caddy. A Worker sets the headers per path
      and serves every asset from the same origin
      ([ADR 0014](../adr/0014-web-hosting.md)).
    - **The wasm budget is 7.2 MB gzip, checked in CI** (`wasm_gz_mb` in
      `perf-budgets.toml`, the `wasm` job), not 07b's 8 MB brotli. CI
      measures gzip, which is larger than brotli: the core wasm was 4.65 MB
      brotli against the 8 MB menu budget when ADR 0014 measured it. The
      lobby's SpacetimeDB client is a second wasm module, loaded only for
      online play and not counted here.
    - **The [dev stack](../guides/dev-stack.md) uses SeaweedFS**
      (Apache-2.0) as the S3-compatible store instead of
      MinIO, approved by the owner on 30 December 2026: MinIO's images and
      binaries are no longer published.

## Account sign-in (FATE-99)

Players start anonymous: a SpacetimeDB identity and its token. Then they set
a display name, and can link an identity provider to recover the account
on another device. [Accounts and sign-in](../architecture/auth.md) has the
calls and tables, and [ADR 0016](../adr/0016-sign-in.md) the design.

!!! warning "Differences from Plane (FATE-99, 07b §13)"
    - **There is no `fate-auth` verifier service.** SpacetimeDB checks
      OIDC id_tokens itself and passes the issuer and subject to the
      module, so `link` happens in the module. `fate-auth` is only the dev
      provider.
    - **The link's proof is a 16-byte secret the client makes**, sent first
      over the anonymous connection, then with the provider's id_token. It
      replaces Plane's `link_oidc(issuer, subject, proof)` signed by a
      server key.
    - **`Credential::Token` carries both** the anonymous token and an
      id_token. `Credential::Oidc { issuer, subject }` is only the memory
      store's stand-in for a checked token. Plane has
      `Credential::Anonymous(token)` and `Oidc { issuer, subject }`.
    - **The provider is Auth0's free tier, passwordless email,** chosen
      by the owner on 31 December 2026. The code reads it from the
      `FATE_OIDC_*` repository variables; the tenant waits for the owner
      ([Sign-in provider](../guides/sign-in-provider.md)).

## Netcode architecture (FATE-54 to FATE-59)

```mermaid
flowchart LR
  subgraph client["Client (browser or desktop)"]
    inp["InputFrame<br/>every tick"] --> pred["predict own vehicle<br/>(FATE-57)"]
    views["snapshot views<br/>ring of 36"] --> interp["interpolate the others<br/>(FATE-58)"]
    views --> recon["reconcile own vehicle"]
    recon --> pred
  end
  subgraph server["Activity server (FATE-56)"]
    queue["input queue<br/>per player, by tick"] --> sim["authoritative sim<br/>60 Hz, 4 substeps"]
    sim --> rep["replicated view<br/>(FATE-157, NetId order)"]
    rep --> q["quantise once<br/>per tick"]
    q --> enc["per-client encoder<br/>priority, detail, delta"]
    sim --> lag["hitbox history<br/>200 ms (FATE-59)"]
  end
  inp -->|"datagram: Input, last 8 frames, 60 Hz"| queue
  enc -->|"datagram: Snapshot, 30 Hz"| views
  enc -->|"datagram: OwnVehicleState, 15 Hz"| recon
```

| Topic | Rule |
| --- | --- |
| Tick | Server and clients share one tick number, at 60 Hz. The client runs ahead by about RTT/2 plus one tick, slewed by up to ±2 % from `TimeSync` (FATE-57). |
| Authority | The server decides everything that carries over: hits, damage, part loss, cargo, pickups, scores and wrecks. Clients predict only their own vehicle. |
| Client sends | `InputFrame` only, losslessly, 8 per packet (each frame goes out 8 times), at 60 Hz. Never a pose, a projectile direction or a muzzle pose: the server re-derives aim from the aim point (ADR 0011). Plus `Ping`. |
| Server sends | `Snapshot` at 30 Hz (even ticks), `OwnVehicleState` at 15 Hz to its driver, `TimeSync` answering each ping, and reliable events on the control stream. |
| Interest | Every object within 2 km is in a client's snapshot. Its record detail follows the sim LOD tiers by distance from the client: full (pose, velocities, wheels, engine, parts) within 150 m, chassis (pose and velocities) to 600 m, pose only beyond. Your own vehicle is always full. |
| Priority | Every tick each object adds $w_{class} \cdot \frac{1}{1 + d/50} \cdot (1 + \lvert v \rvert / 20)$. Records go in by priority until the datagram is full, and those sent reset to 0. Your own vehicle and your target go first. |
| Deltas | Against the newest snapshot the client has acked whole, out of the last 32 per client. Only changed fields go, after a changed bit. With nothing acked for 1 s, a full snapshot goes, in up to 3 datagrams. |
| Quantisation | Per field, from `data/net.ron`: see [net protocol](../architecture/net-protocol.md#quantisation). |
| Versioning | `Join` carries `protocol_version` and `build_hash` (version plus a hash of `data/net.ron`). On a mismatch the server sends `Kick(VersionMismatch)`. |

### Bandwidth per client, 30 players

| Stream | Rate | Bytes each | KB/s |
| --- | --- | --- | --- |
| Snapshot, 30 vehicles at tier 1, steady | 30 Hz | about 1,090 (one datagram) | 33 |
| OwnVehicleState, about 10 bodies | 15 Hz | about 540 | 8 |
| TimeSync | 1 Hz | 25 | 0 |
| **Down** | | | **about 41** |
| Input, 8 frames | 60 Hz | about 70 | 4 |

The server sends about 1.2 MB/s for 30 clients, which is 07b §12's limit.
OwnVehicleState is the slack: FATE-57 can send it only after a
misprediction.

### How the rest of Phase 3 uses it

```mermaid
sequenceDiagram
  participant C as Client
  participant S as Server
  C->>S: Input(first_tick T−7, frames T−7..T), header acks snapshots
  Note over S: queue by tick; a missing tick repeats the last frame
  S->>C: Snapshot(tick S, baseline B): delta of the own vehicle and the others
  Note over C: decode against view B, keep view S, ack it in the next Input
  S->>C: OwnVehicleState(tick S), exact
  Note over C: FATE-57: compare predicted chassis at S, reset and re-run S+1..now if off
  Note over C: FATE-58: draw the others 2.5 snapshots back from the views
  C->>S: Input with fire, render tick estimate (FATE-59)
  Note over S: rewind hitboxes to that tick, at most 200 ms
```

- **Prediction (FATE-57)** reads the own vehicle's record from each view (full
  detail, 1 mm) to detect a misprediction, and resets from `OwnVehicleState`,
  which is exact.
- **Interpolation (FATE-58)** reads `ClientConn::view(tick)` for the two
  snapshots around the render time. Records carry velocities for Hermite
  curves, plus wheel spin, steer and compression for the local wobble.
- **Lag compensation (FATE-59)** needs the client's render tick estimate in
  the fire input. That is a new field in `C2S::Input` with a protocol version
  bump, added in FATE-59.

!!! warning "Differences from Plane (07b §1)"
    - **Rotation uses 12-bit components, 38 bits in all, not 10 (32 bits).**
      With 10 bits smallest three errs up to 0.24°, but 07b asks for 0.1° or
      less. With 12 bits the worst case is 0.06°.
    - **`InputFrame` goes out losslessly** as `fate_core::InputFrame`, not as
      07b's compact frame with 12-bit aim angles: the server must simulate
      exactly what the client predicted. It still averages about 7 bytes a
      frame (6.9 when driving).
    - **Far positions are 14 bits per axis at 4 mm,** the same ±32 m range as
      the 16-bit 1 mm lane, instead of 16 bits at 4 mm.
    - **`TimeSync` also echoes the ping's `client_time_us`,** so one message
      gives the RTT.
    - **`OwnVehicleState` sends raw f32 bodies** plus the sim's drivetrain
      words, so a reset is exact.
    - **Suspension compression is in metres** over 0 to 0.5 m, because the
      replicated view (FATE-157) reports metres.
    - The tier-2 record is chassis only (pose and velocities), as Tiny asked;
      wheels and parts go only within 150 m.

## Transport (FATE-55)

WebTransport over QUIC (wtransport on the server and desktop) on `/play`,
with a WebSocket fallback on `/play-ws` after 3 s. See
[transport](../architecture/transport.md) for the channels, link stats and
loopback numbers, and [dev certificates](../guides/dev-certs.md) for the
pinned dev certificate.

!!! warning "Differences from Plane (07b §2)"
    - **The WebSocket listener is plain `ws://`**, not WSS. TLS ends at the
      proxy in front of the server in production (FATE-65), and browsers
      accept `ws://localhost` in dev.
      For hosted playtests that proxy is a Cloudflare Tunnel and Caddy
      ([ADR 0018](../adr/0018-playtest-public-access.md)), so browser
      testers outside the host's network play over WSS, not WebTransport.
    - **QUIC starts at a 1,280-byte UDP payload** rather than quinn's 1,200,
      so a full 1,200-byte fate-net datagram fits from the first packet.
    - **The browser's network worker is JavaScript** (`net-worker.js`)
      calling the WebTransport API directly, not web-sys's bindings, which
      need `--cfg web_sys_unstable_apis` for the whole wasm build. The wasm
      side reads and writes the worker's SharedArrayBuffer rings.
    - The browser test covers headless Chrome by script and Safari 26.6 by
      hand. Firefox is still to check.
## Prediction (FATE-57)

The client predicts its own vehicle and corrects it from the server: see
[prediction](../architecture/prediction.md) and
[ADR 0013](../adr/0013-prediction-world.md). The numbers are in
`data/prediction.ron`, which is not part of the wire format.

!!! warning "Differences from Plane (07b §4)"
    - **A snapshot only detects a misprediction; `OwnVehicleState` corrects
      it.** The reset needs the exact state, which arrives at 15 Hz, so a
      snapshot that disagrees marks the prediction, and the next own state
      at or after that tick corrects it.
    - **The clock lead adds a jitter margin** of two RTT deviations to 07b's
      RTT/2 plus a tick, and the clock jumps on joining and when more than
      30 ticks off, rather than only slewing.

## Interpolation (FATE-58)

Remote vehicles are drawn 2 to 4 snapshot intervals in the past, along
Hermite curves, with a local body lean and loose-part swing: see
[interpolation](../architecture/interpolation.md). Tier-3 records (beyond
600 m) go on one snapshot in three (`every_snapshots: 3` in `data/net.ron`).

## Lag compensation (FATE-59)

The server judges each round against the vehicles as the shooter saw them,
up to 200 ms back: see [lag compensation](../architecture/lag-compensation.md).

## Activity server (FATE-56)

One process hosts one match at a fixed 60 Hz on its own thread. It takes
each player's input for the tick (or repeats the last one), steps the sim,
scores the rules, sends snapshots on even ticks, and keeps a 200 ms hit
history. See [Activity server](../architecture/server-activity.md) and
[Run an activity server](../guides/run-server.md).

!!! warning "Differences from Plane (07b §3)"
    - **The command line is** `fate-server-activity --activity <id>
      [--match-id N --orchestrator-key HEX --players N] [--metrics ADDR]`.
      There is no `--key` or `--meta-url`: the orchestrator registers the
      instance and signs the join tokens, so the server needs no store
      connection to start. The network listener (`--listen`) comes with
      #240.
    - **Warmup is the `Countdown` phase** (`countdown_s` per activity,
      10 s), with every vehicle held still. The lobby waits `join_wait_s`
      (60 s) or until every slot is filled.
    - **A vehicle whose player does not come back is parked, not removed,**
      so the replay of inputs reproduces the match.
    - **LOD tiers are decided every tick,** with a 1 s dwell and 10 m
      hysteresis, and part bodies below tier 1 are disabled and kept rather
      than pooled ([LOD tiers](lod-tiers.md)).
    - **Snapshots are built off the simulation thread,** on the job pool:
      one job quantises the world, then one job per client encodes. The tick
      does not wait for them.
    - **No tokio in the simulation:** the transport's tokio runtime lives
      behind the `Link` trait, and the sim thread never blocks on it.

## Matchmaking and join tokens (FATE-60)

Players queue with one vehicle. The orchestrator claims a match, starts a
server and hands each player a signed join token. See
[Matchmaking](../architecture/matchmaking.md), which also has the command to
run one.

!!! warning "Differences from Plane (07b §7)"
    - **One orchestrator starts servers on its own machine only,** and picks
      a machine by servers running against its cores (one core each, one
      spare), not by CPU load.
    - **The orchestrator registers the instance,** not the server.
    - **The token also names the team,** and `match_queue` has no region.
    - **The token carries the whole vehicle,** parts, wear and weapons, and
      the server builds it in the player's slot
      ([details](../architecture/matchmaking.md#the-vehicle-a-player-brings)).

## Match results and replays (FATE-61, FATE-64)

The server signs, spools and delivers the match report, and the store checks
it, rolls the loot and moves mmr: see
[Match results](../architecture/match-results.md). Recorded matches
(`--record`) carry a match log with checkpoints, which `fate-tools replay
verify` re-simulates and compares, and they can upload to object storage: see
[Match replays](../guides/replays.md) and
[ADR 0017](../adr/0017-match-replays.md).

## MVP activities (FATE-62, FATE-63)

**Quarry Rush** is on main: rules from `data/activities/quarry_rush.ron`,
the quarry scene with bots, and the server's `QuarryRules`. Its page,
[Quarry Rush](../design/activities/quarry-rush.md), has its own
"Differences from Plane" box (ore units in a bed, the 10 kg unit, the 5 s
respawn, the vein count).

**Scrapyard Brawl** is on main too: 6 against 6 on the activity server, with
teams drafted by mmr. Its page,
[Scrapyard Brawl](../design/activities/scrapyard-brawl.md), has its
"Differences from Plane" box (stock armed pickups instead of your own
vehicle, one objective zone, no scoreboard on the client yet).

## Load test and cost (FATE-66, FATE-67)

[Phase 3 load](../perf/phase-3-load.md) has the measurements, and
[Load testing](../guides/load-testing.md) how to run them.

!!! warning "Differences from Plane (07b §12)"
    - **The bots run in the server's own process** (`--bots`, through the
      `Link` trait), not as a `fate-tools bot-swarm` of networked clients.
      Bandwidth is measured instead by the mixed match of real desktop and
      browser players (`scripts/mixed-match.mjs`).
    - **The nightly load test runs on GitHub's hosted Linux,** whose CPU is
      the same generation as the cloud class priced for the cost report.
      The reference machine and its ADR are still to choose.
    - **The 1-hour soak runs three servers:** `server.yard30` as a free
      run with 30 bots (the yard of `activity.yard_skirmish`, whose match
      ends after 10 minutes), and Scrapyard Brawl and Quarry Rush with a bot
      in each of their 12 slots, match after match in one process
      (`--rematch`), since their scenes hold 12 (`scripts/ci/activity-soak.sh`).
      The nightly load test hosts the same three.

