# Architecture

!!! info "Source"
    Carried over from the owner's design plan in Plane, page "01a · Architecture and design plan (part 1: tech)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

Every build runs the same simulation crates: the browser client, the desktop client, the activity servers and the offline tools. Physics and game rules therefore cannot drift apart between client and server.

## Language and toolchain
- Rust for everything, built for wasm32-unknown-unknown (browser, through wasm-bindgen) and natively (desktop and servers).
- Why not C++: C++ with Emscripten is just as fast and is Jolt's home language. Rust wins on one build tool (cargo), safer threading, and compiler errors that AI agents can fix on their own. Switch to C++ only if Jolt wins the physics benchmark and its Rust bindings prove painful.
- Threads in the browser: WebAssembly threads need SharedArrayBuffer, which needs the page to be cross-origin isolated (the Cross-Origin-Opener-Policy: same-origin and Cross-Origin-Embedder-Policy: require-corp or credentialless headers). Serve every asset from your own origin, and plan sign-in and payment pages so they work without embedding third-party frames.
- Thread plan: the main thread handles input and submits rendering; a worker pool runs physics, terrain generation and meshing, packet decoding and audio mixing.
- SIMD: turn on WebAssembly SIMD (supported in all major browsers since Safari 16.4).
- Large worlds: 32-bit floats lose precision a few kilometres from the origin. Use a floating origin that re-centres the world every 1 to 2 km, or double-precision physics if the benchmark shows it is affordable.

## Rendering

| Option | Fit | Verdict |
| --- | --- | --- |
| Hand-rolled on wgpu | One API for WebGPU, WebGL2, Vulkan, Metal and DX12; all data stays inside WebAssembly | Recommended |
| Bevy (Rust engine) | Full engine on wgpu with a large ecosystem; heavier and opinionated | Good second choice |
| three.js or Babylon.js | Mature, but in JavaScript, so hundreds of part transforms cross the WebAssembly boundary every frame | Not for this game |
| Unity, Unreal, Godot web export | Large downloads, weak browser threading | Ruled out by the brief |

The art style is stylized, so the renderer needs only a narrow feature set: chunked terrain with material blending, instanced vehicle parts, cascaded shadows, simple physically based shading, decals for damage and dirt, particles, sky and fog, and distance-based level of detail. Use bevy_ecs on its own as the entity system without the rest of Bevy.

WebGPU ships in Chrome and Edge 144, Firefox 141 on Windows and Safari 26, but not yet in Linux browsers ([web.dev](https://web.dev/blog/webgpu-supported-major-browsers)). wgpu falls back to WebGL2 there, so keep compute shaders optional and do terrain meshing on CPU workers.

## Code layout

| Crate | Owns |
| --- | --- |
| core | Math, entity system, the fixed 60 Hz step with interpolated rendering |
| sim | Physics wrapper, vehicle assembly from parts, joints, damage and part breakage |
| world | Procedural generation, voxel edits, meshing, chunk streaming, colliders |
| net | Protocol, snapshot compression, prediction and reconciliation |
| game | Rules, missions, alien abilities, weapons, loot tables |
| render, audio, ui | Drawing, sound, menus and HUD |
| client-web, client-native | Thin shells for browser and desktop |
| server-activity, server-world | Real-time servers for activities and shared worlds |
| tools | Headless simulation runner, replay viewer, balance simulator |

Parts are authored as glTF models with named collision hulls and joint anchors, plus a data file per part for mass, stat links and perk slots.

*[Diagram not included: the architecture diagram did not come through.]*

Clients talk to activity and world servers for anything moving, to SpacetimeDB for anything kept, and to LiveKit for voice; activity servers report match results to SpacetimeDB, which rolls the loot.
