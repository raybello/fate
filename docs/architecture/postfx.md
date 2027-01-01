# Rendering: post-processing and camera optics

`fate-render` runs a configurable post-processing frame graph between the HDR
scene pass and swapchain presentation, paired with physically-based cinema
camera optics. The full gameplay post stack stays inside **1.5 ms** on the
desktop reference GPU and **2.5 ms** on web (WebGPU) at 1080p so Fate holds
60 fps minimum.

## Frame graph

```mermaid
flowchart LR
  hdr["HDR scene (Rgba16Float, linear depth in .a)"] --> impact["Impact frame (optional)"]
  impact --> vol["Volumetric: quarter-res ray-march + temporal history (god rays on Low)"]
  impact --> dof["DoF: half-res CoC + Vogel bokeh + composite (skipped in gameplay)"]
  dof --> bloom["Bloom: Karis prefilter + 13-tap down ×n + 9-tap tent up ×n"]
  bloom --> exp["Auto-exposure: 1×1 GPU temporal log-average"]
  vol --> tm["Tone map + lens: volumetric add, exposure, radial CA, bloom mix, ACES, vignette, sRGB, grain"]
  exp --> tm
  tm --> slot["Custom post slot (LDR ping-pong)"]
  slot --> present["Present: FXAA + overlay + egui"]
```

### Quality tiers and GPU governor

| Tier | Bloom mips | Target |
| --- | --- | --- |
| `Low` | 3 (or off) | Low preset / fallback when GPU exceeds budget |
| `Medium` | 4 | Default 60 fps target (desktop & web) |
| `High` | 6 | High-end desktop & cinematics |

When `PostConfig::auto_quality` is enabled, `QualityGovernor` tracks an EMA of
non-overlapping post-stack GPU time (`RenderStats::post_ms`) and total GPU
frame time (`RenderStats::gpu_frame_ms`), stepping down after 30 consecutive
over-budget frames and stepping back up only after 120 frames well under
budget with a 60-frame cooldown.

## Physically-based bloom

Bloom uses a COD:AW 13-tap downsample chain (`shaders/bloom.wgsl`) with a
gentle Karis average on the prefilter pass to suppress sub-pixel fireflies
without clipping bright emitters (night lamps, sparks, muzzle flash, power
cells, alien glow), followed by a 9-tap tent upsample chain.

In `shaders/tonemap.wgsl`, the mip sum is normalized by `1 / active_mips` and
blended via an energy-conserving `mix(c, bloom_avg, scatter)` (with optional
procedural lens dirt), preserving uniform daylight radiance while scattering
natural halos around high-radiance emitters.

| Parameter (`data/graphics.ron`) | Default | Meaning |
| --- | --- | --- |
| `bloom_threshold` | `0.0` | Threshold-free HDR scatter (soft knee when `> 0`) |
| `bloom_knee` | `0.5` | Soft knee width around `bloom_threshold` |
| `bloom_intensity` | `0.12` | Energy-conserving scatter mix weight |

### Before and after (PR 1 + PR 2: bloom & lens)

| Scene | Post off | Bloom + lens on | Hit / explosion CA spike |
| --- | --- | --- | --- |
| `render.showcase` (dusk) | ![Showcase off](../assets/img/postfx/showcase-dusk-off.png) | ![Showcase on](../assets/img/postfx/showcase-dusk-on.png) | ![CA spike](../assets/img/postfx/lens-ca-spike.png) |
| `world.sandbox` (night, 22:00) | ![Sandbox night off](../assets/img/postfx/sandbox-night-off.png) | ![Sandbox night on](../assets/img/postfx/sandbox-night-on.png) | — |

## Chromatic aberration, vignette, film grain and auto-exposure

All four effects are fused into `shaders/tonemap.wgsl` plus a 1×1 GPU temporal
exposure pass (`shaders/exposure.wgsl`), adding only ~0.09–0.15 ms at 1080p:

| Effect | Default (gameplay) | Behaviour |
| --- | --- | --- |
| Radial chromatic aberration | `intensity = 0.0018` | Zero at screen centre, quadratic `r^2` edge split; spikes on hits/explosions (`trigger_ca_spike`) and rises in the spark (wreck) state |
| Vignette | `intensity = 0.18`, `smoothness = 0.45` | Linear-space radial falloff before ACES |
| Film grain | `intensity = 0.022`, `response = 1.5` | Temporal interleaved gradient noise, weighted toward shadows `(1 - luma)^response` |
| Auto-exposure | `key = 0.18`, `0.55..1.85×` | 1×1 GPU log-average from smallest bloom mip with asymmetric `speed_up = 3.0` / `speed_down = 1.5` |

## Camera optics and Depth of Field

`fate_render::optics` models cinema camera optics on a **Super 35** sensor
(`24.89 × 18.66 mm`, engine-wide default; Full Frame `36 × 24 mm` optional).
Presets blend smoothly over **0.3 s** on mode switches, and focus distance
tracks through a critically-damped spring (`speed 5–8`) with a small dead zone
so the background never breathes.

