# Running

!!! abstract "Status"
    Phase 0 binaries only print their version. This page grows with FATE-16
    (headless runner) and FATE-17 (renderer bootstrap).

## Native

```sh
cargo run -p fate-client-native
cargo run -p fate-server-world
cargo run -p fate-server-activity
```

## Browser

FATE-17 adds the web shell and `tools/devserve`. The page must be served with
`Cross-Origin-Opener-Policy: same-origin` and
`Cross-Origin-Embedder-Policy: require-corp` so that WebAssembly threads work.

```mermaid
sequenceDiagram
  participant B as Browser
  participant S as devserve
  B->>S: GET /index.html
  S-->>B: COOP same-origin, COEP require-corp
  B->>S: GET fate_client_web_bg.wasm
  S-->>B: wasm (application/wasm)
  Note over B: crossOriginIsolated === true, so worker threads are allowed
```
