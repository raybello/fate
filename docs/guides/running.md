# Running

## Clients

The native and browser clients show the Phase 0 renderer demo. See
[Running web and native](running-web-and-native.md) for the commands, URL
flags, the cross-origin-isolated dev server and the browsers checked.

```sh
cargo run -p fate-client-native                      # native window, smoke.pickup1
scripts/web-build.sh && scripts/devserve.py          # http://127.0.0.1:8080/
```

## Servers

Phase 0 server binaries only print their version.

```sh
cargo run -p fate-server-world
cargo run -p fate-server-activity
```

## Headless

`fate-sim-run` runs scenarios without a window; see
[Headless runner](headless-runner.md).