### Mode presets

| Parameter | Active gameplay | Dialogue / over-the-shoulder | Cutscenes / cinematics | Photo mode |
| --- | --- | --- | --- | --- |
| Sensor | Super 35, 24.89 × 18.66 mm (Full Frame 36 × 24 option) | same | same | same |
| Focal length | 24 to 35 mm (default 28 mm, FOV matched to 60°) | 40 to 55 mm (default 48 mm) | 35 to 85 mm (up to 135 mm) | 16 to 200 mm slider |
| Aperture | f/5.6 to f/11 or DoF off (default f/8, off) | f/2.8 to f/4 (default f/3.2) | f/1.4 to f/2.8 (default f/2.0) | f/1.2 to f/16 slider |
| Max blur radius (CoC, 1080p) | 1 to 3 px (default 2 px, skipped) | 8 to 15 px (default 12 px) | 20 to 40+ px (default 32 px, scaled for 4K) | 40 to 60+ px (default 48 px) |
| Near-field multiplier | 0.0 to 0.3 (default 0.1) | 0.5 | 0.85 | 1.0 |
| Hard CoC clamp | 1.5 % of width | 2.0 % of width | 2.5 % of width | 3.0 % of width |

### Thin-lens Circle of Confusion

With focal length $f$, f-number $N$, focus distance $S_1$, and pixel depth
$S_2$ (all in millimetres), sensor width $W_{\text{sensor}}$, and horizontal
render width $W_{\text{px}}$:

$$
\text{CoC}_{\text{mm}} = \left|\frac{f^2}{N\,(S_1 - f)} \cdot \frac{S_2 - S_1}{S_2}\right|,
\qquad
\text{CoC}_{\text{px}} = \frac{\text{CoC}_{\text{mm}}}{W_{\text{sensor}}} \cdot W_{\text{px}}
$$

