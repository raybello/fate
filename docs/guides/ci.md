# Continuous integration

CI is GitHub Actions, in `.github/workflows/ci.yml`. It runs on every pull
request and on every push to `main`. A newer push to a PR cancels that PR's
older run.

## Jobs

```mermaid
flowchart LR
  trigger["push to main<br/>or pull request"] --> setup["setup-rust<br/>(toolchain from rust-toolchain.toml,<br/>Swatinem/rust-cache)"]
  setup --> lint["lint<br/>fmt + clippy -D warnings"]
  setup --> test["test<br/>ubuntu, macos"]
  setup --> wasm["wasm<br/>wasm-release + wasm-bindgen"]
  setup --> native["native<br/>ubuntu, macos, windows"]
  wasm --> size["wasm-size.sh<br/>gzip size in summary"]
  wasm --> art[("artefact<br/>fate-client-web, 7 days")]
  golden["golden<br/>replay tests/golden, diff hashes"]
  perf["perf<br/>(skipped until FATE-20)"]:::off
  classDef off stroke-dasharray: 4 4,color:#888
```

The jobs run in parallel. A green run looks like this:

![A green CI run with every job passing and golden and perf skipped](../assets/img/ci-green-run.png)

| Job | Runners | What it does |
| --- | --- | --- |
| `lint` | ubuntu | `cargo fmt --all --check`, `cargo clippy --workspace --all-targets -- -D warnings`, clippy on the wasm32 client, and `fate-tools docs-gen --check` (reference pages must match `data/*.ron`) |
| `test` | ubuntu, macos | `cargo test --workspace`, including the dependency-rule test in `fate-tools` |
| `wasm` | ubuntu | Builds `fate-client-web` for `wasm32-unknown-unknown` with the `wasm-release` profile, runs `wasm-bindgen --target web`, reports the gzip size and uploads `dist/web` as the `fate-client-web` artefact (kept 7 days) |
| `native` | ubuntu, macos, windows | Release build of `fate-client-native`, `fate-server-activity` and `fate-server-world` |
| `golden` | ubuntu | Builds `fate-sim-run` (release) and runs `scripts/ci/golden.sh`: replays every `tests/golden/*.fatereplay` and diffs its `.hashes`. A mismatch fails with the first diverging tick and a note that owner review is needed |
| `perf` | ubuntu | Placeholder, skipped. FATE-20 turns it on to compare the bench smoke run with `perf-budgets.toml` |

A second workflow, `.github/workflows/docs.yml`, builds the site with
`mkdocs build --strict` on every PR and push (`docs build`; any warning,
including a broken link, fails it). On push to `main` it then runs
`mkdocs gh-deploy --force` to publish the `gh-pages` branch to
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
```

To run `wasm-bindgen` yourself, install the CLI once, globally, at the version
in `Cargo.lock` (`cargo install wasm-bindgen-cli --version <v>`).

## Budgets

`scripts/ci/wasm-size.sh` prints the raw and `gzip -9` size of the wasm and
writes a table to the job summary. Once `perf-budgets.toml` exists (FATE-20),
it fails the job when the gzip size is above `[web] wasm_gz_mb`, which starts
at 20 MB. FATE-20 also adds the sim step-time and memory budgets to the `perf`
job. Shared runners are noisy, so timing budgets fail only when exceeded by
more than 15%.

## Branch protection

The owner or Tiny turns this on in the repository settings, under Branches,
with a rule for `main`:

- Require a pull request before merging.
- Require these status checks to pass: `lint`, `test (ubuntu-latest)`,
  `test (macos-latest)`, `wasm`, `native (ubuntu-latest)`,
  `native (macos-latest)` and `native (windows-latest)`. Add `golden` now, and
  `perf` when it stops being a placeholder, and `docs build`.
- Require branches to be up to date before merging.
- Do not allow force pushes to `main`.
