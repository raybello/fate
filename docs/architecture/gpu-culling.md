# GPU-Driven Culling and Indirect Rendering

Fate renders dense open-world scenes (foliage, scatter, roadside props, and landmark parts) with a per-frame GPU compute culling pipeline that keeps CPU draw submission flat as instance density grows, holding 60 fps (≤ 16.67 ms) on desktop and WebGPU at 1080p.

## Architecture

```mermaid
flowchart LR
    SG["Retained Static Groups\n(foliage, scatter, props, landmarks)"] --> CULL["Compute: cs_cull\n(Frustum + Hi-Z + LOD)"]
    DD["Dynamic Frame Draws\n(vehicles, moving parts)"] --> CULL
    HIZ_PREV["Prev-Frame Hi-Z\nR32Float Pyramid"] --> CULL
    CULL --> ARGS_MAIN["Main DrawIndirectArgs\n+ Compacted Instances"]
    CULL --> ARGS_SHAD["Per-Cascade DrawIndirectArgs\n+ Compacted Instances"]
    ARGS_SHAD --> SHADOW["Shadow Cascades\n(MDI / Indirect)"]
    ARGS_MAIN --> SCENE["HDR Scene Pass\n(MDI / Indirect)"]
    SCENE --> HIZ_BUILD["Compute: Hi-Z Build\n(Half-Res Max-Depth)"]
    HIZ_BUILD --> HIZ_PREV
```

### Key Stages

1. **Unified Lit Geometry Pool (`MegaGeometry`)**:
   All `MeshKind::Lit` meshes uploaded via `Renderer::upload_mesh` / `Renderer::upload_mesh_double_sided` are mirrored into a single grow-only vertex and index buffer pool (`mega_base_vertex`, `mega_first_index`).
2. **Retained Static Instance Groups (`InstanceGroupId`)**:
   World cells (`FoliageView`) upload their static instances once via `Renderer::upload_instance_group(&[StaticInstance])` and activate visible cells each frame via `Frame::draw_instance_group(id)`. Steady-state frames perform zero per-instance CPU copies, sorting, or GPU uploads.
3. **Compute Culling & Compaction (`cull.wgsl`)**:
   A single compute pass (`@workgroup_size(64)`) dispatches culling for the main camera view and every active shadow cascade:
   - Checks the active-group bitset (`active_groups`, up to 2,048 retained groups).
   - Transforms each mesh's object-space bounding sphere into world space and tests it against the 6 frustum planes.
   - In the main camera pass, tests the 8 world-space bounding-box corners against the previous frame's reprojected Hi-Z max-depth pyramid (`prev_view_proj`). Shadow cascades never occlusion-cull so off-screen or behind-hill objects still cast shadows.
   - Selects the LOD level from camera distance (matching `lod::select` and `lod::far_draws` on the CPU path, including screen-door crossfades for far structures).
   - Atomically increments `draw_args[slot].instance_count` and writes the surviving `InstanceRaw` into the compacted output buffer.
4. **Desktop MDI vs WebGPU Indirect vs WebGL2 Fallback**:
   - **Desktop (`Metal`, `Vulkan`, `DX12`)**: issues one `multi_draw_indexed_indirect` per `(double_sided, texture)` run in the main pass and one `multi_draw_indexed_indirect` across all lit meshes per shadow cascade.
   - **WebGPU**: issues `draw_indexed_indirect` per `(mesh, lod)` slot — `O(unique meshes × LODs)`, completely independent of instance count.
   - **WebGL2 (`backend.is_gl()`)**: falls back transparently to the CPU culling path.
5. **Previous-Frame Hi-Z Depth Pyramid (`hiz.wgsl`, `hiz_ms.wgsl`, `hiz_down.wgsl`)**:
   Right after the scene pass stores depth, a compute pass builds a conservative max-depth `R32Float` mip chain starting at half resolution (`w/2 × h/2` down to `1×1`), conservatively resolving all MSAA samples and odd dimensions. Objects straddling the near plane or partially outside the previous viewport are never occlusion-culled, and frame 0 / resizes / camera cuts invalidate Hi-Z cleanly.

## Runtime Controls & Parameters

