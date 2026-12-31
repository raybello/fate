# Rendering: post-processing and camera optics

`fate-render` runs a configurable post-processing frame graph between the HDR
scene pass and swapchain presentation, paired with physically-based cinema
camera optics. The full gameplay post stack stays inside **1.5 ms** on the
desktop reference GPU and **2.5 ms** on web (WebGPU) at 1080p so Fate holds
60 fps minimum.

## Frame graph

```mermaid
flowchart LR
  hdr["HDR scene (Rgba16Float)"] --> impact["Impact frame (optional)"]
  impact --> bloom["Bloom: Karis prefilter + 13-tap down ×n + 9-tap tent up ×n"]
  bloom --> exp["Auto-exposure: 1×1 GPU temporal log-average"]
  exp --> tm["Tone map + lens: exposure, radial CA, bloom mix, ACES, vignette, sRGB, grain"]
  tm --> slot["Custom post slot (LDR ping-pong)"]
  slot --> present["Present: FXAA + overlay + egui"]
```

### Quality tiers and GPU governor

| Tier | Bloom mips | Target |
| --- | --- | --- |
| `Low` | 3 (or off) | Low preset / fallback when GPU exceeds budget |
| `Medium` | 5 | Default 60 fps target (desktop & web) |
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

## Performance (1080p, Metal, Medium)

Measured with `fate-client-native --postfx-gpu postfx-gpu.json --size 1920x1080 --frames 15`:

| Scene | PR 1 bloom (ms) | PR 2 bloom + lens + auto-exposure (ms) | Added cost (ms) | Budget (ms) |
| --- | --- | --- | --- | --- |
| `world.sandbox` (night 22:00) | 0.42 | 0.56 | +0.14 | 1.50 |
| `activity.scrapyard_brawl` (12 vehicles) | 0.57 | 0.66 | +0.09 | 1.50 |
| `test.m1.autoplay` (Mission 1) | 0.41 | 0.53 | +0.12 | 1.50 |

Budgets are enforced in `perf-budgets.toml` (`gpu.post_ms_metal = 1.5`,
`gpu.post_ms_web = 2.5`) and checked in `.github/workflows/macos.yml`.
