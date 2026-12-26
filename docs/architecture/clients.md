# Clients

!!! abstract "Status: skeleton"
    `fate-client-web and fate-client-native` exists as a crate skeleton (FATE-8). FATE-17 gives them a window, a canvas and a frame loop.

**Role:** thin shells: `client-web` is a wasm-bindgen cdylib for the browser and `client-native` a desktop binary. Both link every client-side crate.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).
