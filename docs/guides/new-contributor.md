# New contributor: build, run and extend

A walk-through from a fresh clone to a change of your own: build the native and web clients, run
an activity server with players, start the dev backend, and add a scenario. The Phase 3 gate's
lead dry run follows this page; every command here works on `main`.

```mermaid
flowchart LR
  a["1 Toolchain"] --> b["2 Build native"]
  b --> c["3 Build web"]
  c --> d["4 A server and players"]
  d --> e["5 The dev backend"]
  e --> f["6 Add a scenario"]
  f --> g["7 Check and open a PR"]
```

## 1. Toolchain

- **Rust:** install [rustup](https://rustup.rs). `rust-toolchain.toml` pins the release and the
  `wasm32-unknown-unknown` target, and the first `cargo` command installs them.
- **wasm-bindgen CLI**, at the exact version in `Cargo.lock` (0.2.131 today):
  `cargo install wasm-bindgen-cli --version 0.2.131 --locked`.
- **Python 3** for the local web server and some CI scripts.
- **Linux:** `sudo apt-get install libudev-dev` (gamepads).

More in [Building](building.md).

## 2. Build and run native

```sh
cargo build --release -p fate-client-native -p fate-server-activity -p fate-tools
cargo run --release -p fate-client-native                          # a scene, scripted driving
cargo run --release -p fate-client-native -- --play --scene smoke.pickup1   # drive it yourself
cargo run --release -p fate-tools --bin fate-sim-run -- --list     # every scenario
```

[Running](running.md) has the client's flags, and [Controls](controls.md) the keys and gamepad.

## 3. Build and run web

```sh
scripts/web-build.sh          # dist/web: the wasm, the page and the streamed assets
scripts/devserve.py           # http://127.0.0.1:8080/, cross-origin isolated
```

Open <http://127.0.0.1:8080/?play=1&scene=smoke.pickup1>. The page must say `crossOriginIsolated` is
true. [Running web and native](running-web-and-native.md) has the URL flags.

## 4. A local server and players

**An activity server with bots** (the server alone, 30 bots, a whole match, metrics on
`:9100`):

```sh
target/release/fate-server-activity --activity activity.yard_skirmish --metrics 127.0.0.1:9100
```

**The network, with two clients.** `fate-dev-server` runs the whole wire protocol at 60 Hz over a
synthetic 30-vehicle world, with a self-signed certificate it prints the hash of:

```sh
cargo run --release -p fate-transport --bin fate-dev-server -- --port 4433 --ws-port 4434
# in two more terminals, with the hash it printed:
cargo run --release -p fate-transport --bin fate-dev-client -- --hash <SHA-256>
cargo run --release -p fate-transport --bin fate-dev-client -- --hash <SHA-256>
```

Each client prints its transport, snapshots, ping and loss every 5 s. The browser probe joins the
same server: `scripts/transport-web-build.sh`, then `node scripts/transport-web.mjs` (needs
`playwright-core` and Chrome). See [Transport](../architecture/transport.md) and
[Dev certificates](dev-certs.md).

**A real match.** `fate-server-activity --listen` hosts real players and prints its certificate's
hash; two clients with different tokens make a duel:

```sh
target/release/fate-server-activity --activity activity.net_duel --listen 127.0.0.1:4433
# in two more terminals, with the hash it printed:
target/release/fate-client-native --join 127.0.0.1:4433 --join-hash <SHA-256> --join-token alice
target/release/fate-client-native --join 127.0.0.1:4433 --join-hash <SHA-256> --join-token bob
```

The web client joins with `?join=127.0.0.1:4433&hash=<SHA-256>&token=carol`.
[Run an activity server](run-server.md#play-a-networked-match) has the other activities and flags.

## 5. The dev backend

The persistent store is a SpacetimeDB module. [Dev backend](dev-backend.md) starts a local
SpacetimeDB, publishes the module and points the clients and tools at it.
[Admin tools](admin-tools.md) covers registering server keys, and
[Matchmaking](../architecture/matchmaking.md#running-one) runs the orchestrator against it.

**The whole stack in Docker:** `scripts/dev-stack.sh up` runs SpacetimeDB, an S3 store
(SeaweedFS), the server keys, the orchestrator, a bot match that uploads its replay, and Caddy;
`scripts/dev-stack.sh test` checks it end to end. See [The dev stack](dev-stack.md).

## 6. Add a scenario

Scenarios register themselves from their own file: no central list to edit.

1. Create `crates/game/src/scenarios/hello.rs`:

    ```rust
    //! `test.hello`: one box dropped on a slab, the smallest scene.

    use fate_core::{App, InputFrame, Tick, Vec3};
    use fate_sim::{BodyDesc, BodyKind, ColliderDesc, Isometry, PhysicsWorld, Shape};

    use super::Scenario;
    use crate::physics::{self, Physics};

    /// See the module docs.
    #[derive(Default)]
    pub struct Hello;

    impl Scenario for Hello {
        fn id(&self) -> &'static str {
            "test.hello"
        }
        fn description(&self) -> &'static str {
            "one box dropped on a slab"
        }
        fn default_ticks(&self) -> u32 {
            300
        }
        fn build(&mut self, app: &mut App, _seed: u64) {
            physics::install(app);
            let (ground, slab, b, cube) = {
                let mut p = app.world.resource_mut::<Physics>();
                let w = &mut p.world;
                let ground = w.add_body(&BodyDesc {
                    kind: BodyKind::Fixed,
                    pos: Vec3::new(0.0, -0.5, 0.0),
                    ..Default::default()
                });
                let slab = Shape::Cuboid(Vec3::new(10.0, 0.5, 10.0));
                w.add_collider(ground, &ColliderDesc::new(slab.clone()));
                let b = w.add_body(&BodyDesc {
                    pos: Vec3::new(0.0, 3.0, 0.0),
                    ..Default::default()
                });
                let cube = Shape::Cuboid(Vec3::splat(0.4));
                w.add_collider(b, &ColliderDesc::new(cube.clone()));
                (ground, slab, b, cube)
            };
            let _ = physics::track(app, ground, BodyKind::Fixed, vec![(slab, Isometry::IDENTITY)]);
            let _ = physics::track(app, b, BodyKind::Dynamic, vec![(cube, Isometry::IDENTITY)]);
        }
        fn inputs(&mut self, _tick: Tick) -> Vec<InputFrame> {
            vec![InputFrame::default()]
        }
    }

    /// This module's scenarios, for the registry.
    pub(super) fn scenarios() -> Vec<super::Factory> {
        vec![|| Box::new(Hello)]
    }
    ```

2. Run it headless, then see it:

    ```sh
    cargo run --release -p fate-tools --bin fate-sim-run -- --scenario test.hello --report text
    cargo run --release -p fate-client-native -- --scene test.hello
    ```

3. Optionally record a golden replay, so CI keeps it deterministic: see
   [Headless runner](headless-runner.md). Adding a golden is fine; changing an existing one's
   hashes needs review.

Other extension points (activities, docs-gen tables, assets) follow the same rule of
self-registration: see [Contributing](contributing.md#avoiding-conflicts).

## 7. Check and open a pull request

```sh
cargo fmt --check
cargo clippy -p <the crates you changed> --all-targets -- -D warnings
```

CI is the gate: push, open the PR ready for review, and let CI run the tests, goldens, perf and
visual checks ([CI](ci.md)). Balance numbers go in `data/*.ron`, docs in the same PR
([Writing docs](writing-docs.md)).

## Where each Phase 3 crate and binary is documented

| Crate or binary | Architecture | How to run it |
| --- | --- | --- |
| `fate-net` (wire protocol, prediction, interpolation) | [net](../architecture/net.md), [Net protocol](../architecture/net-protocol.md), [Prediction](../architecture/prediction.md), [Interpolation](../architecture/interpolation.md) | `cargo test -p fate-net`; `cargo run --release -p fate-net --example net_bench` |
| `fate-transport`, `fate-dev-server`, `fate-dev-client` | [Transport](../architecture/transport.md) | Step 4 above; [Dev certificates](dev-certs.md) |
| `fate-server-activity` | [Activity server](../architecture/server-activity.md), [Lag compensation](../architecture/lag-compensation.md), [Servers](../architecture/servers.md) | [Run an activity server](run-server.md), [Load testing](load-testing.md) |
| `fate-server-world` | [Servers](../architecture/servers.md) (a skeleton until Phase 4) | `cargo run -p fate-server-world` |
| `fate-tools orchestrator` | [Matchmaking](../architecture/matchmaking.md) | [Matchmaking: Running one](../architecture/matchmaking.md#running-one) |
| `fate-meta`, `fate-meta-spacetime` (store, sign-in, loot) | [meta](../architecture/meta.md), [Persistence](../architecture/persistence.md), [Accounts and sign-in](../architecture/auth.md), [Loot rolls](../architecture/loot.md) | [Dev backend](dev-backend.md), [Admin tools](admin-tools.md) |
| `fate-client-native`, `fate-client-web` | [Clients](../architecture/clients.md) | [Running](running.md), [Running web and native](running-web-and-native.md) |
| Web deploy | [ADR 0014](../adr/0014-web-hosting.md) | [Release](release.md) |
