# World dressing

FATE-128. The open world should look like a world gone to ruin and still be
good to look at. Dressing covers two things:

- the **look**: colour grade, sky, fog and haze by biome and time of day;
- the **stray items** along the roads: tyres, drums, wrecks of everyday
  things, abandoned camps. That catalogue comes in its own PR, once the models
  are meshed.

The big landmarks (crashed plane, ruins, overpass, wreck yards), the foliage
variants and the post-processing passes (bloom, volumetric light, chromatic
aberration, depth of field) are other workers' parts. The look owns the
grade, fog and sky **parameters**. The post-processing stack owns the passes
that use them.

## The look

`data/world_look.ron` (`fate_world::look`, applied by
`crates/client-web/src/look_view.rs`) multiplies the shared lighting cycle
(`data/day_night.ron` over the presets in `data/lighting.ron`). **Only open
worlds take it**: mission scenes, captures and visual baselines keep their
look. It runs on the client only, so it changes no replay.

Each frame:

1. The cycle is sampled for the hour, as before.
2. **Time weights** $w_t$ for dawn, noon, dusk and night come from the
   sun's direction $\mathbf s$ (towards the sun, +X east):

    $$
    \begin{aligned}
    n &= \operatorname{smoothstep}(0.02, -0.2, s_y) \\
    d &= \operatorname{smoothstep}(0.22, 0.6, s_y)\,(1 - n) \\
    l &= 1 - n - d, \qquad m = \operatorname{smoothstep}(-0.15, 0.15, s_x) \\
    w &= (l\,m,\; d,\; l\,(1-m),\; n)
    \end{aligned}
    $$

    So a low sun in the east is dawn and a low sun in the west is dusk. The
    four weights always sum to 1.
3. **Biome weights** $w_b$ come from the ground under the camera (weight 2)
   and at four points `blend_radius_m` (90 m) around it (weight 1 each),
   divided by 6. They follow the camera at `blend_per_s` (0.5 per second:
   $w \leftarrow w + (w^* - w)(1 - e^{-0.5\,\Delta t})$), so crossing into a
   mesa shifts the look over a few seconds, not in one frame.
4. Each lighting term is multiplied by the time's value blended by $w_t$,
   then by the biome's blended by $w_b$. At night the biome's part is weakened
   to `night_keep` (0.35): $k = 1 - w_{night}(1 - 0.35)$, and each biome
   multiplier $b$ becomes $1 + (b - 1)\,k$.

**Worked example:** noon over a mesa: fog $= 0.85 \times 1.35 = 1.15$ times
the preset's distance fog, and the dust rate is $2.2\times$. At midnight over
the same mesa the fog factor is $1.0 \times (1 + 0.35 \times 0.35) = 1.12$
and the grade's warm shift drops to about a third.

### Look presets (by time of day)

Multipliers on the cycle's values (linear RGB):

| Time | grade | zenith | horizon (fog colour) | sun | fog | height fog | exposure |
| --- | --- | --- | --- | --- | --- | --- | --- |
| dawn | 1.06, 0.98, 0.92 | 1.0, 0.95, 1.05 | 1.0, 0.95, 0.92 | 1.0, 0.95, 0.9 | 0.85 | 1.1 | 1.0 |
| noon | 1.03, 1.0, 0.95 | 0.95, 0.98, 1.0 | 1.06, 1.02, 0.95 | 1, 1, 1 | 0.85 | 0.9 | 1.0 |
| dusk | 1.05, 0.98, 0.92 | 1.05, 0.92, 1.0 | 1.02, 0.94, 0.9 | 1.05, 0.95, 0.85 | 0.85 | 1.0 | 1.0 |
| night | 0.92, 0.98, 1.08 | 1.0, 1.0, 1.1 | 0.95, 1.0, 1.1 | 1, 1, 1 | 1.0 | 1.0 | 1.05 |

### Look presets (by biome)

| Biome | grade | fog tint | fog (haze) | height fog | dust |
| --- | --- | --- | --- | --- | --- |
| plains | 0.98, 1.02, 0.96 | 0.98, 1.02, 1.0 | 0.8 | 0.8 | 0.7 |
| rocky hills | 0.97, 0.99, 1.03 | 0.97, 0.99, 1.04 | 0.9 | 1.0 | 1.0 |
| mesa (wasteland) | 1.08, 0.98, 0.86 | 1.12, 0.98, 0.82 | 1.35 | 0.8 | 2.2 |

The mesa is the wasteland: warmer and dustier, with more haze and more than
twice the ambient dust (`data/ambient.ron` dust, scaled by `dust`). The
plains are clearer and a little greener; the rocky hills a little cooler.

### Before and after

Each sheet: dawn, noon, dusk and night left to right; the top row without
the look, the bottom row with it. From `fate-client-native
--dressing-capture <dir>` (world.sandbox, seed 1, release build, 1280 × 720).

![Plains: before (top) and after (bottom), dawn to night](../assets/img/world/fate-128-look-plains.jpg)

![Rocky hills: before (top) and after (bottom), dawn to night](../assets/img/world/fate-128-look-hills.jpg)

![Mesa: before (top) and after (bottom), dawn to night](../assets/img/world/fate-128-look-mesa.jpg)

The mesa with the look, full size:

| | |
| --- | --- |
| ![Mesa at dawn](../assets/img/world/fate-128-look-mesa-dawn.jpg) | ![Mesa at noon](../assets/img/world/fate-128-look-mesa-noon.jpg) |
| ![Mesa at dusk](../assets/img/world/fate-128-look-mesa-dusk.jpg) | ![Mesa at night](../assets/img/world/fate-128-look-mesa-night.jpg) |

### Cost

The look changes only uniforms already sent each frame, plus five generator
column samples per frame for the biome. No pass, texture or draw is added.
The capture writes the mean frame time of each pair over the same 60 frames
(native, release, headless, including the readback) to
`dressing-frames.txt`. Before and after stay within noise of each other.