| API / Flag | Default | Purpose |
|---|---:|---|
| `Renderer::set_gpu_culling(bool)` | `true` (non-GL) | Toggle GPU compute culling + indirect draw vs CPU fallback |
| `Renderer::set_hiz_culling(bool)` | `true` | Toggle previous-frame Hi-Z occlusion culling |
| `Renderer::reset_hiz()` | — | Invalidate Hi-Z history on camera teleport / cut |
| `Renderer::upload_instance_group(&[StaticInstance])` | — | Retain static instances in GPU memory |
| `Frame::draw_instance_group(InstanceGroupId)` | — | Activate a retained group for the current frame |
| `FoliageView::density_scale` | `1` | Presentation-only scatter density multiplier (`5` for stress scene) |
| `--cull-gpu <json>` | — | Run 1080p GPU-timed stress benchmark (`world.sandbox` 1× and 5× noon/night) |
| `--cull-capture <dir>` | — | Capture 1080p before/after stills (CPU cull vs GPU+Hi-Z) |

## Performance & Stress Scene (`perf-budgets.toml`)

### Synthetic Scaling (`cull_bench`, 1080p Metal, Medium preset)

| Workload | Path | CPU Scaling Delta vs 1k | GPU Frame (ms) | Scene Pass (ms) | Hi-Z Build (ms) | Draw Calls |
|---|---|---:|---:|---:|---:|---:|
| 50,000 open-field instances | CPU cull | +42.70 ms | 6.73 | — | 0.00 | 44 |
| 50,000 open-field instances | GPU cull + MDI | +3.52 ms | 6.55 | — | 0.00 | 16 |
| 50,000 occluded props (behind ridge) | CPU cull | — | 19.83 | 11.45 | 0.00 | 44 |
| 50,000 occluded props (behind ridge) | GPU + Hi-Z | — | 17.36 | 4.16 (-63.7%) | 0.35 | 16 |

### Open-World Stress Scene (`world.sandbox`, 5× scatter density, 1080p)

#### Desktop Metal (`fate-client-native --cull-gpu`, 1920×1080, Medium preset, release build, MDI on)

| Scene | Scatter Density | Instances | CPU Submit Before (ms) | CPU Submit After (ms) | GPU Before (ms) | GPU After (ms) | Draw Calls (Before → After) | Budget (60 fps) |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| `world.sandbox` (noon 12:00) | 1× | 3,676 | 6.77 | 5.70 | 6.93 | 7.16 | 1,938 → 1,861 | ≤ 16.7 ms |
| `world.sandbox` (noon 12:00) | 5× | 4,435 | 6.82 | 8.17 | 10.72 | **10.27** | 1,939 → 1,861 | ≤ 16.7 ms (`cull_stress_noon_ms_metal`) |
| `world.sandbox` (night 22:00) | 5× | 4,422 | 7.48 | **5.75** | 6.69 | **7.39** | 1,066 → 1,052 | ≤ 16.7 ms (`cull_stress_night_ms_metal`) |

#### WebGPU Chromium (headless Chromium 1920×1080, Medium preset, GPU timestamps, no MDI)

| Scene | Scatter Density | Path | Frame Interval p50 / p95 (ms) | CPU p50 (ms) | GPU p50 / p95 (ms) | Draws p50 | Budget (60 fps) |
|---|---:|---|---:|---:|---:|---:|---:|
| `world.sandbox` (noon 12:00) | 1× | CPU cull | 16.7 / 16.7 | 11.6 | 6.23 / 8.67 | 1,200 | ≤ 16.7 ms |
| `world.sandbox` (noon 12:00) | 1× | **GPU + Hi-Z (indirect)** | **16.7 / 16.7** | **11.5** | **6.40 / 9.10** | 1,839 | ≤ 16.7 ms |
| `world.sandbox` (noon 12:00) | 5× | CPU cull | 16.7 / 16.7 | 11.5 | 8.02 / 8.78 | 1,272 | ≤ 16.7 ms |
| `world.sandbox` (noon 12:00) | 5× | **GPU + Hi-Z (indirect)** | **16.7 / 16.7** | **11.6** | **8.77 / 9.52** | 1,917 | ≤ 16.7 ms (`cull_stress_web_ms`) |
| `world.sandbox` (night 22:00) | 5× | CPU cull | 16.7 / 16.7 | 10.1 | 6.53 / 10.65 | 490 | ≤ 16.7 ms |
| `world.sandbox` (night 22:00) | 5× | **GPU + Hi-Z (indirect)** | **16.7 / 16.7** | **10.6** | **6.96 / 9.02** | 637 | ≤ 16.7 ms (`cull_stress_web_ms`) |

### Visual Parity (5× Scatter Density, 1080p)

![world.sandbox 5x scatter density at noon with GPU + Hi-Z culling](../assets/gpu-culling/cull-5x-noon-gpu.png)

![world.sandbox 5x scatter density at night with GPU + Hi-Z culling](../assets/gpu-culling/cull-5x-night-gpu.png)
