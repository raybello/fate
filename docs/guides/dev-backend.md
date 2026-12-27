# Dev backend: SpacetimeDB locally

FATE-43. The meta-game store runs against a local SpacetimeDB standalone
server, pinned to **v2.19.0**. This is non-production use, which the BSL
allows (ADR 0010), and nothing here touches Maincloud.

```sh
tools/dev/spacetime.sh up        # fetch the release once, start the server, publish the dev and production builds
tools/dev/spacetime.sh test      # fate-meta-spacetime: conformance suite, privacy, security, budgets
tools/dev/spacetime.sh bindings  # regenerate crates/meta-spacetime/src/module_bindings
tools/dev/spacetime.sh down      # stop the server
```

## Where things live

| What | Where |
| --- | --- |
| The pinned CLI and standalone binaries | `~/.local/share/spacetime-2.19.0/` (`$SPACETIME_HOME`). One shared copy, downloaded once from the GitHub release, never per worktree. CI caches the same path. |
| Server state: JWT keys, CLI config, log, pid | `${TMPDIR:-/tmp}/fate-spacetime/` (`$SPACETIME_STATE`) |
| The server | `http://127.0.0.1:3010` (`$SPACETIME_PORT`), in memory, so a restart starts empty |
| The databases | `fate-meta-test` (dev build, `$FATE_SPACETIME_DB`) and `fate-meta-prod` (production build, `$FATE_SPACETIME_PROD_DB`), republished with `--delete-data=always` on each `up` |
| The module build | `backend/spacetime/target/` (outside the workspace target) |

The script makes an ES256 key pair for the server's own login tokens.
The CLI's login to the local server is local only.

## What `up` publishes

`up` publishes two databases to the local server.

**`fate-meta-test`** is the dev build (`--features conformance`). It adds:

- the conformance suite's fixture catalog and loot roller, so the starter
  kit and the drops exist;
- the dev calls: `DevAdvanceClock` for the claim checks and daily caps, and
  `DevCheckInvariants` for the 07a §6 audit invariants. Both answer only the
  publisher.

**`fate-meta-prod`** is the production build: no dev calls and no fixtures.
It has no content either until FATE-44 and FATE-45 land. The security test
checks that it refuses strangers.

`register_server` answers only the publisher in both builds. `test` passes
the local CLI login's token (from `$SPACETIME_STATE/cli.toml`) to the tests
as `FATE_SPACETIME_OWNER_TOKEN`, so they can register their keys.

## Publishing anywhere else

```sh
tools/dev/spacetime.sh publish <server> <database>
```

This is the only supported path off localhost. It always builds the
production module, publishes that wasm, and then fails if the database's
`build_info` reports `dev_build`. Never publish `backend/spacetime` with
`--features conformance` or `dev` by hand. There is no Maincloud account yet:
the owner creates it for Phase 3 (ADR 0010).

## The tests

`cargo test -p fate-meta-spacetime` skips its tests unless
`FATE_SPACETIME_URL` is set; `spacetime.sh test` sets it.

| Test | Checks |
| --- | --- |
| `spacetime_store_passes_the_conformance_suite` | every `fate_meta::conformance` case, then the audit invariants inside the module |
| `a_second_identity_sees_only_its_own_rows` | every `my_*` view shows only the caller's rows; every private table refuses a subscription |
| `budgets_with_200_and_500_items` | the call round trip with 200 items, and the first `my_items` subscription with 500 |
| `production_build_refuses_non_owners` | on the production build, a stranger's `register_server` and dev calls are refused, the publisher can register a key but not use dev calls; on the dev build, a stranger can do neither |

Each run uses fresh subjects, request ids and server ids, so you can run the
tests again without restarting the server.

## After changing the module

1. If you changed a table or a view, run `tools/dev/spacetime.sh bindings`
   and commit `crates/meta-spacetime/src/module_bindings`. CI fails if the
   bindings are stale.
2. Run `tools/dev/spacetime.sh up` to republish, then `test`.
