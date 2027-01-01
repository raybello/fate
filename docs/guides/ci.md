# Continuous integration

CI is GitHub Actions, in `.github/workflows/ci.yml`. It runs on every pull
request and on every push to `main`. A newer push to a PR cancels that PR's
older run, and a newer push to `main` cancels the `main` run in progress
([Cancelled runs](#cancelled-runs-on-main)). The macOS build and tests are in their own workflow,
`.github/workflows/macos.yml`, which does **not** run on pull requests (see
[macOS](#macos)).

## Jobs

FATE-159 split the release checks into parallel jobs and hands the routable jobs to the
owner's self-hosted runners whenever they have a free runner. Before it, FATE-145 had folded
the run into fewer, bigger jobs, and one of them, `linux-release`, ran native, golden, visual,
physics-bench and perf one after another: 41 minutes, the run's critical path.

```mermaid
flowchart LR
  trigger["push to main, pull request,<br/>weekly run"] --> changes["changes<br/>(FATE-144) + dispatcher<br/>(FATE-159)"]
  changes --> lint["lint<br/>fmt, clippy, docs-gen --check,<br/>assets, credits"]
  changes --> st["spacetime"]
  changes --> shards["test shard 1/4 … 4/4<br/>(doc tests in 2/4,<br/>release acceptance in 4/4)"]
  changes --> wasm["wasm<br/>client-web, wasm32 tests,<br/>package, size report"]
  changes --> wt["wasm-threads (optional)"]
  changes --> pb["physics-bench"]
  changes --> nu["native (ubuntu-latest)<br/>client + servers, release"]
  changes --> rt["release tools<br/>fate-tools, fate-sim-run,<br/>perf examples, release"]
  changes --> win["native (windows-latest)"]
  changes --> docs["docs build<br/>(pull requests)"]
  shards --> test["test (ubuntu-latest)<br/>(on a Mac)"]
  nu -- "release-native" --> visual["visual"]
  rt -- "release-tools" --> visual
  rt -- "release-tools" --> golden["golden"]
  rt -- "release-tools" --> perf["perf"]
  wasm -- "fate-client-web" --> perf
  wasm -- "fate-client-web" --> web["web isolation and sign-in<br/>(optional)"]
  wt -- "fate-threads-spike" --> web
```

The two release builds upload their binaries as a tar (an artefact loses the executable bit),
kept for a day. `golden`, `visual` and `perf` download them and only run; `visual` needs no Rust
toolchain at all. Each package is built on its own, as before, so every binary has the same
features as before. A check whose build failed still runs (`!cancelled()`) and fails at the
download, so a failed build never lets a required check pass as skipped.

| Job | Runners | What it does |
| --- | --- | --- |
| `changes` | GitHub | Classifies a pull request's files; everything below skips on a documentation-only PR ([below](#documentation-only-pull-requests-fate-144)). Then the dispatcher picks each routable job's runner ([Runners](#runners-github-hosted-rbpc-and-the-macs)) |
| `lint` | dispatcher, key `lint` | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, clippy on the wasm32 client, `fate-tools docs-gen --check`, `asset-check --all` and `credits-check` |
| `test shard 1/4` to `4/4` | dispatcher, key `shard` (`shard-1` … `shard-4`) | The workspace tests in four shards (`cargo nextest run --partition count:i/4`), dependencies optimised (`opt-level=2`), as `[profile.dev.package."*"]` in `Cargo.toml` also builds them locally. Shard 2 also runs the doc tests, which nextest skips; shard 4 the release vehicle acceptance, including the full range-estimate drive to depletion (FATE-147) |
| `test (ubuntu-latest)` | the Macs when `USE_MAC` is `"true"` (this repository's code), else GitHub | The required check: passes when every shard passed. It only reads its `needs`' results, so since FATE-159 part 2 it runs on a Mac instead of waiting 8 to 12 minutes for a hosted runner; the name stays, as branch protection requires |
| `wasm` | dispatcher, key `wasm` (listed nowhere today) | `fate-client-web` for `wasm32-unknown-unknown` (`wasm-release`), the wasm32 cross-platform tests in Node, `wasm-bindgen`, the packaged playtest page and the gzip size report; uploads `dist/web` as `fate-client-web` (7 days), a runnable page (`scripts/devserve.py --dir <dir>`) |
| `wasm-threads` | dispatcher, key `wasm-threads` | Optional (ADR 0003), not a required check: the four threads and SIMD spike variants on the pinned nightly with `-Z build-std`, built under the runner's temp dir so the cache stays small, uploaded as `fate-threads-spike`. Its own job since FATE-159 (it was a group of `wasm`, and perf waited for it) |
| `physics-bench` | dispatcher, key `physics-bench` | `scripts/ci/physics-bench.sh`: `bench.vehicles30` natively and on wasm32, against the hashes recorded on macOS arm64, artefact `physics-bench`, 30 days ([Physics benchmark](../specs/physics-benchmark.md)). Needs no other build, so it starts at once |
| `native (ubuntu-latest)` | GitHub | The release build of `fate-client-native`, `fate-server-activity` and `fate-server-world`; uploads them as `release-native` |
| `release tools` | GitHub | The release build of `fate-tools` and `fate-sim-run`, and of the perf benchmarks' examples; uploads them as `release-tools` |
| `golden` | GitHub | `scripts/ci/golden.sh` replays `tests/golden/*.fatereplay` with the downloaded `fate-sim-run`, then Mission 1's autoplay in release; a mismatch needs owner review |
| `visual` | GitHub | One headless frame per key scene on lavapipe against `tests/visual/`, and the water's GPU cost at the ford (FATE-137), artefact `visual`, 14 days ([Visual check](#visual-check)) |
| `perf` | GitHub (calibrated) | `scripts/ci/perf.sh` against `perf-budgets.toml`, with the downloaded binaries and the wasm job's build (it `needs` the wasm job; FATE-145 polled for the artefact); stores `perf-result`, 90 days |
| `spacetime` | GitHub | The SpacetimeDB module (`backend/spacetime`) and the `fate-meta-spacetime` adapter against a local standalone server, pinned to v2.19.0 (FATE-43) |
| `native (windows-latest)` | GitHub (Windows) | Release build of `fate-client-native`, `fate-server-activity` and `fate-server-world`. macOS is in `macos.yml`, below |
| `docs build` | dispatcher, key `docs` (pull requests only) | `fate-tools docs-gen` and `mkdocs build --strict` (`.github/actions/docs-build`). On `main`, `docs.yml` runs the same steps and deploys. Not a required check; it runs on a documentation-only PR too |
| `web isolation and sign-in (headless Chrome)` | GitHub | Optional. The cross-origin isolation check (FATE-65, `scripts/web-coi.mjs`) and sign-in end to end (FATE-99, `scripts/web-sign-in.sh`), in one job since FATE-159 part 2 (they were two, each with its own runner, checkout and playwright install); artefacts `web-isolation` and `web-sign-in`, 7 days |

The required check names are unchanged: `lint`, `test (ubuntu-latest)`, `wasm`,
`native (ubuntu-latest)`, `native (windows-latest)`, `golden`, `perf`, `spacetime` and `visual`.
The tiny FATE-145 jobs that only reported a group's outcome are gone: each check is its job again.

**Where the 42 minutes went (main at `7539326`, run 52519348816, all on GitHub but lint):**

| Step of `linux-release` | Minutes |
| --- | --- |
| Set-up (checkout, Rust, apt, Python, Node) | 1.2 |
| native: client and servers | 3.3 |
| fate-tools | 3.2 |
| golden and Mission 1's autoplay | 2.6 |
| visual: the six scenes | 1.0 |
| visual: water GPU at the ford, 124 lavapipe frames of about 8.5 s | **17.7** |
| physics-bench | 1.8 |
| perf (about half of it compiling the benchmark examples) | 10.3 |
| **Total** | **41.1** |

The water measurement now times 10 frames each way instead of 60 (`--water-gpu … --frames 10`;
macOS keeps the default 60 on Metal, where a frame takes milliseconds). Its budget,
`gpu.water_ratio_lavapipe` = 1.2, is unchanged; the measured ratio was 1.001.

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
  changes -->|"documentation only"| skip["every build, test and bench job:<br/>skipped (reported as success)<br/>test (ubuntu-latest): passes"]
  changes -->|"code"| all["every job runs"]
  main["push to main, weekly run"] --> all
```

- **Branch protection is unchanged.** A job skipped by its `if` reports as a success, so the
  required checks pass, `golden`, `visual` and `perf` included (their `if` asks for code
  changes as well as `!cancelled()`). A skipped matrix job
  reports under its unexpanded name (`test shard ${{ matrix.shard }}/4`), so only the test shards,
  whose names nothing requires, are a matrix.
- **A broken classification never skips anything.** A failed file lookup, or an empty list,
  counts as code. If the `changes` job itself fails, the required `test (ubuntu-latest)` fails
  with it.
- **Main and the weekly run always run everything**, so a documentation change that did break
  something (a doc test, a generated file) is still caught there.
- `docs build` runs on every PR, a documentation-only one included (it is CI's job since
  FATE-159 part 2; it was the `Docs` workflow's).

The weekly Soak workflow also runs the five-minute empty-cell endurance check and ten release-only vehicle, terrain and Mission 2 regression binaries. The PR test shards cover the short empty-cell check and the full range-estimate drive.

## Runners: GitHub-hosted, RBPC and the Macs

Every job runs on GitHub's hosted runners (`ubuntu-latest`, `windows-latest`, `macos-latest`)
except the **routable** ones, which can go to one of the owner's two self-hosted pools:

| Pool | Runners | Labels | Turned on by | Jobs it may take | Slots |
| --- | --- | --- | --- | --- | --- |
| RBPC | `rbpc-wsl-1` … `rbpc-wsl-4` on the owner's Windows PC (Linux in WSL, 12 threads shared) | `self-hosted, linux, x64, rbpc` | `USE_RBPC = "true"` | the keys in `RBPC_JOBS` | the online runners, or `RBPC_SLOTS` (4) |
| Mac | `macmini-1`, `macmini-2` (the Mac mini) and `macpro-1` (the owner's Mac) | `self-hosted, macOS, ARM64, fate-mac` | `USE_MAC = "true"` | the keys in `MAC_JOBS`, and the `test (ubuntu-latest)` gate | the online runners, or `MAC_SLOTS` (3) |
| GitHub | hosted | `ubuntu-latest`, `windows-latest`, `macos-latest` | always | everything else | about 20 jobs at once |

### The dispatcher (FATE-159)

Until FATE-159 each routable job's `runs-on` named a pool whenever its key was listed, so with
five workers pushing at once every PR's lint and shards queued behind the same few self-hosted
runners while GitHub's sat idle (a `wasm` job on a busy RBPC took 47 minutes, and perf timed out
waiting for its artefact). Now the `changes` job runs `scripts/ci/route.py` first, and each
routable job takes its runner from the dispatcher's output:

1. **Load.** It reads, from the Actions API, every queued or running job in every workflow of the
   repository (CI, Docs, macOS, Soak, the playtests), and counts those whose labels name a pool
   (`rbpc` or `fate-mac`). A pool's free slots are its runner count minus that load. The runner
   count is the pool's online runners, from the runners API, when the `RUNNERS_TOKEN` secret is
   set (the workflow token may not list runners: that needs Administration: read); so a new
   runner counts at once and an offline one not at all. Without the secret, or if that call
   fails, it is `RBPC_SLOTS` or `MAC_SLOTS`, and an offline runner keeps its jobs queued, so it
   counts as busy and the next runs go to GitHub.
2. **Hand-out.** It walks the jobs in a fixed priority order, `lint, wasm-threads, physics-bench,
   docs` (on a pull request), `shard-1, shard-2, shard-3, shard-4, wasm`, and gives each to the first pool (RBPC, then
   the Macs) whose list has the job's key and that still has a free slot; otherwise the job goes
   to its GitHub runner. The jobs nothing waits for come before the shards because the pools
   are not equal: on PR 210 a shard on a busy Mac mini (which also runs two workers) took 17
   minutes, on `macpro-1` 5, and on GitHub 8 to 12.
3. **Output.** A JSON object, job to `runs-on`, which the jobs read with
   `fromJSON(needs.changes.outputs.runners)[…]`, and a table in the run summary ("Runners
   (FATE-159 dispatcher)") saying where each job went and why.

```mermaid
flowchart TD
  job["routable job (key k)"] --> same{"this repository's own code?<br/>(push, schedule, manual,<br/>or a same-repo PR)"}
  same -- "no: a fork's PR" --> hosted["GitHub-hosted"]
  same -- yes --> rbpc{"USE_RBPC == true, k in RBPC_JOBS<br/>and an RBPC slot free now?"}
  rbpc -- yes --> pc["RBPC<br/>self-hosted, linux, x64, rbpc"]
  rbpc -- no --> mac{"USE_MAC == true, k in MAC_JOBS<br/>and a Mac slot free now?"}
  mac -- yes --> macs["Mac pool<br/>self-hosted, macOS, ARM64, fate-mac"]
  mac -- no --> hosted
```

**Why a dispatcher, not one label for everything.** A label is a queue: a job sent to it waits
for that pool however long the pool is busy, and GitHub cannot move it to a hosted runner. A
static split by variable (some shards always on the Macs) has the same problem whenever two PRs
overlap, which with five workers is most of the time. The dispatcher looks before it sends, so a
pool gets only the jobs it can start now, and the rest start on GitHub at once. Its costs:

- **It reads the load once, at the start of the run.** Two runs that start within seconds of
  each other can both see the same free slot, and one job then waits for the other (minutes,
  not the old pile-up). A job queued for a self-hosted pool also counts while it is queued, so
  the error does not grow.
- **It cannot reserve a slot.** A job another run has routed but not yet started
  (it waits on `needs`) has no runner labels in the Actions API until it is queued, so
  nobody can count it. On PR 243 (run 52649999881, 30 December 2026) `wasm-threads` was
  routed to a free Mac slot, but by the time it was queued the three Macs were running other
  runs' `wasm-threads` and `native-macos` jobs, and it waited minutes. Reserving slots across
  runs would need state shared between runs (a lock in a repository variable or an
  artefact), which costs more than the minutes it saves. So only jobs that start right after
  `changes`, and are cheap to queue behind, belong in `MAC_JOBS`. `wasm-threads` left it on
  30 December 2026: `MAC_JOBS` is now `native-macos,shard,physics-bench,docs`.
- **It needs the Actions API.** If the load cannot be read, every job goes to GitHub with a
  warning in the log: a broken dispatcher costs speed, never a stuck run.
- **About 5 seconds** in the `changes` job (two run listings and one job listing per active run).

The job keys (the names to put in the variables):

| Key | Job | Workflow | Hosted fallback |
| --- | --- | --- | --- |
| `lint` | `lint` | `ci.yml` | `ubuntu-latest` |
| `shard` | `test shard 1/4` … `4/4` (dispatched one by one as `shard-1` … `shard-4`; shard 2 runs the doc tests, shard 4 the release acceptance) | `ci.yml` | `ubuntu-latest` |
| `wasm-threads` | `wasm-threads` (optional) | `ci.yml` | `ubuntu-latest` |
| `physics-bench` | `physics-bench` | `ci.yml` | `ubuntu-latest` |
| `wasm` | `wasm` | `ci.yml` | `ubuntu-latest` |
| `docs` | `docs build`, on a pull request only (since FATE-159 part 2 a CI job, dispatched by `changes`; it was `docs.yml`'s, with a `docs route` job of its own) | `ci.yml` | `ubuntu-latest` |
| `native-macos` | `native (macos-latest)` (Mac pool only, static `runs-on`) | `macos.yml` | `macos-latest` |
| `soak` | `soak` (RBPC only, static `runs-on`) | `soak.yml` | `ubuntu-latest` |

Before FATE-159 the shards' key was `test-shard`; the new key is `shard`, so the variables could
change before the FATE-159 workflow was on `main` without moving the old workflow's shards.

| Variable | Value (set in FATE-159) | Effect |
| --- | --- | --- |
| `USE_RBPC` | `"true"` | RBPC takes the jobs in `RBPC_JOBS`; anything else is its kill switch |
| `RBPC_JOBS` | `"lint,soak,shard,physics-bench,wasm-threads,docs"` (comma-separated, no spaces; was `"lint,soak"`, then `"lint,soak,shard"`; `docs` added with FATE-159 part 2) | The keys that may go to RBPC |
| `RBPC_SLOTS` | `"4"` (was `"2"`; 4 since `rbpc-wsl-3` and `-4`) | RBPC's runner count, for the dispatcher, when it cannot list the runners |
| `USE_MAC` | `"true"` | The Mac pool takes the jobs in `MAC_JOBS`; anything else is its kill switch |
| `MAC_JOBS` | `"native-macos,shard,physics-bench,docs"` (`wasm-threads` left on 30 December 2026; see the dispatcher's costs above) | The keys that may go to the Macs |
| `MAC_SLOTS` | `"3"` (new) | The Macs' runner count, for the dispatcher, when it cannot list the runners |
| `RUNNERS_TOKEN` (a secret, optional; FATE-159 part 2) | not set (the owner would create it): a fine-grained token for this repository with Administration: read | When set, the dispatcher counts each pool's online runners itself, so a new runner needs no `*_SLOTS` change; unset, `RBPC_SLOTS` and `MAC_SLOTS` are the counts |

A key in both lists tries RBPC first. A routed job's `runs-on`, `lint` here:

```yaml
runs-on: ${{ (github.event_name != 'pull_request'
              || github.event.pull_request.head.repo.full_name == github.repository)
  && fromJSON(needs.changes.outputs.runners).lint
  || 'ubuntu-latest' }}
```

- **Fork pull requests always stay on GitHub's runners.** The repository is public, and anyone
  can open a pull request from a fork. For a fork, `github.event.pull_request.head.repo.full_name`
  is the fork (`someone/fate`), not `raybello/fate`: the dispatcher's `SAME_REPO` is false, so
  it hands out nothing, and every routed `runs-on` checks the same condition again before it
  reads the dispatcher's answer. Code from outside never runs on the owner's machines. Pushes to
  main, the weekly run, manual runs, and pull requests from branches of this repository can use
  either pool.
- **The kill switches.** When a machine is off or busy, set its `USE_*` variable to `false`
  (Settings, Secrets and variables, Actions, Variables): `USE_RBPC` for the PC, `USE_MAC` for the
  Macs. From the next run that pool's jobs go back to GitHub's runners. With both `false`,
  everything runs on hosted runners, as before the self-hosted runners existed. Runs already
  queued for a pool wait for it: cancel and re-run them. To move one job back, take its key out
  of the list.
- **What stays on GitHub.** The two release builds, `golden`, `visual`, `perf`, `spacetime`,
  `native (windows-latest)` and the small checks are not routable. The visual references
  (lavapipe) and the perf budgets were recorded on GitHub's Linux runners, and perf is scaled by
  the calibration kernel to GitHub's reference runner, so they stay there to stay comparable;
  perf would also wobble with the machines' other work. golden could run on RBPC if its hashes
  match there (the shards on RBPC run the cross-platform hash tests); that is a follow-up.
- **Docs.** On a pull request `docs build` is a CI job, the key `docs`, dispatched by `changes`
  with the rest (FATE-159 part 2; it was `docs.yml`'s, behind a `docs route` job that took a
  hosted runner of its own). `docs.yml` now runs on `main` only, with the same steps
  (`.github/actions/docs-build`, one Rust cache under the shared key `docs`). On `main` it also builds the playtest wasm and uploads the Pages
  artefact, and `actions/upload-pages-artifact` runs `gtar` on macOS, which the Macs do not have
  (the `main` docs builds failed on `macpro-1`): so on `main` it always runs on GitHub, as
  `docs deploy` does.
- **The test gate on the Macs.** `test (ubuntu-latest)` runs on the Mac pool whenever
  `USE_MAC` is `"true"`, without the dispatcher (it starts at the end of the run, so a free slot
  at the start says nothing). Its cost is a Mac's turn: when all three Macs are busy it queues
  behind them like any job, at most one shard's length, against the 8 to 12 minutes it queued
  for a hosted runner on 31 December 2026. `USE_MAC = "false"` sends it back to GitHub with the
  rest.
- **Packages on RBPC.** The runners have the system packages installed (build-essential, libudev,
  ALSA, Mesa's Vulkan drivers, cmake, clang, lld, binaryen, Node, rustup), so the apt steps are
  skipped there (`runner.environment == 'self-hosted'`).
- **The Macs.** They have the toolchain pre-installed: rustup with Rust 1.100.1 and the wasm32
  target, `wasm-bindgen` 0.2.131, binaryen, Node and Python. On them:
    - the apt steps are skipped (they run only when `runner.os == 'Linux'` on a hosted runner);
    - `setup-rust` first adds `~/.cargo/bin`, `/opt/homebrew/bin` and `/usr/local/bin` to `PATH`
      (a runner service may start without them), then its `rustup toolchain install` finds 1.100.1
      already there;
    - the `wasm`, `wasm-threads` and `docs build` jobs use the pre-installed `wasm-bindgen` when its version is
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
  directories, so separate `target/`s, and `install-tool` puts each runner's tools in its own
  tool cache; a runner's `.env` file can set `CARGO_BUILD_JOBS` to share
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
| PR 185: `docs` in `RBPC_JOBS` | 14 (6) | 8 (0) | 16 (7) | lint, wasm, docs build |
| FATE-159, pools free | 14 (11) | 3 (1) | 15 (12) | lint and shard 1 on RBPC; shards 2, 3 and wasm-threads on the Macs |
| FATE-159, pools busy | 19 (16) | 3 (1) | 20 (17) | nothing new: the dispatcher sends it all to GitHub |

Heavy means it holds a runner for minutes: the build, test and bench jobs, `docs build`, and
macOS on `main`. The rest (`changes`, the `test (ubuntu-latest)` check, the part 2 group checks,
`docs deploy`, and on a docs-only PR the native jobs with their steps skipped) take a runner for
seconds. FATE-145 traded parallelism for runners: 6 hosted runners for minutes, but a 42-minute
critical path. FATE-159 goes the other way, because the five self-hosted runners now take up to 5
heavy jobs of every run they have room for: with free pools a code PR holds 11 hosted runners
(shard 4, wasm, physics-bench, the two release builds, golden, visual, perf, spacetime, native
windows and docs build), each for less time, and when the pools are busy it holds up to 16 rather
than wait. The docs-only row counts `changes`, `docs route` and `docs build`.

#### FATE-159 part 2: fewer hosted jobs per PR

On 31 December 2026 all 20 of the account's hosted runners were busy with about 100 jobs
queued: some 12 open PRs each ran CI (19 jobs) and Docs (2). The jobs that hold a runner for
seconds still wait their turn in that queue (`test (ubuntu-latest)` queued 8 to 12 minutes to run
for 6 seconds). Part 2 takes three hosted jobs out of every code PR run:

| Change | Hosted jobs saved per PR run | Where it went |
| --- | --- | --- |
| `test (ubuntu-latest)` runs on a Mac when `USE_MAC` is `"true"` | 1 | the Mac pool (a few seconds of shell) |
| `docs build` moves into CI, dispatched by `changes`; `docs.yml` runs on `main` only | 1 (`docs route`), and `docs build` itself whenever a pool is free | the dispatcher's key `docs` |
| `web isolation` and `web sign-in` are one job | 1, and one checkout and playwright install | the same hosted runner, after `wasm-threads` (neither check is on the critical path: on the runs below they ended 5 to 25 minutes before `perf`) |

Jobs not merged, and why: `spacetime` with the web job (it would wait for `wasm` and
`wasm-threads`, and `spacetime` is required); `golden` or `visual` into `release tools` (`perf`
and `visual` need `release tools` to finish, so its job would end later and so would they); the
two release builds into one (the FATE-145 shape this part of FATE-159 undid, a 41-minute critical
path).

Measured (hosted and self-hosted count the jobs that ran, CI and Docs together; minutes run from
the first job's creation to the last job's end, so they include the queue):

| Run | Hosted jobs | Self-hosted jobs | Wall-clock minutes | Minutes queued, all jobs |
| --- | --- | --- | --- | --- |
| Before: PR 294 at `8460fc7` (CI 52886993472, Docs 52886993493) | 21 | 0 | 76.6 | 256 |
| Before: PR 276 at `f895a8a` (CI 52883497147, Docs 52883497299) | 20 | 1 (`lint`) | 81.8 | 319 |
| Expected after, pools busy | 18 | 1 (the gate) | | |
| Expected after, pools free (RBPC 4, Macs 3: 7 slots for 8 routable jobs) | 11 | 8 (7 routed, and the gate) | | |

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

With `native-macos` in `MAC_JOBS` it runs on the self-hosted Mac pool instead of `macos-latest` ([Runners](#runners-github-hosted-rbpc-and-the-macs)). It does not run on pull requests. GitHub's macOS runners are scarce: in December 2026 the macOS job often sat queued long after every other job had finished (about 5 minutes), once for 15 minutes before it was cancelled, and it needed restarts on most PRs. It was the main delay on every merge. Workers develop on Macs and build and test there before opening a PR, so pull requests keep macOS coverage.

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

Its second job, `activity soak` (FATE-67, the Phase 3 gate's row 8), runs `scripts/ci/activity-soak.sh` three times side by side, one job each: the 30-player yard (`server.yard30`, the scene of `activity.yard_skirmish` as a free run) with 30 bots, and the two MVP activities, `activity.scrapyard_brawl` and `activity.quarry_rush`, with a bot in each of their scenes' 12 slots. An activity's match ends after 10 or 12 minutes, so it runs with `--rematch`: when one closes, the next starts in the same process with the next seed. Each runs 216,000 ticks (an hour of game time) as fast as it runs, and fails unless the server exits 0, nothing panics, every tick runs and peak memory stays under 512 MB. The tables go to the run summary and `soak-out/<activity>/` to the `activity-soak-<activity>` artefacts. It always runs on `ubuntu-latest`, and on demand with `gh workflow run soak.yml -R raybello/fate -f activity_ticks=216000`.

The 30-player server load test (FATE-66) is `.github/workflows/load.yml`: every night at 04:30 UTC and on demand, always on `ubuntu-latest`. It hosts the yard with 30 bots, and in two more jobs Scrapyard Brawl and Quarry Rush with 12. It fails when the server needs over 10% more CPU per tick than the last good night's build, which it runs on the same runner. See [Load testing](load-testing.md).

The site is built with `mkdocs build --strict` (any warning, including a broken link, fails
it) by `docs build`: on a pull request the CI job of that name, on `main` the
`.github/workflows/docs.yml` job, both with the steps in `.github/actions/docs-build`
(FATE-159). On push to `main` `docs.yml` then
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
past that, so FATE-141 kept the total near 7 GB. Each distinct build has
one cache: since FATE-159 the Linux release builds are `release-native`
(client and servers) and `release-tools` (tools and the perf examples), and
golden and perf keep small caches of what they still compile (Mission 1's
autoplay test; the mesh bench and its wasm32-wasip1 build). Self-hosted
runners never run `rust-cache` (see [Self-hosted safety](#self-hosted-safety)) and keep their own `target/`. `setup-rust`
takes these inputs:

| Input | Default | Used by |
| --- | --- | --- |
| `cache-key` | none | One cache per job (the job id is added): `lint`, `wasm`, `wasm-threads` (registry only), `physics-bench`, `spacetime`, and the macOS and playtest builds |
| `shared-key` | none | One cache for a build: `test` for the four test shards (shard 1 saves), `release-native` and `release-tools` for the Linux release builds, `golden`, `perf`, `release-client` for the Windows build |
| `save` | `"true"` | `"false"` never saves; the playtest packages save nothing |
| `restore` | `"true"` | `"false"` skips the cache: the weekly scheduled run (Sundays at 05:00 UTC, so a clean build is still proven) and the self-hosted runners |
| `cache-targets` | `"true"` | `"false"` keeps the cargo registry only |

The `wasm-threads` job builds its nightly `-Z build-std` variants (about
1.7 GB) under the runner's temp directory (`BENCH_TARGET_ROOT`), outside
the cached `target/`.

```mermaid
flowchart LR
  test["test (shards share; 1/4 saves)"]
  lr["release-native, release-tools (the Linux release builds)"]
  gp["golden, perf (what they still compile)"]
  win["native (windows-latest): release-client"]
  own["own caches: lint, wasm, wasm-threads, physics-bench, spacetime, macOS"]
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
| Browser download | `[web] wasm_gz_mb` | 6.9 MB (spec ceiling 20 MB; 6.4 until FATE-136 part 3a, 6.8 until FATE-57) | yes | `gzip -9` of the served wasm-bindgen output (no name section) |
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
- **Five runs, the median p99:** the perf job runs `bench.vehicles30`,
  `bench.fleet30` and `bench.brawl30` five times each and checks the median
  p99 (`perf-check` takes several run reports, and `--fleet30-json` and
  `--brawl30-json` more than once). A shared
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
in the playtest report, download that artefact, then (a stack in
`fate_lobby_web_bg.wasm`, the online lobby, has its own `fate_lobby_web_bg.names.wasm` there):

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
