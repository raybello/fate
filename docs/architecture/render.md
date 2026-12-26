# render

!!! abstract "Status: Phase 0 bootstrap (FATE-17)"
    `fate-render` draws a lit, instanced scene on wgpu 31, natively (Metal,
    Vulkan, DX12) and in the browser (WebGPU, falling back to WebGL2), with a
    built-in debug overlay. Shadows, terrain materials and the rest of the
    Phase 1 renderer come in FATE-30.

**Role:** the hand-rolled wgpu renderer: WebGPU, WebGL2, Vulkan, Metal and DX12.

**Depends on:** `fate-core` (math) and `fate-world` (for `MeshData`); see the
[dependency rules](overview.md#dependency-rules).

??? warning "Differences from Plane (spec 06a §8)"
    - `RenderConfig` carries the initial drawable size (`width`, `height`), a
      `BackendPreference` (`Auto` or `Gl`, which forces WebGL2 in a browser), the
      MSAA sample count and vsync.
    - `Backend` has a sixth variant, `Gl`, for native OpenGL (Linux and Windows
      only; wgpu has no native GL on macOS).
    - `MeshData` lives in `fate-world` (`fate_world::MeshData`, re-exported by
      `fate-render`), so terrain meshing can produce it without depending on the
      renderer. It has builders for cuboids, spheres, cylinders and capsules,
      and `MeshData::from_shape` for physics shapes.
    - `Renderer::capture(frame)` renders into an offscreen texture and reads it
      back as RGBA8, natively only. The native client uses it for
      reproducible screenshots.
    - The overlay is part of the renderer: `Frame::text` draws with a built-in
      5×7 bitmap font and `Frame::rect` draws panels, so the backend and frame
      time show in screenshots on every platform.
    - `MaterialDesc` is `{ base_color, roughness, metallic, checker }`, where
      `checker` is a world-space checker cell size used by the ground plane.

## Screenshots

`smoke.pickup1` (one 700 kg frame and four motorised wheels, from
`fate-game`) stepped by the real sim at 60 Hz and drawn with render
interpolation. The overlay in the top-left corner shows the backend, the
smoothed frame time, the MSAA level, the tick and whether the page is
cross-origin isolated.

=== "Native (Metal)"

    ![Native client on Metal, 4x MSAA](../assets/img/render/native-metal.jpg)

    `fate-client-native --screenshot native.png --frames 300` on an M1 Pro.
    Screenshot mode advances exactly 1/60 s per frame, so the image is
    reproducible. The overlay reads 16.7 ms because of that fixed step.

=== "Web (WebGPU, Safari 26)"

    ![Web client on WebGPU in Safari 26](../assets/img/render/web-safari-webgpu.jpg)

    `http://127.0.0.1:8080/` from `scripts/devserve.py`. `ISOLATED YES` means
    `crossOriginIsolated` is true. Safari limits background windows to
    30 fps; this window was captured in the background.

=== "Web (WebGL2 fallback, Safari 26)"

    ![Web client forced to WebGL2 in Safari 26](../assets/img/render/web-safari-webgl2.jpg)

    The same page with `?backend=webgl2`. MSAA is off on WebGL2.

=== "Web (Chromium WebGPU and WebGL2)"

    ![Chromium WebGPU](../assets/img/render/web-chromium-webgpu.jpg)
    ![Chromium WebGL2](../assets/img/render/web-chromium-webgl2.jpg)

    Chromium 156 (Electron 45, Orca's embedded browser). That browser pane
    caps every animated canvas at about 15 fps, an empty 2D-canvas loop
    included, so the frame time here measures the pane and not the
    renderer.

## Frame

```mermaid
sequenceDiagram
  participant C as client loop
  participant A as core::App
  participant D as demo (client)
  participant R as Renderer
  participant G as GPU
  C->>A: run_frame(dt)
  Note over A: 0..5 fixed ticks:<br/>TickStart copies PrevTransform,<br/>scenario inputs, physics step,<br/>sync Transform from the body
  C->>D: frame(renderer, dt)
  D->>A: FrameTime.alpha
  D->>R: begin_frame(camera)
  D->>R: draw(mesh, material, interp(prev, cur, alpha))
  D->>R: text(overlay)
  C->>R: end_frame(frame)
  R->>R: sort draws by mesh,<br/>write instance + overlay buffers
  R->>G: one pass: instanced lit draws, then overlay rects
  R->>G: present
```

One render pass draws everything: the lit pipeline issues one instanced
`draw_indexed` per mesh, then the overlay pipeline draws every overlay
rectangle in one instanced call. Draws are grouped by `MeshId`, and each
instance carries its model matrix and material (6 × `vec4`, 96 bytes).

## API (spec 06a §8)

```rust
let mut r = Renderer::new(target, RenderConfig::new(w, h)).await?;  // Arc<Window> or SurfaceTarget::Canvas
let wheel = r.upload_mesh(&MeshData::cylinder(0.14, 0.40, 24));
let rubber = r.upload_material(&MaterialDesc::solid([0.03, 0.03, 0.035]));
let mut f = r.begin_frame(&camera);
f.draw(wheel, rubber, Mat4::from_rotation_translation(rot, pos));
f.draw_instanced(wheel, rubber, &transforms);
f.text(12.0, 12.0, 2.0, &format!("{} {:.1} MS", r.backend(), ms));
r.end_frame(f);                  // or r.capture(f) -> Image, natively
r.resize(w, h);
r.backend();                     // WebGpu | WebGl2 | Vulkan | Metal | Dx12 | Gl
```

Cameras: `Camera::look_at(eye, target)` is the plain value the renderer
takes. `OrbitCamera` (yaw, pitch, distance about a target) and `ChaseCamera`
(behind, above and to the right of a body, exponentially smoothed) produce
one each frame.

## Backends

| Platform | Picked | MSAA | Surface format | Notes |
| --- | --- | --- | --- | --- |
| macOS | Metal | 4× | `Bgra8UnormSrgb` | |
| Linux | Vulkan, else GL | 4× | sRGB when offered | `--backend gl` forces GL |
| Windows | DX12 or Vulkan, else GL | 4× | sRGB when offered | |
| Browser with WebGPU | WebGPU | 4× | `bgra8unorm` | sRGB encoded in the shader |
| Browser without WebGPU, or `?backend=webgl2` | WebGL2 | off | `rgba8unorm-srgb` | WebGL2 downlevel limits |

```mermaid
flowchart TD
  start["Renderer::new"] --> pref{"BackendPreference"}
  pref -->|Gl| gl["Instance: GL only"]
  pref -->|Auto, wasm32| detect{"navigator.gpu<br/>and an adapter?"}
  detect -->|yes| webgpu["WebGPU instance"]
  detect -->|no| webgl["WebGL2 instance"]
  pref -->|Auto, native| primary["Metal / Vulkan / DX12,<br/>GL as last resort"]
  gl & webgpu & webgl & primary --> dev["request_adapter(compatible_surface)<br/>request_device(webgl2 downlevel limits,<br/>raised to the adapter's resolution)"]
```

The device always asks for the WebGL2 downlevel limits, raised to the
adapter's texture size, so code that works on one backend works on all of
them. The Phase 0 pipelines use no compute shaders and no storage buffers.

## Shading

Lambert diffuse plus a GGX specular lobe for one directional light, a
hemisphere ambient term and exponential distance fog, then a Reinhard tone
map. With unit vectors \(n\) (normal), \(v\) (to the eye), \(l\) (to the sun),
\(h = \frac{l+v}{\lVert l+v \rVert}\) and roughness \(r\), \(\alpha = r^2\):

$$
L = \Big(\underbrace{(1-m)\frac{c}{\pi}}_{\text{Lambert}}
  + \underbrace{\frac{D\,G\,F}{4\,(n\cdot l)(n\cdot v)}}_{\text{GGX}}\Big)\,E_{\text{sun}}\,(n\cdot l)
  + \operatorname{mix}\!\big(A_{\text{ground}}, A_{\text{sky}}, \tfrac{1+n_y}{2}\big)\,c\,(1-\tfrac{m}{2})
$$

$$
D = \frac{\alpha^2}{\pi\big((n\cdot h)^2(\alpha^2-1)+1\big)^2},\quad
G = G_1(n\cdot v)\,G_1(n\cdot l),\ G_1(x)=\frac{x}{x(1-k)+k},\ k=\frac{(r+1)^2}{8},\quad
F = F_0 + (1-F_0)(1-h\cdot v)^5
$$

where \(c\) is the albedo, \(m\) the metallic factor and \(F_0 = \operatorname{mix}(0.04, c, m)\).
Fog blends towards the horizon colour by \(1 - e^{-0.0035\,d}\) at distance
\(d\) metres, so at 200 m it covers \(1 - e^{-0.7} \approx 50\%\). The clear colour is
the same horizon colour, so the ground fades into the sky.

Worked example: the pickup's top face (\(n = +Y\)) under the default sun
(\(l \approx (0.45, 0.8, 0.35)\) normalised, so \(n\cdot l = 0.81\)), with
albedo 0.8 in red and \(m = 0\), gets a diffuse red radiance of
\(0.8/\pi \times 3.2 \times 0.81 = 0.66\) and an ambient term of
\(0.20 \times 0.8 = 0.16\) (sky, since \(n_y = 1\)). That is 0.82 before the
specular lobe, and the tone map gives \(0.82 / 1.82 = 0.45\) linear.

## Debug overlay

`Frame::text(x, y, scale, s)` draws a dark panel, then one rectangle per lit
pixel of a built-in 5×7 bitmap font (upper case, digits and common
punctuation; `fate_render::text`). The two-line overlay used by the clients is
about 600 rectangles. Overlay colours are sRGB and are decoded when the
target is an sRGB format, so text looks the same on every backend.

## Budgets

| Budget (FATE-17) | Target | Measured |
| --- | --- | --- |
| Frame rate, this scene, M1 | 60 fps in Chrome WebGPU and WebGL2 | Native Metal: 59.3 fps with vsync, 202 fps (4.96 ms) without, 2560×1440 at 4× MSAA, release. In the browser, 30 fps in a background Safari 26 window, which is Safari's background cap. 60 fps in a foreground Chrome is not measured yet: there is no Chrome on the dev machine. |
| client-web wasm size | ≤ 8 MB gzip | 1.86 MB gzip (6.77 MB raw), `wasm-release`, no wasm-opt |

## Tests

- `fate-world`: the primitive meshes wind counter-clockwise outwards, have
  the right bounds, and every primitive `Shape` has a mesh.
- `fate-render`: the instance and overlay structs match the WGSL layouts,
  the camera projects its target to the centre with depth in 0..1, orbit and
  chase cameras behave, every overlay character has a glyph.
- The GPU path is checked by the screenshots above. CI has no GPU, so it
  builds both clients but does not render.
