# Building

## Toolchain

Install [rustup](https://rustup.rs). `rust-toolchain.toml` pins the exact
stable release with `rustfmt`, `clippy` and the `wasm32-unknown-unknown`
target; rustup installs them on the first `cargo` command in the repo. Use the
shared toolchain in `~/.cargo`; don't install private copies per worktree.

## Native

```sh
cargo build --workspace
cargo run -p fate-client-native
cargo run -p fate-server-world
cargo run -p fate-tools --bin fate-sim-run
```

On Linux, the native client's gamepad support (gilrs) needs the udev headers:
`sudo apt-get install libudev-dev` (Debian and Ubuntu) or `sudo dnf install systemd-devel` (Fedora).
macOS and Windows need nothing extra.

The dev profile keeps only line tables (`debug = "line-tables-only"`) so
`target/` stays small. Release builds use thin LTO.

## Browser (wasm32)

```sh
cargo wasm   # alias for: build -p fate-client-web --target wasm32-unknown-unknown --profile wasm-release
```

The `wasm-release` profile optimises for size (`opt-level = "s"`, full LTO).
`scripts/web-build.sh` runs that build, then wasm-bindgen and (if installed)
wasm-opt, into `dist/web`; see [Running web and native](running-web-and-native.md).

!!! warning "wasm-bindgen CLI version"
    The `wasm-bindgen` CLI must match the `wasm-bindgen` crate in `Cargo.lock`
    exactly: **0.2.131** today. One shared copy lives in `~/.cargo/bin`:

    ```sh
    cargo install wasm-bindgen-cli --version 0.2.131 --locked
    wasm-bindgen --version   # wasm-bindgen 0.2.131
    ```

    `scripts/web-build.sh` refuses a mismatched CLI. When the crate pin moves,
    reinstall the shared CLI in the same PR.
`.cargo/config.toml` turns on SIMD128 for wasm32. Threads (`+atomics`) need
nightly and are decided in FATE-18.

## Checks

These are the checks CI runs (see [ci.md](ci.md) for the full list):

```sh
cargo fmt --all --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
cargo build -p fate-client-web --target wasm32-unknown-unknown
```

## Docs

The docs site builds with MkDocs; see [Writing docs](writing-docs.md).
Reference tables are generated from `data/*.ron`:

```sh
cargo run -p fate-tools -- docs-gen          # regenerate docs/reference/generated/
cargo run -p fate-tools -- docs-gen --check  # what CI runs
```

## Disk

A full debug build of the skeleton is a few hundred MB; the budget is 3 GB.
Run `cargo clean` when you finish a piece of work.
