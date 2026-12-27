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
  fire-explosion shockwave dust-devil astral-gate energy-vortex soul-siphon
node <repo>/tools/vfx-port/dump_meteor.mjs     # also writes the meteor scene graph
node <repo>/tools/vfx-port/dump_impact.mjs
cd <repo>/tools/vfx-port
cargo run --release -- /tmp/fate-vfx-src/dump ../.. <id>...
cargo run --release -- post /tmp/fate-vfx-src/dump/impact-frame.json ../..
```

Then recapture the catalogue (`cargo run -p fate-tools -- vfx-capture --all`)
and run `fate-tools docs-gen`. Delete the clone afterwards.

The catalogue's library-preview images (`docs/assets/vfx/<id>-library.png`)
are the library's own rendering at the still's time and camera.
`library-preview.html` does this for plasma-bolt (FATE-49): copy it into the
clone, serve the clone (`python3 -m http.server 8765 --bind 127.0.0.1`), open
`http://127.0.0.1:8765/library-preview.html?id=plasma-bolt` in a browser and
save the canvas (`canvas.toDataURL()`).

The meteor-strike scene graph and test fixture (`graph.json`,
`crates/render/src/vfx/testdata/meteor-fixture.json`) are trimmed from
`/tmp/fate-vfx-src/dump/meteor-graph.json`; see `docs/architecture/vfx.md`.

## WebGPU validation

naga accepts some WGSL that Chrome's compiler rejects: derivatives
(`fwidth`, `dpdx`, `dpdy`) in control flow it cannot prove uniform. The tool
adds `diagnostic(off, derivative_uniformity);` to every fragment shader that
uses one (GLSL on WebGL, which the library targets, allows them). To check
the committed shaders in a real WebGPU browser:

```sh
python3 tools/vfx-port/webgpu-check.py          # stages into /tmp/fate-wgsl
cd /tmp/fate-wgsl && python3 -m http.server 8766 --bind 127.0.0.1
# open http://127.0.0.1:8766/webgpu-check.html; window.RESULT has the errors
```
