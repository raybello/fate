# The world in motion (FATE-128)

The open world moves: trees and grass in the wind, and (in the next slices)
grass bending under vehicles and dust, mud and tyre tracks behind them. All
of it is cosmetic. Nothing here reaches the simulation, so no golden replay
moves, and two clients may see a gust at different moments.

## Wind

![Trees beside a plains road in a 16 m/s gale with strong gusts](../assets/img/world/wind-gale.gif)

| No wind | Breeze (the default, 4 m/s) | Gale (16 m/s, gusts 0.8) |
| --- | --- | --- |
| ![](../assets/img/world/wind-calm.gif) | ![](../assets/img/world/wind-breeze.gif) | ![](../assets/img/world/wind-gale.gif) |

| Grass in the breeze | Grass in the gale |
| --- | --- |
| ![](../assets/img/world/wind-grass-breeze.gif) | ![](../assets/img/world/wind-grass-gale.gif) |

**One field.** The renderer holds one wind: the bearing it blows towards,
its mean speed and its gust strength (`fate_render::wind::Wind`). The game
sets it with `Renderer::set_wind`, from the weather state once that lands
(`Wind::along` takes the weather's ground-plane direction); until then
`data/wind.ron`'s default blows. The wind goes to the shaders in three
`vec4`s, in the scene globals and in each shadow cascade's uniform, so a
tree's shadow sways with the tree.

**Gusts** are patches of value noise `gust_scale_m` across. Each frame the
renderer moves the pattern downwind by the wind speed times
`gust_speed_scale`, so a gust is seen crossing a field and then a wood.
Inside a gust the speed is up to $1 + g$ times the mean, with $g$ the gust
strength.

**Bend.** A vertex $h$ m above the plant's base, in a wind of speed $v$ (gust
included), bends by

$$b = \min\left(s \left(\frac{h}{10}\right)^2 \operatorname{clamp}\left(\left(\frac{v}{v_\text{ref}}\right)^2,\ i,\ 6\right),\ 0.7\,h\right)$$

with $s$ the species' `sway_m` (`data/foliage.ron`), $v_\text{ref}$
`ref_speed_mps` and $i$ `idle`. The square of the height is a cantilever's
shape; the square of the speed is the drag. `idle` keeps a still day
moving a little, the clamp at 6 keeps a gale from folding a tree flat, and
the 70 % cap keeps grass leaning instead of lying down. A share `lean` of
the bend is a steady lean downwind; the rest swings at two frequencies,
with a smaller swing across the wind. The phase comes from where the plant
stands plus a wave that runs downwind, so a field of grass ripples and a
wood does not sway in step. The vertex drops by about $b^2 / 2h$ so a trunk
keeps its length.

**Flutter.** Branches and leaves add a faster motion (`flutter_hz`) that
grows with the vertex's distance from the trunk axis $r$ and its height:
`flutter_m` $\cdot\, r \cdot h/10 \cdot \sqrt{\text{force}}$. A trunk
(near the axis) does not flutter; the crown's tips do. Grass tufts are too
small to flutter; they wave.

**Impostors** (far trees as cards) can call the same `wind_offset` in
`wind.wgsl` with the card vertex's height and no distance from the trunk,
so a far tree sways with the near ones. They are not drawn yet; the LOD
chains work wires them.

### Parameters (`data/wind.ron`)

| Field | Value | Meaning |
| --- | --- | --- |
| `default` | 60°, 4 m/s, gust 0.5 | The wind until the weather sets one: bearing towards (0 = −Z, 90 = +X), speed, gust strength |
| `ref_speed_mps` | 6.0 | The speed at which a plant bends by its `sway_m` |
| `idle` | 0.15 | The share of that bend kept with no wind |
| `lean` | 0.45 | The share of the bend that is a steady lean downwind |
| `gust_scale_m` | 45 | Gust patch size, m |
| `gust_speed_scale` | 1.2 | Gusts travel at the wind speed times this |
| `flutter_m` | 0.05 | Flutter 1 m from the trunk at the top of a 10 m tree in the reference wind, m |
| `flutter_hz` | 2.2 | Flutter frequency |
| `max_speed_mps` | 30 | Speeds are clamped to this |

Each species' `sway_m` stays in `data/foliage.ron`, for example young
birch 0.45, birch 0.35, pine 0.25, oak and spruce 0.2, pinyon 0.1, dead tree
0.05, meadow bush 0.25, scrub 0.2, and grass 60 (it is measured at 10 m up,
and a tuft is half a metre tall). Rocks and roadside props are 0: still.

### Cost

PERF_TABLE

### Capturing

```sh
fate-client-native --wind-capture docs/assets/img/world
```

writes the GIFs and stills above, headless in `world.sandbox` at the High
preset: the plains roadside with the most trees, in no wind, the breeze and
the gale, and the grass beside it.
