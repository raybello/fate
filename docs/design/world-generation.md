# World generation

!!! abstract "Status: FATE-128 (the world lane)"
    The open world is made from a seed: shaped ground, roads and tunnels, and foliage by biome, all voxels or static props that can be dug, blasted and built on. Mission worlds keep their own ground and goldens. Day and night lighting with global illumination, and world loot with enemy areas, are being built in parallel (fate-128-light, fate-128-loot). This page is the overview; the method, numbers and tests are in [world](../architecture/world.md).

## The pipeline

Everything below is a pure function of the world seed: `+ − × ÷`, `sqrt`, `floor`, `libm`, fixed iteration counts, integer A* keys and per-cell random streams. So the server and every client build the same world, and digging replays on top of it the same way everywhere (edits as deltas, FATE-47).

```mermaid
flowchart TB
  seed["world seed"] --> base["base field (FATE-28)<br/>continents · ridged mountains · rivers · biomes · caves"]
  base --> shape["open-world shaping (layer 8)<br/>eroded uplands · valleys along rivers · mesas with terraces and cliffs"]
  shape --> pois["points of interest<br/>town · settlement · 5 seeded sites"]
  pois --> roads["road network<br/>A* on a height grid · ≤ 9 % grade · cut and fill"]
  roads --> tunnels["tunnels where a cut passes 9 m<br/>carved into the voxels · portals at the mouths"]
  shape --> biomes["biomes: plains · rocky hills · mesa"]
  biomes --> foliage["foliage per 32 m cell<br/>species by biome · forest field · variant areas"]
  roads --> foliage
  foliage --> sim["simulation: trunk and rock colliders near vehicles<br/>digging removes what it reaches"]
  foliage --> client["client: instanced, LOD chains, wind sway<br/>grass near the camera · per-tier distances"]
  shape --> sdf["voxel SDF chunks (surface nets)"]
  roads --> sdf
  tunnels --> sdf
```

| Step | What it gives the world | Section in [world](../architecture/world.md) |
| --- | --- | --- |
| Base field | land and sea, hills, rivers, caves | [Generation](../architecture/world.md#generation) |
| Shaping | hills to climb, valleys, mesas and cliffs | [Open-world shaping](../architecture/world.md#open-world-shaping-fate-128) |
| Roads and tunnels | a drivable network, 8 to 13 km a seed, at most 9 % grade | [Roads and tunnels](../architecture/world.md#roads-and-tunnels-fate-128) |
| Foliage | 19 species by biome, woods and clearings, variant areas | [Foliage and props](../architecture/world.md#foliage-and-props-fate-128) |
| Far ground | the ground drawn to 1 km, LOD 3 past 704 m | [Residency](../architecture/world.md#residency) |

## Biomes and their look

Fate's look is muted and sun-bleached, a world after the collapse. Each biome is one family of plants, and **variant areas** give each part of it its own character, so a drive across the map passes birch woods, then oak woods, then pine and spruce hills, then juniper and pinyon mesas.

| Biome | Ground | Trees (variant areas) | Also | Rocks |
| --- | --- | --- | --- | --- |
| Plains | olive grass over dirt | birch / oak | young birch, willow, pine at the edges; meadow shrub / scrub | mossy rock, boulders |
| Rocky hills | grass, bare rock on slopes | pine / spruce | juniper; heather | boulder / granite pile |
| Mesa | dry dirt over rock, terraces, cliffs | juniper / pinyon / low juniper | dead trees; sage | sandstone slab / hoodoo |

![The sandbox seed's trees by species: each area keeps one look](../assets/img/world/fate-128-foliage-variants-map.png)

## Try it

- `fate-client-native --scene world.sandbox`: the open world (seed 26 in `data/world_sandbox.ron`; `--seed N` for another).
- `fate-client-native --scene test.roads.drive`: an autopilot drives the first tunnel road.
- `cargo run --release -p fate-world --example worldgen_map -- 26 map.png 6000 1000 open`: the map, with roads, tunnels and sites.
- `cargo run --release -p fate-world --example foliage_map -- 26 trees.png`: which tree grows where.

| The open world | Through a tunnel |
| --- | --- |
| ![Driving through the woods](../assets/img/world/fate-128-foliage-drive.gif) | ![The tunnel drive](../assets/img/world/fate-128-roads-tunnel.gif) |

??? warning "Differences from Plane (FATE-128)"
    - **Day and night GIFs** come with the lighting work (fate-128-light). The GIFs here are at noon.
    - **No hydraulic erosion or bridges**; erosion is derivative-damped noise and rivers cross roads in culverts. See each section's own box in [world](../architecture/world.md).
    - **Impostors** for far trees wait for the impostor atlases (fate-128-roadside-assets); the cutout material they need is in (PR 307).
