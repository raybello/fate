# The dev stack

Every Phase 3 server on one machine, in Docker (FATE-65, spec 07b §11):
`docker-compose.dev.yml`, driven by `scripts/dev-stack.sh`.

```sh
scripts/dev-stack.sh up     # build the images and start the stack
scripts/dev-stack.sh test   # a bot match end to end, then down
scripts/dev-stack.sh down   # stop and drop every volume
```

```mermaid
flowchart LR
  subgraph images
    srv["fate-server image<br/>fate-server-activity · fate-server-world · fate-tools"]
    st["fate-spacetime image<br/>SpacetimeDB 2.19 + the Fate module"]
  end
  st --> stdb[("spacetimedb :3000<br/>database fate-meta")]
  s3[("s3 :9000 (SeaweedFS)<br/>bucket fate-replays")]
  init["keys-init<br/>dev server keys → register-server"] --> stdb
  s3init["s3-init<br/>bucket + 14-day rule"] --> s3
  orch["orchestrator<br/>fate-tools orchestrator"] --> stdb
  act["activity<br/>bot match"] -->|"replay PUT (SigV4)"| s3
  act -.->|"match result (with real players)"| stdb
  caddy["caddy :8443<br/>tls internal"] -->|"/meta/"| stdb
  caddy -->|"/play/ (COOP/COEP)"| web["web build (mounted)"]
```

## The services

| Service | Image | What it does |
| --- | --- | --- |
| `spacetimedb` | `tools/docker/spacetime.Dockerfile` | The pinned SpacetimeDB v2.19.0 standalone release, in memory, with the module's dev build published as `fate-meta`. The publisher's token goes to the `shared` volume |
| `s3` | `chrislusf/seaweedfs:4.59` | Object storage with the S3 API on `:9000` (access key `fate-dev`, secret `fate-dev-secret`, from `tools/dev/s3.json`) |
| `s3-init` | `amazon/aws-cli` | Makes the bucket `fate-replays` and its lifecycle rule: `replays/` objects expire after 14 days |
| `keys-init` | `tools/docker/server.Dockerfile` | Makes dev server keys in the `keys` volume, and registers activity server 1 and orchestrator 2 as the publisher |
| `orchestrator` | the server image | `fate-tools orchestrator` against `fate-meta`, starting activity servers in its container |
| `activity` | the server image | One activity server: a bot match of `activity.yard_skirmish` for `FATE_DEV_TICKS` ticks (1800), recorded as a match replay and uploaded at its end |
| `caddy` | `caddy:2.11` | HTTPS on `https://localhost:8443` with Caddy's local CA (`tls internal`): `/play/` serves the web build in `FATE_DEV_PLAY` with the isolation headers, and `/meta/` proxies SpacetimeDB |

Every key and password in the stack is a dev default.

## Replays (FATE-64)

At the end of a match, `fate-server-activity --record` uploads the match
replay to
`replays/{activity}/{yyyy-mm-dd}/{match_id}.fatereplay.zst` when
`FATE_S3_ENDPOINT` is set (with `FATE_S3_BUCKET`, `FATE_S3_ACCESS_KEY`,
`FATE_S3_SECRET_KEY` and optionally `FATE_S3_REGION`). The request is signed
with AWS Signature Version 4. A unit test checks the signer against AWS's
published example. URLs are path-style, so any S3 store works. The run
report's `replay_upload` says where the replay went, or why it didn't.

`scripts/dev-stack.sh test` runs the whole path:
1. the bot match records and uploads its replay;
2. the replay is read back from the bucket with the AWS CLI;
3. it is re-simulated with `fate-tools replay verify`;
4. the bucket's lifecycle rule is printed.

!!! warning "Differences from Plane (FATE-65, FATE-64)"
    - **SeaweedFS, not MinIO** (approved by the owner, 30 December 2026).
      SeaweedFS is Apache-2.0. MinIO's repositories were archived in 2026, and
      its images and binaries are no longer published, so they can't be
      pulled. The servers speak plain S3, so the store is one line in the
      compose file.
    - **The orchestrator's activity servers don't report or upload yet.** It
      starts them with the matchmaking flags only. The `activity` service runs
      the bot match directly, and bots have no accounts, so its match result
      isn't sent. Its replay is.
    - **No fate-auth image yet.** The dev identity provider (FATE-99) joins
      the stack once its branch is on main.
    - **The WebTransport certificates from Let's Encrypt are not here:**
      Caddy's local CA covers the dev stack.
