# Continuous integration

CI is GitHub Actions, in `.github/workflows/ci.yml`. It runs on every pull
request and on every push to `main`. A newer push to a PR cancels that PR's
older run, and a newer push to `main` cancels the `main` run in progress
([Cancelled runs](#cancelled-runs-on-main)). The macOS build and tests are in their own workflow,
`.github/workflows/macos.yml`, which does **not** run on pull requests (see
[macOS](#macos)).

## Jobs

FATE-145 folded the run into fewer, bigger jobs: eight heavy ones (lint, three test shards, wasm,
linux-release, spacetime, native windows), the `changes` job, and tiny jobs that keep each
required check's name.

```mermaid
flowchart LR
  trigger["push to main, pull request,<br/>weekly run"] --> changes["changes<br/>(FATE-144)"]
  changes --> lint["lint<br/>fmt, clippy, docs-gen --check,<br/>assets, credits"]
  changes --> st["spacetime"]
  changes --> shards["test shard 1/3, 2/3, 3/3<br/>(doc tests in 2/3,<br/>release acceptance in 3/3)"]
  changes --> wasm["wasm<br/>client-web, wasm32 tests,<br/>package, size report<br/>+ wasm-threads group"]
  changes --> lr["linux-release<br/>one release build, then<br/>native, golden, visual,<br/>physics-bench, perf"]
  changes --> win["native (windows-latest)"]
  wasm -. "fate-client-web artefact" .-> lr
  shards --> test["test (ubuntu-latest)"]
  wasm --> wt["wasm-threads (optional)"]
  lr --> nu["native (ubuntu-latest)"]
  lr --> golden["golden"]
  lr --> visual["visual"]
  lr --> pb["physics-bench"]
  lr --> perf["perf"]
```

Each group inside a bigger job reports as its own check through a tiny job that keeps the old name. The tiny job reads the group's outcome from a job output, and fails if the
group failed, was skipped or was cancelled. A group runs when the builds it needs succeeded,
whatever the other groups did, and never fails its job, so one broken check does not hide the
others.

| Job | Runners | What it does |
| --- | --- | --- |
| `changes` | GitHub | Classifies a pull request's files; everything below skips on a documentation-only PR ([below](#documentation-only-pull-requests-fate-144)) |
| `lint` | RBPC when in `RBPC_JOBS`, else the Macs when in `MAC_JOBS` | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, clippy on the wasm32 client, `fate-tools docs-gen --check`, `asset-check --all` and `credits-check` |
| `spacetime` | GitHub | The SpacetimeDB module (`backend/spacetime`) and the `fate-meta-spacetime` adapter against a local standalone server, pinned to v2.19.0 (FATE-43) |
| `test shard 1/3` to `3/3` | RBPC or the Macs by the key `test-shard`, else GitHub | The workspace tests in three shards (`cargo nextest run --partition count:i/3`), dependencies optimised (`opt-level=2`) in CI only. Shard 2 also runs the doc tests, which nextest skips; shard 3 release vehicle acceptance, including the full range-estimate drive to depletion (FATE-147) |
| `test (ubuntu-latest)` | GitHub | The required check: passes when every shard passed |
| `wasm` | RBPC when in `RBPC_JOBS`, else the Macs when in `MAC_JOBS` | `fate-client-web` for `wasm32-unknown-unknown` (`wasm-release`), the wasm32 cross-platform tests in Node, `wasm-bindgen`, the packaged playtest page and the gzip size report; uploads `dist/web` as `fate-client-web` (7 days), a runnable page (`scripts/devserve.py --dir <dir>`). Then the wasm-threads group (ADR 0003): the four threads and SIMD spike variants on the pinned nightly with `-Z build-std`, built under the runner's temp dir so the cache stays small, uploaded as `fate-threads-spike`; the `wasm-threads` check, which is not required |
| `linux-release` | GitHub | One release build of `fate-client-native`, the servers and `fate-tools`, then: `native (ubuntu-latest)` (that build); `golden` (`scripts/ci/golden.sh` replays `tests/golden/*.fatereplay`, and Mission 1's autoplay in release; a mismatch needs owner review); `visual` (one headless frame per key scene on lavapipe against `tests/visual/`, artefact `visual`, 14 days; [Visual check](#visual-check)); `physics-bench` (`scripts/ci/physics-bench.sh`: `bench.vehicles30` natively and on wasm32, artefact `physics-bench`, 30 days; [Physics benchmark](../specs/physics-benchmark.md)); `perf` (`scripts/ci/perf.sh` against `perf-budgets.toml`, with the wasm build the `wasm` job uploads, waited for by `scripts/ci/wait-artifact.sh`; stores `perf-result`, 90 days) |
| `native (windows-latest)` | GitHub (Windows) | Release build of `fate-client-native`, `fate-server-activity` and `fate-server-world`. macOS is in `macos.yml`, below |
| `native (ubuntu-latest)`, `golden`, `visual`, `perf`, `physics-bench`, `wasm-threads` | GitHub | The checks of the groups above: a few seconds each |

**Before and after (a full PR run):**

| | Before FATE-145 | After |
| --- | --- | --- |
| Jobs | 15: lint, 4 test shards and their check, wasm, wasm-threads, 2 native, spacetime, physics-bench, golden, visual, perf | 8 heavy (lint, 3 test shards, wasm, linux-release, spacetime, native windows), `changes`, and 7 tiny checks of a few seconds |
| Job time, warm (summed) | about 100 min | less: the release build and four runner set-ups are no longer repeated (measured in the FATE-145 PR) |
| Longest job, warm | perf, 12 to 16 min after wasm's 3.5 | linux-release (measured in the FATE-145 PR) |

GitHub's free plan runs about 20 jobs at once. A run used to need 15 runners for most of its time,
so barely one run had room. Now it holds 8 GitHub runners at most, 6 with lint and wasm on RBPC, and
the tiny jobs only briefly, so two or three PR runs fit at once.

### Documentation-only pull requests (FATE-144)

The `changes` job runs first and classifies what a pull request touched
(`scripts/ci/changes.sh`, reading the PR's file list from the GitHub API).
A PR that changed only documentation skips the expensive jobs:

| Changed | Counts as | CI |
| --- | --- | --- |
| `docs/**`, `mkdocs.yml` | documentation | |
| `*.md` outside `assets/` and `data/` | documentation | |
| Anything else: code, `data/**`, `assets/**` (their `.md` credit and prompt files too), `Cargo.*`, `scripts/`, `.github/` | code | every job runs, as before |

```mermaid
flowchart LR
  pr["pull request"] --> changes["changes<br/>scripts/ci/changes.sh"]
  changes -->|"documentation only"| skip["lint, test shards, wasm, linux-release,<br/>native (windows-latest):<br/>skipped (reported as success)<br/>the group checks and test (ubuntu-latest): pass"]
  changes -->|"code"| all["every job runs"]
  main["push to main, weekly run"] --> all
```

- **Branch protection is unchanged.** A job skipped by its `if` reports as a success, so the
  required checks pass. The checks that are groups of a bigger job (`native (ubuntu-latest)`,
  `golden`, `visual`, `perf`) pass on a documentation-only PR. A skipped matrix job
  reports under its unexpanded name (`test shard ${{ matrix.shard }}`), so only the test shards,
  whose names nothing requires, are a matrix.
- **A broken classification never skips anything.** A failed file lookup, or an empty list,
  counts as code. If the `changes` job itself fails, the required `test (ubuntu-latest)` fails
  with it.
- **Main and the weekly run always run everything**, so a documentation change that did break
  something (a doc test, a generated file) is still caught there.
- The `Docs` workflow (`docs build`) runs on every PR as before.

The weekly Soak workflow also runs the five-minute empty-cell endurance check and ten release-only vehicle, terrain and Mission 2 regression binaries. The PR test shards cover the short empty-cell check and the full range-estimate drive.

## Runners: GitHub-hosted, RBPC and the Macs (FATE-145)

Every job runs on GitHub's hosted runners (`ubuntu-latest`, `windows-latest`, `macos-latest`)
except the **routable** ones, which can go to one of the owner's two self-hosted pools:

| Pool | Runners | Labels | Turned on by | Jobs it may take |
| --- | --- | --- | --- | --- |
| RBPC | `rbpc-wsl-1` on the owner's Windows PC (Linux in WSL, 12 threads, one job at a time) | `self-hosted, linux, x64, rbpc` | `USE_RBPC = "true"` | the keys in `RBPC_JOBS` |
| Mac | `macmini-1`, `macmini-2` (the Mac mini) and `macpro-1` (the owner's Mac) | `self-hosted, macOS, ARM64, fate-mac` | `USE_MAC = "true"` | the keys in `MAC_JOBS` |
| GitHub | hosted | `ubuntu-latest`, `windows-latest`, `macos-latest` | always | everything else |

### The order rule

For each routable job, `runs-on` picks, in order:

1. **RBPC**, when `USE_RBPC` is `"true"` and the job's key is in `RBPC_JOBS`;
2. otherwise **the Mac pool**, when `USE_MAC` is `"true"` and the key is in `MAC_JOBS`;
3. otherwise **GitHub's hosted runner**.

```mermaid
flowchart TD
  job["routable job (key k)"] --> same{"this repository's own code?<br/>(push, schedule, manual,<br/>or a same-repo PR)"}
  same -- "no: a fork's PR" --> hosted["GitHub-hosted"]
  same -- yes --> rbpc{"USE_RBPC == true<br/>and k in RBPC_JOBS?"}
  rbpc -- yes --> pc["RBPC<br/>self-hosted, linux, x64, rbpc"]
  rbpc -- no --> mac{"USE_MAC == true<br/>and k in MAC_JOBS?"}
  mac -- yes --> macs["Mac pool<br/>self-hosted, macOS, ARM64, fate-mac"]
  mac -- no --> hosted
```

The job keys the expressions check (the names to put in the variables):

| Key | Job | Workflow | Hosted fallback |
| --- | --- | --- | --- |
| `lint` | `lint` | `ci.yml` | `ubuntu-latest` |
| `test-shard` | `test shard 1/3`, `2/3`, `3/3` (one key for all three; shard 2 runs the doc tests) | `ci.yml` | `ubuntu-latest` |
| `wasm` | `wasm` (and its wasm-threads group) | `ci.yml` | `ubuntu-latest` |
| `docs` | `docs build` | `docs.yml` | `ubuntu-latest` |
| `native-macos` | `native (macos-latest)` (Mac pool only) | `macos.yml` | `macos-latest` |
| `soak` | `soak` (RBPC only) | `soak.yml` | `ubuntu-latest` |

| Variable | Suggested value | Effect |
| --- | --- | --- |
| `USE_RBPC` | `"true"` | RBPC takes the jobs in `RBPC_JOBS`; anything else is its kill switch |
| `RBPC_JOBS` | `"lint,wasm,soak"` (comma-separated, no spaces; was `"lint,wasm,soak,docs"` before the Macs) | The keys that may go to RBPC |
| `USE_MAC` | `"true"` | The Mac pool takes the jobs in `MAC_JOBS`; anything else is its kill switch |
| `MAC_JOBS` | `"test-shard,lint,docs,native-macos"` (comma-separated, no spaces) | The keys that may go to the Macs; `lint` here is the fallback for when RBPC is switched off |

A key in both lists goes to RBPC (rule 1). A routed job's `runs-on`, `lint` here:

```yaml
runs-on: ${{ (github.event_name != 'pull_request'
              || github.event.pull_request.head.repo.full_name == github.repository)
  && (vars.USE_RBPC == 'true' && contains(format(',{0},', vars.RBPC_JOBS), ',lint,')
        && fromJSON('["self-hosted","linux","x64","rbpc"]')
      || vars.USE_MAC == 'true' && contains(format(',{0},', vars.MAC_JOBS), ',lint,')
        && fromJSON('["self-hosted","macOS","ARM64","fate-mac"]'))
  || 'ubuntu-latest' }}
```

`format(',{0},', …)` wraps the list in commas, so `,lint,` matches the key exactly and not, say,
`lint-x`. An unset variable is an empty list, which matches nothing.

- **Fork pull requests always stay on GitHub's runners.** The repository is public, and anyone
  can open a pull request from a fork. For a fork, `github.event.pull_request.head.repo.full_name`
  is the fork (`someone/fate`), not `raybello/fate`, so the whole choice is false and the job runs
  on the hosted fallback. Code from outside never runs on the owner's machines. Pushes to main,
  the weekly run, manual runs, and pull requests from branches of this repository can use either
  pool.
- **The kill switches.** When a machine is off or busy, set its `USE_*` variable to `false`
  (Settings, Secrets and variables, Actions, Variables): `USE_RBPC` for the PC, `USE_MAC` for the
  Macs. From the next run that pool's jobs go back to GitHub's runners (a key in both lists falls
  through to the Macs when only RBPC is switched off). Runs already queued for a pool wait for it:
  cancel and re-run them. To move one job back, take its key out of the list.
- **What stays on GitHub.** `linux-release` (native ubuntu, golden, visual, physics-bench, perf),
  `spacetime`, `native (windows-latest)` and the small checks are not routable. The golden hashes,
  the visual references (lavapipe) and the perf budgets were recorded on GitHub's Linux runners,
  so they stay there to stay comparable; perf would also wobble with the machines' other work.
- **Docs.** `docs build` (`docs.yml`) is the key `docs`. On a pull request it is the only Docs job;
  on `main` it also builds the playtest wasm and uploads the Pages artefact, and `docs deploy`
  stays on GitHub (Pages deploys from a hosted runner).
- **Packages on RBPC.** The runner has the system packages installed (build-essential, libudev,
  ALSA, Mesa's Vulkan drivers, cmake, clang, lld, binaryen, Node, rustup), so the apt steps are
  skipped there (`runner.environment == 'self-hosted'`).
- **The Macs.** They have the toolchain pre-installed: rustup with Rust 1.100.1 and the wasm32
  target, `wasm-bindgen` 0.2.131, binaryen, Node and Python. On them:
    - the apt steps are skipped (they run only when `runner.os == 'Linux'` on a hosted runner);
    - `setup-rust` first adds `~/.cargo/bin`, `/opt/homebrew/bin` and `/usr/local/bin` to `PATH`
      (a runner service may start without them), then its `rustup toolchain install` finds 1.100.1
      already there;
    - the `wasm` and `docs build` jobs use the pre-installed `wasm-bindgen` when its version is
      the one in `Cargo.lock`, and install it only otherwise;
    - `docs build` skips `actions/setup-python` and installs `docs/requirements.txt` into a
      virtual environment of the system `python3` under the job's temp directory;
    - `cargo-nextest` for the test shards is installed by `.github/actions/install-tool` (a
      prebuilt binary for `aarch64-apple-darwin`, under the runner's tool cache, not
      `~/.cargo/bin`).
- **Caches.** Self-hosted runners (both pools) keep their own `target/` between runs, so the
  GitHub cache is never used on them: `setup-rust` skips `Swatinem/rust-cache` there itself (see
  [Self-hosted safety](#self-hosted-safety)), and the callers also pass `restore: false`. Hosted caches are
  per OS anyway: `Swatinem/rust-cache` keys on `rustc -vV`, which names the host triple.
- **A clean workspace.** Self-hosted runners keep files between jobs. `actions/checkout` cleans
  the workspace (its default), build outputs stay in the workspace's `target/`, and temporary
  builds (the wasm-threads variants, the docs virtual environment) go under the runner's temp
  directory, which each job empties. Two Mac runners on one machine have separate work
  directories, so separate `target/`s; a runner's `.env` file can set `CARGO_BUILD_JOBS` to share
  the cores with other work.

### Self-hosted safety

!!! danger "A self-hosted runner's `~/.cargo` and `~/.rustup` are the machine's real toolchain"
    On RBPC they are the PC's toolchain; on `macpro-1`, which runs as the owner's own user,
    they are the owner's own `rustup`, shared with their work. No CI step may delete or
    overwrite anything in `~/.cargo/bin`, `~/.cargo/registry` or `~/.rustup` there.

**The cause (2026-12-29, 06:09 UTC).** `Swatinem/rust-cache@v2` defaults to `cache-bin: true`.
In its post step on a job that saves (a push to `main`), it runs `cleanBin`, which deletes every
regular file that was in `~/.cargo/bin` when the job started (`rustup`, `cargo`, `wasm-bindgen`
and the rest), and `cleanRegistry`, which wipes `~/.cargo/registry`. On a hosted runner that is
a throwaway machine; on RBPC it broke both PC runners. Tiny turned the routing off
(`USE_MAC=false`, `RBPC_JOBS=none`) until the fix below was on `main`.

**The rule.**

| Step | Hosted runner | Self-hosted runner |
| --- | --- | --- |
| `Swatinem/rust-cache` (in `setup-rust`) | as before | **never runs**, whatever the caller passes (`if: runner.environment != 'self-hosted'` inside the action) |
| `taiki-e/install-action` | as before, through `.github/actions/install-tool` | through `.github/actions/install-tool`, with `HOME` set to `<tool cache>/fate-cargo-tools`: the tool lands in its `.install-action/bin`, put first on `PATH`; `~/.cargo/bin` is untouched |
| `rustup toolchain install`, `rustup target add` | as before | allowed: they only add toolchains and targets, `--no-self-update` |
| `actions/cache`, `actions/setup-python`, apt | as before | not run (hosted-only jobs or `runner.environment` guards) |

- Never call `taiki-e/install-action` directly in a workflow, never `cargo install` into the
  default root, and never add another cache action (or `actions-rs/*`) to a routable job without
  a `runner.environment != 'self-hosted'` guard.
- A self-hosted runner keeps its own `~/.cargo` and `target/` between jobs, so skipping the
  cache costs nothing there.
- Tiny re-enables the routing (`USE_MAC`, `RBPC_JOBS`) once this is on `main`.

## Cancelled runs on main

A newer push to `main` cancels the CI run in progress on `main`, as a newer push to a pull
request already did for that pull request. Only the newest `main` run says anything about `main`,
and a `main` run holds as many hosted runners as a PR run while PRs wait for them. The weekly
scheduled run and manual runs are never cancelled: their concurrency group is their own run id,
so no push shares it.

```yaml
concurrency:
  group: ${{ github.workflow }}-${{ (github.event_name == 'pull_request' || github.event_name == 'push')
    && (github.event.pull_request.number || github.ref) || github.run_id }}
  cancel-in-progress: ${{ github.event_name == 'pull_request' || github.event_name == 'push' }}
```

Before this, a group already held one running and one pending run: each merge replaced the pending
one, and the newest waited for the older run to finish. On 2026-12-29 the `main` run of `87f39ce`
ran from 04:02 to 05:31 (its jobs queued up to 51 minutes behind PR runs, 106 hosted
runner-minutes) while five newer merges arrived; four of them were replaced while pending and the
newest started only at 05:20. Now the newest merge's run starts at once and the older run's
runners go back to the pool.

- **A cancelled `main` run is normal**: it means a newer merge's run is on its way. To check a
  commit, read the newest `main` run, or the PR run that merged it.
- **Caches** are saved by `main` runs, so a cancelled one saves nothing; the next one that finishes
  does. The weekly run builds from nothing anyway.
- The `Docs` workflow keeps its old rule on `main` (it does not cancel a `main` run in progress),
  so a Pages deploy is never stopped half way.

### Hosted jobs per run

GitHub-hosted jobs (Linux and Windows) in a code PR run (CI and Docs) and a `main` run (CI, Docs
and macOS), counted from the workflows and checked against the runs. A tiny check takes a runner
for a few seconds; a heavy job holds one for minutes.

| | Code PR run: hosted (heavy) | Docs-only PR: hosted (heavy) | `main` run: hosted (heavy) | On RBPC |
| --- | --- | --- | --- | --- |
| Before PR 180 | 16 (15) | 16 (15) | 18 (16) | none |
| PR 180: lint, wasm, soak to RBPC | 14 (13) | 14 (13) | 16 (14) | lint, wasm |
| PR 173 (FATE-144): `changes` job | 15 (13) | 5 (1) | 17 (14) | lint, wasm |
| PR 183 (FATE-145 part 2): bigger jobs | 15 (7) | 9 (1) | 17 (8) | lint, wasm |
| This change, `docs` in `RBPC_JOBS` | 14 (6) | 8 (0) | 16 (7) | lint, wasm, docs build |

Heavy means it holds a runner for minutes: the build, test and bench jobs, `docs build`, and
macOS on `main`. The rest (`changes`, the `test (ubuntu-latest)` check, the part 2 group checks,
`docs deploy`, and on a docs-only PR the native jobs with their steps skipped) take a runner for
seconds. After this change a code PR run holds 6 hosted runners for minutes: the three test
shards, `linux-release`, `spacetime` and `native (windows-latest)`. A `main` run holds the same 6
plus macOS, and a superseded `main` run stops holding them.

## Visual check

The sim tests and the goldens hash physics state, not pictures. When every aligned wheel drew a whole vehicle (FATE-37, the stacked pickups on the hosted playtest), all of them stayed green. The `visual` job looks at rendered frames:

1. `fate-client-native --visual-smoke <dir>` builds each scene in `crates/client-native/src/visual_smoke.rs` and runs its scripted inputs for the listed ticks without drawing. It then renders one 480 × 270 frame headless and saves `<dir>/<name>.png`. The scenes are Mission 1 after the intro (tick 600), `test.cargo.brake` (tick 120), the camp and `fleet.ambulance`.
2. `fate-tools visual-check <dir>` compares each `tests/visual/<name>.png` with the frame of the same name. It cuts both into 4 × 4 pixel cells and compares each cell's mean colour:

$$
d = \frac{\lVert \bar c_{\text{frame}} - \bar c_{\text{ref}} \rVert_2}{\sqrt 3}
$$

A cell with $d > 0.12$ has changed, and a frame fails when more than 0.40 % of its cells changed. This passes driver noise and small shading changes, but fails on a missing or extra object. The thresholds are `CELL_TOLERANCE` and `MAX_CHANGED` in `crates/tools/src/visual.rs`.

!!! example "Worked example: the FATE-37 frames"
    A 480 × 270 frame has $120 \times 68 = 8160$ cells. The same frame scores 0 changed cells, and two local runs differ by at most $d = 0.004$. With the wheel bug back, the scenes fail:

    | Scene | Changed cells | Share | Result |
    | --- | --- | --- | --- |
    | `fleet-ambulance` | 1,689 | 20.70 % | fail |
    | `cargo-brake` | 250 | 3.06 % | fail |
    | `m1-start` | 143 | 1.75 % | fail |
    | `camp` | 80 | 0.98 % | fail |

    Even the camp, where the pickup is small in frame, is 2.4 times over the 0.40 % limit.

| Frame with the bug | Diff (changed cells in red) | Frame after the fix |
| --- | --- | --- |
| ![Mission 1 with the stacked pickups](../assets/img/fate-37-visual/m1-start-broken.jpg) | ![Its diff](../assets/img/fate-37-visual/m1-start-diff.jpg) | ![Mission 1, one pickup](../assets/img/fate-37-visual/m1-start-ok.jpg) |
| ![The ambulance with copies at its wheels](../assets/img/fate-37-visual/fleet-ambulance-broken.jpg) | ![Its diff](../assets/img/fate-37-visual/fleet-ambulance-diff.jpg) | ![One ambulance](../assets/img/fate-37-visual/fleet-ambulance-ok.jpg) |

*Local Metal frames. The committed references are the CI runner's lavapipe frames, because Metal and lavapipe shade slightly differently.*

**When a picture changes on purpose** (new art, lighting, a camera), the job fails and the `visual` artefact holds the new frames. Check them, copy them into `tests/visual/`, and say in the PR which scenes changed and why. To add a scene, add a line to `SCENES` and commit its frame from the artefact.

??? warning "Differences from Plane"
    - **Cells, not SSIM.** Plane asked for a perceptual tolerance. Mean colour per 4 × 4 cell, with a share of changed cells, is simple, dependency-free and easy to read in the diff image, and it catches the failures we have had. It does not judge texture detail inside a cell.
    - **References from CI's software GPU**, not from a developer's machine, so the job compares like with like.

## macOS

`native (macos-latest)` lives in `.github/workflows/macos.yml`. It builds the client and both servers in release, then runs `cargo test --workspace`. It runs:

- on every push to `main`,
- every night at 04:00 UTC,
- on demand: `gh workflow run macos.yml -R raybello/fate`.

With `native-macos` in `MAC_JOBS` it runs on the self-hosted Mac pool instead of `macos-latest` ([Runners](#runners-github-hosted-rbpc-and-the-macs-fate-145)). It does not run on pull requests. GitHub's macOS runners are scarce: in December 2026 the macOS job often sat queued long after every other job had finished (about 5 minutes), once for 15 minutes before it was cancelled, and it needed restarts on most PRs. It was the main delay on every merge. Workers develop on Macs and build and test there before opening a PR, so pull requests keep macOS coverage.

```mermaid
flowchart LR
  pr["pull request"] --> ci["ci.yml<br/>lint · test · wasm · native (ubuntu, windows)<br/>physics-bench · golden · perf"]
  main["push to main"] --> ci
  main --> mac["macos.yml<br/>native (macos-latest):<br/>release build + cargo test"]
  nightly["nightly 04:00 UTC"] --> mac
  manual["workflow_dispatch"] --> mac
  local["worker's Mac:<br/>cargo build + cargo test<br/>before every PR"] -.->|"covers PRs"| pr
  mac -->|failure| red["README badge turns red<br/>summary starts with ❌ and the failing tests<br/>GitHub emails the pusher"]
```

A red macOS run on `main` is a broken build: fix it before merging anything else. The run summary names the trigger and commit, and lists the failing tests or the first build errors. The **macOS** badge in the README shows the latest result on `main`.

The Jolt fallback engine (ADR 0002) has its own workflow, `.github/workflows/jolt.yml`. It runs on Mondays at 06:00 UTC and on demand (`gh workflow run jolt.yml -R raybello/fate`), not on PRs. Its `physics-bench-jolt` job builds the `jolt` feature (Jolt 5.7 from C++), runs clippy and the Jolt conformance and bench-scene tests, then runs `bench.vehicles30` on Jolt against `crates/sim/benches/vehicles30-jolt.hashes`, and uploads the `physics-bench-jolt` artefact.

The economy soak (FATE-53) has its own workflow, `.github/workflows/soak.yml`. It plays an hour of store-mode game time in release (see [Economy safety: the soak](../design/economy-safety.md#the-soak-fate-53)) on Sundays at 06:00 UTC and on demand (`gh workflow run soak.yml -R raybello/fate -f minutes=60 -f seed=53`), and writes the soak's report to the run summary. A seeded 2-minute soak (`soak_2_minutes`) runs in the normal test shards.

A further workflow, `.github/workflows/docs.yml`, builds the site with
`mkdocs build --strict` on every PR and push (`docs build`; any warning,
including a broken link, fails it). On push to `main` it then
deploys the built site with `actions/upload-pages-artifact` and `actions/deploy-pages` (GitHub Pages is set to deploy from Actions; FATE-21 found the old `mkdocs gh-deploy` push to `gh-pages` was never served) to
<https://raybello.github.io/fate/> (`docs deploy`). The docs toolchain is
pinned in `docs/requirements.txt`.

The target is 15 minutes or less for a whole run with a warm cache.

### Toolchain and caching

Every job uses the local action `.github/actions/setup-rust`. It reads
`channel` from `rust-toolchain.toml` and installs exactly that release, with
rustfmt, clippy and the wasm32 target, so CI and local builds match. Bump the
toolchain by editing `rust-toolchain.toml` only.

`Swatinem/rust-cache@v2` caches `~/.cargo` and the dependencies in
`target/`. Only runs on `main` save a cache; pull requests restore from it.
GitHub keeps at most 10 GB of caches per repository and evicts the oldest
past that, so FATE-141 kept the total near 7 GB. Since FATE-145 each
distinct build has one cache: the Linux release build of client, servers
and tools happens once, in `linux-release`, under one key. Self-hosted RBPC
runners never run `rust-cache` (see [Self-hosted safety](#self-hosted-safety)) and keep their own `target/`. `setup-rust`
takes these inputs:

| Input | Default | Used by |
| --- | --- | --- |
| `cache-key` | none | One cache per job (the job id is added): `lint`, `wasm`, `spacetime`, and the macOS and playtest builds |
| `shared-key` | none | One cache for several jobs: `test` for the three test shards (shard 1 saves), `linux-release` for the Linux release build, `release-client` for the Windows build |
| `save` | `"true"` | `"false"` never saves; the playtest packages save nothing |
| `restore` | `"true"` | `"false"` skips the cache: the weekly scheduled run (Sundays at 05:00 UTC, so a clean build is still proven) and the self-hosted runners |
| `cache-targets` | `"true"` | `"false"` keeps the cargo registry only |

The wasm-threads group builds its nightly `-Z build-std` variants (about
1.7 GB) under the runner's temp directory (`BENCH_TARGET_ROOT`), outside
the cached `target/`.

```mermaid
flowchart LR
  test["test (shards share; 1/3 saves)"]
  lr["linux-release (one Linux release build)"]
  win["native (windows-latest): release-client"]
  own["own caches: lint, wasm, spacetime, macOS"]
  none["save nothing: playtest packages; self-hosted runners"]
```

To see the caches, run `gh api repos/raybello/fate/actions/caches`.

The `wasm` job installs the `wasm-bindgen` CLI at the exact version in
`Cargo.lock`, because the CLI and the library must match. The library is pinned
with `=` in `[workspace.dependencies]`.

## Reproducing locally

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo clippy -p fate-client-web --target wasm32-unknown-unknown -- -D warnings
cargo test --workspace
cargo run -p fate-tools -- docs-gen --check
cargo run -p fate-tools -- docs-gen   # the reference snippets, not committed
mkdocs build --strict
cargo wasm                       # wasm-release build of the browser client
scripts/ci/wasm-size.sh target/wasm32-unknown-unknown/wasm-release/fate_client_web.wasm
cargo build --release -p fate-tools --bin fate-sim-run && scripts/ci/golden.sh
cargo build --release -p fate-client-native -p fate-server-activity -p fate-server-world
# perf (see Performance budgets below)
cargo build --release -p fate-tools
target/release/fate-sim-run --scenario smoke.pickup1 --ticks 600 --report json > report.json
target/release/fate-tools perf-check report.json perf-budgets.toml --wasm target/wasm32-unknown-unknown/wasm-release/fate_client_web.wasm
```

To run `wasm-bindgen` yourself, install the CLI once, globally, at the version
in `Cargo.lock` (`cargo install wasm-bindgen-cli --version <v>`).

## Performance budgets

`perf-budgets.toml` at the repo root holds the budgets (FATE-20, spec
[Phase 0 §7](../specs/phase0.md)). The `perf` job checks them on every PR and
every push to `main`.

| Budget | Key | Value | Enforced | Measured by |
| --- | --- | --- | --- | --- |
| Sim step time, p99 over 600 ticks | `[sim] bench_vehicles30_p99_ms` | 8.0 ms | **no**, until FATE-101 | `fate-sim-run --scenario bench.vehicles30 --ticks 600 --report json` |
| Stand-in until FATE-13 | `[sim] smoke_pickup1_p99_ms` | 2.0 ms (proposal) | yes | the same, on `smoke.pickup1` |
| Cargo overhead (FATE-32) | `[sim] cargo_overhead_pct` | 10% | yes | `cargo run --release -p fate-game --example cargo_bench`: p50 step time of `test.cargo.offroad` with its 10 crates over the same drive with an empty bed |
| Projectiles (FATE-49) | `[sim] projectiles500_p99_ms` | 0.3 ms | yes | `cargo run --release -p fate-game --example projectile_bench`: the projectile step alone with 500 rounds in flight over 20 parked pickups, p99 over 600 ticks, median of five runs, scaled to the reference runner |
| Garage screen (FATE-98) | `[ui] garage_open_ms`, `[ui] garage_frame_ms` | 200 ms, 16.7 ms | yes | `cargo run --release -p fate-client-web --example garage_open_bench`: the garage screen opening with 20 vehicles and 500 items in store mode (the view, its egui pass and the focus swap), and a frame with it open, median of three, not scaled |
| Browser download | `[web] wasm_gz_mb` | 6.8 MB (spec ceiling 20 MB; 6.4 until FATE-136 part 3a) | yes | `gzip -9` of the served wasm-bindgen output (no name section) |
| Runner memory | `[mem] runner_rss_mb` | 1024 MB | yes | peak RSS (`VmHWM`) of `fate-sim-run` |
| Docs build | `[docs] build_s` | 60 s | yes | wall time of `mkdocs build --strict` |

```mermaid
flowchart LR
  wasm["wasm job<br/>artefact fate-client-web"] --> check
  run["fate-sim-run<br/>600 ticks → report.json"] --> check
  docs["time mkdocs build"] --> check
  base[("main's last<br/>perf-result")] -.-> check
  budgets[("perf-budgets.toml")] --> check["fate-tools perf-check"]
  check --> table["table in the run summary"]
  check -->|"> budget + 15%"| fail["❌ job fails"]
  check -->|"> main + 10%"| warn["⚠️ warning annotation"]
  check --> store[("perf-result artefact<br/>90 days")]
```

**Rules:**

- **Enforced or not:** a budget is either a plain number, which is enforced,
  or an inline table with an `enforce` flag:

    ```toml
    [sim]
    smoke_pickup1_p99_ms = 2.0                                # enforced
    bench_vehicles30_p99_ms = { value = 8.0, enforce = false } # reported, warns, never fails
    ```

    `enforce` defaults to `true`. A budget with `enforce = false` is still
    measured and shown in the table, marked "not enforced". A breach adds a
    warning annotation but never fails the job. Use it only for a known,
    tracked gap. Leave a comment in `perf-budgets.toml` naming the item that
    will close the gap, and flip it back to `true` in that item's PR.
    `bench_vehicles30_p99_ms` is the one case today: FATE-13 measured a p99 of
    12.4 ms on M1 and 13.4 ms on CI Linux against the 8 ms target, so it stays
    unenforced until FATE-101 (the Rapier optimisation) meets 8 ms. Turning
    enforcement off counts as raising a budget, so it needs Tiny's approval in
    the PR.
- **Five runs, the median p99:** the perf job runs `bench.vehicles30` and
  `bench.fleet30` five times each and checks the median p99 (`perf-check`
  takes several run reports, and `--fleet30-json` more than once). A shared
  runner puts a tail spike in about one run in ten, up to 55% over that run's
  p50; the median drops one or two. The p99 still measures the hitches the
  budget is for, which a p50 would not. The extra runs cost about 20 s.
- **The cargo ratio and the drones' cost are medians of three runs** (FATE-131): the cargo
  overhead is a ratio of two p50s of about 0.26 ms, and the drones' cost a difference of two
  sub-millisecond means, so one slow runner moved them by several points (the cargo ratio read
  14.9 % once, against 4.7 to 6.7 % on the runs around it). `perf-check` takes `--cargo-json` and
  `--hollow-json` more than once and checks the median.
- **`bench.fleet30` runs its full 1,800 ticks** (FATE-131 round 2a). Until
  then it ran 600, which end before the lanes touch (about tick 840). From
  there an impact boost on any vehicle makes the whole step about three times
  as long, which the short run never measured: 7.1 ms p99 over 600 ticks,
  24.9 ms over 1,800 (M1 Pro, raw). Round 2b's Rapier patch confines a boost
  to the boosted vehicle (10.5 ms), and the budget is now the frame budget,
  16.7 ms ([Performance](../perf/round-2.md)).
- **Runner speed:** GitHub's ubuntu runners come in at least four CPU models,
  and one commit's step time differs by 1.8 times between them. The perf job
  times a fixed calibration (`fate-tools calibrate`: two kernels, a physics-like
  spring system and a broadphase-like hash grid, their geometric mean, under
  2 s) and scales the sim step times to the reference runner of
  `[calibration] reference_ms`, where the budgets are defined:

    $$
    t_\text{normalised} = t_\text{measured}\,\frac{\texttt{reference\_ms}}{\texttt{calib\_ms}}
    $$

    *Worked example:* an AMD EPYC 9V45 runner reads the calibration at
    38.6 ms against the reference 56.8 ms, so its fleet30 p99 of 4.13 ms counts
    as $4.13 \times 56.8 / 38.6 = 6.08$ ms. The table shows the raw value
    beside each normalised one. One commit on 10 runners: the median p99
    spread fell from 20% to 5% (vehicles30) and from 18% to 10% (fleet30).
    Ratios, such as the cargo overhead, are not scaled.
- **Tolerance:** shared runners are noisy, so a metric fails only when it is
  more than 15% over budget (`[tolerance] fail_over_pct`). The wasm job's
  `wasm-size.sh` also enforces `wasm_gz_mb`, but with no tolerance, because
  size is not noisy.
- **Regressions:** the job downloads the `perf-result` artefact from main's
  last successful CI run. Any metric more than 10% worse
  (`warn_regression_pct`) gets a warning annotation, but does not fail the job.
- **History:** every run stores `perf-result.json` and `report.json` as the
  `perf-result` artefact for 90 days. The artefacts from `main` runs are the
  history and the baseline for the next run.
- **Scenario:** the job runs `bench.vehicles30` as soon as FATE-13 registers
  it, and `smoke.pickup1` until then. Every scenario needs its own
  `[sim] <id>_p99_ms` key.

**Current values** from the Linux CI runner on the FATE-20 PR, as a
percentage of each budget:

<!-- perf-chart:start -->
CI run 51931481361 (linux-x86_64):

```vegalite
{
 "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
 "description": "Current value as a percentage of each performance budget",
 "width": "container",
 "height": 200,
 "data": {
  "values": [
   {
    "metric": "smoke.pickup1 p99 step (600 ticks)",
    "value": 0.064,
    "budget": 2.0,
    "unit": "ms",
    "pct": 3.21
   },
   {
    "metric": "client-web wasm (gzip)",
    "value": 0.008,
    "budget": 20.0,
    "unit": "MB",
    "pct": 0.04
   },
   {
    "metric": "runner peak RSS",
    "value": 6.184,
    "budget": 1024.0,
    "unit": "MB",
    "pct": 0.6
   },
   {
    "metric": "mkdocs build --strict",
    "value": 0.85,
    "budget": 60.0,
    "unit": "s",
    "pct": 1.42
   }
  ]
 },
 "layer": [
  {
   "mark": {
    "type": "bar",
    "tooltip": true
   },
   "encoding": {
    "y": {
     "field": "metric",
     "type": "nominal",
     "title": null,
     "sort": null
    },
    "x": {
     "field": "pct",
     "type": "quantitative",
     "title": "% of budget (log scale)",
     "scale": {
      "type": "log",
      "domain": [
       0.01,
       150
      ],
      "nice": false,
      "clamp": true
     }
    },
    "x2": {
     "datum": 0.01
    },
    "color": {
     "condition": {
      "test": "datum.pct > 100",
      "value": "#e4572e"
     },
     "value": "#26a69a"
    },
    "tooltip": [
     {
      "field": "metric"
     },
     {
      "field": "value"
     },
     {
      "field": "unit"
     },
     {
      "field": "budget"
     },
     {
      "field": "pct",
      "title": "% of budget"
     }
    ]
   }
  },
  {
   "data": {
    "values": [
     {
      "x": 100,
      "l": "budget"
     },
     {
      "x": 115,
      "l": "fail (+15%)"
     }
    ]
   },
   "mark": {
    "type": "rule",
    "strokeDash": [
     4,
     4
    ]
   },
   "encoding": {
    "x": {
     "field": "x",
     "type": "quantitative"
    },
    "color": {
     "field": "l",
     "type": "nominal",
     "title": null,
     "scale": {
      "range": [
       "#ffb300",
       "#e4572e"
      ]
     }
    }
   }
  }
 ]
}
```

| Metric | Value | Budget | % of budget |
| --- | --- | --- | --- |
| smoke.pickup1 p99 step (600 ticks) | 0.064 ms | 2.0 ms | 3.21% |
| client-web wasm (gzip) | 0.008 MB | 20.0 MB | 0.04% |
| runner peak RSS | 6.184 MB | 1024.0 MB | 0.6% |
| mkdocs build --strict | 0.85 s | 60.0 s | 1.42% |
<!-- perf-chart:end -->

### Reading a web panic

The served wasm has no function-name section (FATE-132: it was 0.43 MB of
the 7.69 MB gzip download), so a browser panic stack shows frame numbers:

```text
at fate_client_web_bg.wasm.wasm-function[1234]:0x5f3a1
```

`scripts/wasm-bindgen.sh` writes the named copy,
`fate_client_web_bg.names.wasm`, beside the served one. It has the same
function indices (only the `name` custom section differs). CI keeps it in the
`fate-client-web` artefact (7 days) and the docs deploy uploads it as
`fate-client-web-names-<sha>` (90 days) for the hosted build. Find the commit
in the playtest report, download that artefact, then:

```sh
scripts/wasm-symbolicate.py fate_client_web_bg.names.wasm < stack.txt
```

Each `wasm-function[N]` becomes `<rust path> (wasm-function[N])`. A local
`scripts/web-build.sh` keeps the copy in `dist/web` unless wasm-opt ran
(wasm-opt renumbers functions, so the script deletes it).

### Raising a budget

Budgets tighten per phase; they should rarely go up. To raise one:

1. Change the value in `perf-budgets.toml` in its own commit, with the reason
   in the commit message. Setting `enforce = false` counts as raising it.
2. In the PR body, show the measurement that justifies it: the `perf` table
   before and after, and what caused the cost.
3. Get **Tiny's explicit approval in the PR** before merging. A budget raised
   without that approval fails review.

## Branch protection

The owner or Tiny turns this on in the repository settings, under Branches,
with a rule for `main`:

- Require a pull request before merging.
- Require these status checks to pass: `lint`, `test (ubuntu-latest)`,
  `wasm`, `native (ubuntu-latest)`, `native (windows-latest)`, `golden`,
  `perf` and `docs build`. `native (macos-latest)` is not required: it no
  longer runs on pull requests (see [macOS](#macos)). `test (macos-latest)`
  has not existed since FATE-20.
- Require branches to be up to date before merging.
- Do not allow force pushes to `main`.
