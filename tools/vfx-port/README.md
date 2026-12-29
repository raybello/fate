# vfx-port

Ports effects from the [00GameDevs VFX Library](https://github.com/00vchannel/00GameDevs-VFX-Library)
(MIT) to Fate (FATE-105). The library draws each effect with Three.js
`ShaderMaterial`s; this tool turns each draw into WGSL and Fate data.

It is a standalone crate, excluded from the workspace, so CI never builds it.
Its outputs are committed:

- `crates/render/src/vfx/ported/<id>/<n>.vert.wgsl`, `<n>.frag.wgsl`: each
  draw's GLSL rewritten as GLSL 4.50 (uniforms in one std140 block, explicit
  locations, textures in group 1) and translated by naga, with the library's
  MIT and Three.js notices on top;
- `crates/render/src/vfx/ported/<id>/draws.json`: uniform layout, vertex
  inputs, blend and depth state, draw order and starting uniform values;
- `crates/render/src/vfx/ported/mod.rs`: the registry the renderer compiles in;
- `crates/render/src/vfx/ported_post/impact-frame/`: the impact-frame passes;
- `assets/vfx/<id>.vfxgeo`: the draws' vertex, instance and index data.

## Regenerate

```sh
git clone https://github.com/00vchannel/00GameDevs-VFX-Library /tmp/vfx-lib
cd /tmp/vfx-lib && npm install --no-save three@0.187.0
node <repo>/tools/vfx-port/dump.mjs smoke-puff smoke-column steam-jet energy-burst \
  fire-explosion shockwave dust-devil astral-gate energy-vortex soul-siphon \
  crimson-slash-hit
node <repo>/tools/vfx-port/dump_meteor.mjs     # also writes the meteor scene graph
node <repo>/tools/vfx-port/dump_impact.mjs
cd <repo>/tools/vfx-port
cargo run --release -- /tmp/fate-vfx-src/dump ../.. <id>...
# crimson-slash-hit is dumped with Fate's colours and linear output
# (`options` in dump.mjs); its atlas and timeline are hand-ported in
# crates/render/src/vfx/crimson.rs.
cargo run --release -- post /tmp/fate-vfx-src/dump/impact-frame.json ../..
```

Then recapture the catalogue (`cargo run -p fate-tools -- vfx-capture --all`)
and run `fate-tools docs-gen`. Delete the clone afterwards.

The catalogue's library-preview images (`docs/assets/vfx/<id>-library.png`)
are the library's own rendering at the still's time and camera.
`library-preview.html` does this for plasma-bolt (FATE-49) and
crimson-slash-hit (FATE-130): copy it into the
clone, serve the clone (`python3 -m http.server 8765 --bind 127.0.0.1`), open
`http://127.0.0.1:8765/library-preview.html?id=plasma-bolt` in a browser and
save the canvas (`canvas.toDataURL()`).

The meteor-strike scene graph and test fixture (`graph.json`,
`crates/render/src/vfx/testdata/meteor-fixture.json`) are trimmed from
`/tmp/fate-vfx-src/dump/meteor-graph.json`; see `docs/architecture/vfx.md`.

## WebGPU validation

naga accepts some WGSL that Chrome's compiler rejects: derivatives
(`fwidth`, `dpdx`, `dpdy`, and the implicit ones in `textureSample`,
`textureSampleBias` and `textureSampleCompare`) in control flow that depends
on a varying. WebGPU
treats them as undefined there, as some GPUs do. `src/uniform.rs` handles it:

- `PATCHES` rewrite the library's GLSL to take such a derivative, or texture
  sample, at the top of `main`, with the same value (dust-devil's column,
  impact-frame, crimson-slash-hit's draws 0 to 2), before translation;
- `check` fails the port when a translated fragment shader still reaches a
  derivative from divergent flow. Add a patch for that effect; never turn the
  check off with a `diagnostic` directive.

To check the committed shaders in a real WebGPU browser:

```sh
python3 tools/vfx-port/webgpu-check.py          # stages into /tmp/fate-wgsl
cd /tmp/fate-wgsl && python3 -m http.server 8766 --bind 127.0.0.1
# open http://127.0.0.1:8766/webgpu-check.html; window.RESULT has the errors
```

`cargo test` checks every committed fragment shader with `uniform::check`.
The workspace runs the same check in CI, through
`crates/render/tests/vfx_shaders.rs`. That test includes `src/uniform.rs`
and also checks every shader against WebGL2's downlevel binding limits.
`FATE_UNIFORM_BAD=<file>:<file> cargo test known_bad` checks that given
shaders fail (the two that WebGPU rejected before the fix do).
