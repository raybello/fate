# Dev backend: SpacetimeDB locally

FATE-43. The meta-game store runs against a local SpacetimeDB standalone
server, pinned to **v2.19.0**. This is non-production use, which the BSL
allows (ADR 0010), and nothing here touches Maincloud.

```sh
tools/dev/spacetime.sh up        # fetch the release once, start the server, publish the conformance build
tools/dev/spacetime.sh test      # fate-meta-spacetime: conformance suite, privacy, budgets
tools/dev/spacetime.sh bindings  # regenerate crates/meta-spacetime/src/module_bindings
tools/dev/spacetime.sh down      # stop the server
```

## Where things live

| What | Where |
| --- | --- |
| The pinned CLI and standalone binaries | `~/.local/share/spacetime-2.19.0/` (`$SPACETIME_HOME`). One shared copy, downloaded once from the GitHub release, never per worktree. CI caches the same path. |
| Server state: JWT keys, CLI config, log, pid | `${TMPDIR:-/tmp}/fate-spacetime/` (`$SPACETIME_STATE`) |
| The server | `http://127.0.0.1:3010` (`$SPACETIME_PORT`), in memory, so a restart starts empty |
| The database | `fate-meta-test` (`$FATE_SPACETIME_DB`), republished with `--delete-data=always` on each `up` |
| The module build | `backend/spacetime/target/` (outside the workspace target) |

The script makes an ES256 key pair for the server's own login tokens.
The CLI's login to the local server is local only.

## What `up` publishes

`up` publishes the module with `--features conformance`, which adds:

- the conformance suite's fixture catalog and loot roller, so the starter
  kit and the drops exist;
- the dev calls: `DevAdvanceClock` for the claim checks and daily caps, and
  `DevCheckInvariants` for the 07a §6 audit invariants;
- open server registration, so the tests register their own ed25519 keys.

The production build (`cargo build --release --target wasm32-unknown-unknown`
in `backend/spacetime`) has none of these. It has no content either until
FATE-44 and FATE-45 land.

## The tests

`cargo test -p fate-meta-spacetime` skips its tests unless
`FATE_SPACETIME_URL` is set; `spacetime.sh test` sets it.

| Test | Checks |
| --- | --- |
| `spacetime_store_passes_the_conformance_suite` | every `fate_meta::conformance` case, then the audit invariants inside the module |
| `a_second_identity_sees_only_its_own_rows` | every `my_*` view shows only the caller's rows; every private table refuses a subscription |
| `budgets_with_200_and_500_items` | the call round trip with 200 items, and the first `my_items` subscription with 500 |

Each run uses fresh subjects, request ids and server ids, so you can run the
tests again without restarting the server.

## After changing the module

1. If you changed a table or a view, run `tools/dev/spacetime.sh bindings`
   and commit `crates/meta-spacetime/src/module_bindings`. CI fails if the
   bindings are stale.
2. Run `tools/dev/spacetime.sh up` to republish, then `test`.
