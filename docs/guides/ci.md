# Continuous integration

CI is GitHub Actions, in `.github/workflows/ci.yml`. It runs on every pull
request and on every push to `main`. A newer push to a PR cancels that PR's
older run. The macOS build and tests are in their own workflow,
`.github/workflows/macos.yml`, which does **not** run on pull requests (see
[macOS](#macos)).

## Jobs

```mermaid
flowchart LR
  trigger["push to main<br/>or pull request"] --> setup["setup-rust<br/>(toolchain from rust-toolchain.toml,<br/>Swatinem/rust-cache)"]
  setup --> lint["lint<br/>fmt + clippy -D warnings"]
  setup --> test["test<br/>ubuntu"]
  setup --> wasm["wasm<br/>wasm-release + wasm-bindgen"]
  setup --> native["native<br/>ubuntu, windows"]
  wasm --> size["wasm-size.sh<br/>gzip size in summary"]
  wasm --> art[("artefact<br/>fate-client-web, 7 days")]
  setup --> wt["wasm-threads (optional)<br/>nightly build-std"]
  setup --> pbench["physics-bench<br/>linux + wasm32 hashes"]
  pbench --> part[("artefact<br/>physics-bench, 30 days")]
  golden["golden<br/>replay tests/golden, diff hashes"]
  wasm --> perf["perf<br/>step time, RSS, wasm gz, docs build,<br/>terrain meshing<br/>vs perf-budgets.toml"]
```

The jobs run in parallel. A green run looks like this:

![A green CI run with every job passing and golden and perf skipped](../assets/img/ci-green-run.png)

| Job | Runners | What it does |
| --- | --- | --- |
| `lint` | ubuntu | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, clippy on the wasm32 client, and `fate-tools docs-gen --check` (reference pages must match `data/*.ron`) |
| `test` | ubuntu | `cargo test --workspace`, including the dependency-rule test in `fate-tools` |
| `wasm` | ubuntu | Builds `fate-client-web` for `wasm32-unknown-unknown` with the `wasm-release` profile, runs `wasm-bindgen --target web`, copies `index.html`, reports the gzip size and uploads `dist/web` as the `fate-client-web` artefact (kept 7 days). The artefact is a runnable page: unzip it and serve it with `scripts/devserve.py --dir <dir>` |
| `native` | ubuntu, windows | Release build of `fate-client-native`, `fate-server-activity` and `fate-server-world`. macOS is in `macos.yml`, below |
| `physics-bench` | ubuntu | Runs `bench.vehicles30` (3,600 ticks) natively and as wasm32-wasip1 under Node, and checks both against `crates/sim/benches/vehicles30.hashes`. Uploads the JSON reports as the `physics-bench` artefact (kept 30 days). Timing is not gated here; see [Physics benchmark](../specs/physics-benchmark.md) |
| `golden` | ubuntu | Builds `fate-sim-run` (release) and runs `scripts/ci/golden.sh`: replays every `tests/golden/*.fatereplay` and diffs its `.hashes`. A mismatch fails with the first diverging tick and a note that owner review is needed |
| `wasm-threads` | ubuntu | Optional, not required (ADR 0003). Installs the pinned `nightly-2026-08-21` with `rust-src`, runs `scripts/web-build-bench.sh` (the four threads/SIMD spike variants, the threaded ones with `-Z build-std`), checks the threaded module carries the wasm-bindgen-rayon pool, and uploads `dist/web` as `fate-threads-spike` (7 days) |
| `perf` | ubuntu, after `wasm` | Runs the benchmark scenario for 600 ticks, runs the terrain meshing benchmark natively and as wasm32-wasip1 under Node (FATE-27) and the terrain edit benchmark (collider work and dig spike, FATE-29), times `mkdocs build --strict`, takes the wasm from the `wasm` artefact, and runs `fate-tools perf-check` against `perf-budgets.toml`. Posts the table to the run summary and stores `perf-result` (90 days) |

## macOS

`native (macos-latest)` lives in `.github/workflows/macos.yml`. It builds the client and both servers in release, then runs `cargo test --workspace`. It runs:

- on every push to `main`,
- every night at 04:00 UTC,
- on demand: `gh workflow run macos.yml -R raybello/fate`.

It does not run on pull requests. macOS runners are scarce: in December 2026 the macOS job often sat queued long after every other job had finished (about 5 minutes), once for 15 minutes before it was cancelled, and it needed restarts on most PRs. It was the main delay on every merge. Workers develop on Macs and build and test there before opening a PR, so pull requests keep macOS coverage.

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

`Swatinem/rust-cache@v2` caches `~/.cargo` and `target/` per job type. Only
runs on `main` save the cache; pull requests restore from it.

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
| Browser download | `[web] wasm_gz_mb` | 7.5 MB (spec ceiling 20 MB) | yes | `gzip -9` of the served wasm-bindgen output (no name section) |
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