Linear view-space depth is stored directly in `hdr.a` (`Rgba16Float`), so the
half-resolution gather-based Vogel-disc bokeh pass (`shaders/dof.wgsl`) needs
no extra depth resolve and works across Metal, Vulkan, DX12, WebGPU and WebGL2.
In gameplay mode, DoF is skipped completely (**0.00 ms**).

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Circle of Confusion (px at 1080p, Super 35) vs depth, focused at 10 m",
  "width": "container",
  "height": 220,
  "data": {
    "values": [
      {"mode": "Gameplay (28mm f/8)", "depth_m": 2, "coc_px": 0.30},
      {"mode": "Gameplay (28mm f/8)", "depth_m": 5, "coc_px": 0.08},
      {"mode": "Gameplay (28mm f/8)", "depth_m": 10, "coc_px": 0.00},
      {"mode": "Gameplay (28mm f/8)", "depth_m": 20, "coc_px": 0.38},
      {"mode": "Gameplay (28mm f/8)", "depth_m": 50, "coc_px": 0.61},
      {"mode": "Gameplay (28mm f/8)", "depth_m": 100, "coc_px": 0.68},
      {"mode": "Dialogue (48mm f/3.2)", "depth_m": 2, "coc_px": 11.15},
      {"mode": "Dialogue (48mm f/3.2)", "depth_m": 5, "coc_px": 2.79},
      {"mode": "Dialogue (48mm f/3.2)", "depth_m": 10, "coc_px": 0.00},
      {"mode": "Dialogue (48mm f/3.2)", "depth_m": 20, "coc_px": 2.79},
      {"mode": "Dialogue (48mm f/3.2)", "depth_m": 50, "coc_px": 4.46},
      {"mode": "Dialogue (48mm f/3.2)", "depth_m": 100, "coc_px": 5.02},
      {"mode": "Cutscene (50mm f/2.0)", "depth_m": 2, "coc_px": 32.00},
      {"mode": "Cutscene (50mm f/2.0)", "depth_m": 5, "coc_px": 8.23},
      {"mode": "Cutscene (50mm f/2.0)", "depth_m": 10, "coc_px": 0.00},
      {"mode": "Cutscene (50mm f/2.0)", "depth_m": 20, "coc_px": 4.84},
      {"mode": "Cutscene (50mm f/2.0)", "depth_m": 50, "coc_px": 7.75},
      {"mode": "Cutscene (50mm f/2.0)", "depth_m": 100, "coc_px": 8.72},
      {"mode": "Photo (85mm f/1.4)", "depth_m": 2, "coc_px": 48.00},
      {"mode": "Photo (85mm f/1.4)", "depth_m": 5, "coc_px": 40.28},
      {"mode": "Photo (85mm f/1.4)", "depth_m": 10, "coc_px": 0.00},
      {"mode": "Photo (85mm f/1.4)", "depth_m": 20, "coc_px": 20.14},
      {"mode": "Photo (85mm f/1.4)", "depth_m": 50, "coc_px": 32.22},
      {"mode": "Photo (85mm f/1.4)", "depth_m": 100, "coc_px": 36.25}
    ]
  },
  "mark": {"type": "line", "point": true},
  "encoding": {
    "x": {"field": "depth_m", "type": "quantitative", "title": "Depth S2 (m), focused at S1 = 10 m"},
    "y": {"field": "coc_px", "type": "quantitative", "title": "|CoC| (px at 1080p)"},
    "color": {"field": "mode", "type": "nominal"}
  }
}
```

### DoF mode captures (`render.showcase`, focused on pickup at 10 m)

| Gameplay (DoF off, 0.00 ms) | Dialogue (48 mm f/3.2) | Cutscene (50 mm f/2.0) | Photo Mode (85 mm f/1.4) |
| --- | --- | --- | --- |
| ![Gameplay](../assets/img/postfx/showcase-dusk-on.png) | ![Dialogue DoF](../assets/img/postfx/dof-dialogue.png) | ![Cutscene DoF](../assets/img/postfx/dof-cutscene.png) | ![Photo Mode 85mm f/1.4](../assets/img/postfx/photo-85mm-f14.png) |

## Photo Mode

Press **`F8`** in the client to toggle Photo Mode (`fate_render::PhotoMode`):

- **Free camera:** left-drag to look, `WASD` / `Q` / `E` to move.
- **Cinema lens sliders:** Focal length (`16–200 mm`), Aperture (`f/1.2–f/16`),
  Focus distance (`0.5–100 m`), and Sensor format (`Super 35` vs `Full Frame`).
- **Hide HUD (`H`):** hides the Photo Mode panel and gameplay HUD for clean
  captures.

![Photo Mode focal-length and focus-rack sweep](../assets/img/postfx/photo-mode-rack.gif)

*`fate-client-native --postfx-capture docs/assets/img/postfx`: smooth focal-length
(32 → 85 mm), aperture (f/5.6 → f/1.4) and focus-distance (9 → 28 m) rack.*

## Volumetric lighting

`shaders/volumetric.wgsl` runs at **1/6 resolution** (`320 × 180` at 1080p)
with temporal interleaved-gradient jitter and a history buffer
(`volumetric: [TextureView; 2]`), then composites directly inside
`shaders/tonemap.wgsl` (zero extra full-resolution HDR passes):

- **Day / dusk sun shafts:** 6 ray-march steps on Medium (10 on High) with
  pre-projected uniform shadow cascade sampling (24 effective samples per pixel
  across the 4-frame temporal blend), Henyey-Greenstein forward scattering
  (`g = 0.65`), and height-fog atmospheric dust density.
- **Night headlights / lamps:** evaluates the active spotlight cone and
  inverse-square attenuation along the ray so headlights carve volumetric beams
  through night mist (`sandbox-night-on.png` above).
- **Low tier fallback (`fs_godrays`):** cheap 8-tap radial screen-space god
  rays sampling sky pixels (`depth > 10000 m`).

## Performance (1080p, Medium)

### Desktop (Metal, GPU timestamps)

Measured with `fate-client-native --postfx-gpu postfx-gpu.json --size 1920x1080 --frames 15`:

| Scene | PR 1 bloom (ms) | PR 2 + lens/exposure (ms) | Full stack + volumetric (ms) | Delta vs off (ms) | Budget (ms) | Headroom |
| --- | --- | --- | --- | --- | --- | --- |
| `world.sandbox` (night 22:00) | 0.42 | 0.56 | 0.60 | 0.51 | 1.50 | 60% |
| `activity.scrapyard_brawl` (12 vehicles) | 0.57 | 0.66 | 1.32 | 1.04 | 1.50 | 12% |
| `test.m1.autoplay` (Mission 1) | 0.41 | 0.53 | 0.86 | 0.87 | 1.50 | 43% |

### Web (WebGPU, 1080p headless Chromium, GPU timestamps)

Measured on the `fate-client-web` WebGPU build (`apple metal-3`, `1920×1080`,
`timestamp-query` enabled) with `?post=on` vs `?post=off`:

| Scene | Post GPU (ms) | Frame interval (ms) | Main-thread CPU (ms) | Budget (ms) | Headroom |
| --- | --- | --- | --- | --- | --- |
| `world.sandbox` (night 22:00) | 0.56 | 16.7 (60 fps) | 11.6 | 2.50 | 78% |
| `activity.scrapyard_brawl` (12 vehicles) | 0.52 | 16.7 (60 fps) | 4.5 | 2.50 | 79% |
| `test.m1.autoplay` (Mission 1) | 1.09 | 16.7 (60 fps) | 7.6 | 2.50 | 56% |

Budgets are enforced in `perf-budgets.toml` (`gpu.post_ms_metal = 1.5`,
`gpu.post_ms_web = 2.5`) and checked in `.github/workflows/macos.yml`.
