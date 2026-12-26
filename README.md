# Fate

[![CI](https://github.com/raybello/fate/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/raybello/fate/actions/workflows/ci.yml)
[![macOS](https://github.com/raybello/fate/actions/workflows/macos.yml/badge.svg?branch=main)](https://github.com/raybello/fate/actions/workflows/macos.yml)
[![Docs](https://github.com/raybello/fate/actions/workflows/docs.yml/badge.svg?branch=main)](https://raybello.github.io/fate/)

Fate is an open-world game about building, driving and wrecking alien vehicles,
written in Rust. One codebase compiles to WebAssembly for browsers and natively
for Windows, macOS, Linux and dedicated servers.

## Build

You need [rustup](https://rustup.rs). The pinned toolchain and the
`wasm32-unknown-unknown` target install themselves from `rust-toolchain.toml`.

```sh
cargo build --workspace            # native debug build
cargo test --workspace             # all unit and integration tests
cargo wasm                         # browser client, wasm-release profile
cargo run -p fate-client-native    # native client
```

See [docs/guides/building.md](docs/guides/building.md) for the full guide and
[docs/guides/ci.md](docs/guides/ci.md) for what CI checks.

## Layout

| Path | What lives there |
| --- | --- |
| `crates/` | The Cargo workspace: one `fate-<name>` crate per folder |
| `data/` | Balance data in RON |
| `assets/` | glTF models and textures, with credits in `assets/CREDITS.md` |
| `docs/` | The MkDocs documentation site |
| `tests/golden/` | Golden replays for determinism checks |

## Links

- Docs: <https://raybello.github.io/fate/> (source in `docs/`, see [Writing docs](docs/guides/writing-docs.md))
- Architecture: [docs/architecture/overview.md](docs/architecture/overview.md)
- Planning: the FATE project in Plane
