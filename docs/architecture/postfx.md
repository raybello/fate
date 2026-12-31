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
  bloom --> tm["Tone map: exposure, energy-conserving bloom mix, ACES, sRGB"]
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

### Before and after (PR 1: bloom)

| Scene | Post off | Bloom on |
| --- | --- | --- |
| `render.showcase` (dusk) | ![Showcase off](../assets/img/postfx/showcase-dusk-off.png) | ![Showcase on](../assets/img/postfx/showcase-dusk-on.png) |
| `world.sandbox` (night, 22:00) | ![Sandbox night off](../assets/img/postfx/sandbox-night-off.png) | ![Sandbox night on](../assets/img/postfx/sandbox-night-on.png) |

## Performance (1080p, Metal, Medium)

Measured with `fate-client-native --postfx-gpu postfx-gpu.json --size 1920x1080 --frames 15`
(alternating post on/off on frozen frames):

| Scene | Without post (ms) | With bloom (ms) | Delta (ms) | Non-overlapping post span (ms) | Budget (ms) |
| --- | --- | --- | --- | --- | --- |
| `world.sandbox` (night 22:00) | 9.19 | 9.54 | 0.34 | 0.42 | 1.50 |
| `activity.scrapyard_brawl` (12 vehicles) | 2.96 | 3.07 | 0.11 | 0.57 | 1.50 |
| `test.m1.autoplay` (Mission 1) | 10.77 | 10.29 | 0.00 | 0.41 | 1.50 |

Budgets are enforced in `perf-budgets.toml` (`gpu.post_ms_metal = 1.5`,
`gpu.post_ms_web = 2.5`) and checked in `.github/workflows/macos.yml`.
