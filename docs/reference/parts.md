# Parts

!!! info "Generated from data"
    The part and tyre tables below come from `data/parts/*.ron` through
    `fate-tools docs-gen` (FATE-22). The file format is in the
    [part data format spec](../specs/part-data-format.md). Numbers are tunable.

## Every part

--8<-- "reference/generated/parts-all.md"

## Tyres

--8<-- "reference/generated/parts-tires.md"

## The 4x4 pickup

--8<-- "reference/generated/vehicle-pickup_4x4.md"

A part is a real rigid body, attached to the vehicle by a joint at a named
anchor. Its definition gives the mesh, collision hulls, mass, health, anchors,
stats and perk slots.

## Part kinds

| Kind | Role |
| --- | --- |
| Frame | Root body; everything mounts on it |
| Panel | Body panels and armour; absorbs hits to the parts behind |
| Engine, Transmission, Differential | Drivetrain |
| Suspension, Wheel, Tire, Brake | Running gear |
| Battery, CoreChip, Cooling | Power, the alien's core chip and heat |
| Utility, WeaponMount, Bed | Tools, weapons and cargo |

```mermaid
flowchart TB
  frame["Frame (root)"] --> engine["Engine"] --> trans["Transmission"] --> diff["Differential"]
  frame --> panels["Panels and armour<br/>fixed, break 6,000 N·s"]
  frame --> arms["Control arms<br/>revolute ±0.35 rad"] --> hubs["Hubs"] --> wheels["Wheels + tires<br/>revolute spin, motor"]
  frame --> bed["Bed"] --> cargo["Cargo<br/>settle-weld, straps"]
  frame --> mount["Weapon mount"]
  frame --> chip["Core chip"]
```

## Tire archetypes

| Archetype | Asphalt μ | Dirt μ | Mud μ | Durability | Mass (kg) |
| --- | --- | --- | --- | --- | --- |
| Street | 1.05 | 0.55 | 0.30 | 50 | 18 |
| All-terrain | 1.00 | 0.80 | 0.50 | 60 | 22 |
| Mud | 0.85 | 0.85 | 0.75 | 65 | 26 |
| Sand paddle | 0.60 | 0.65 | 0.55 | 45 | 20 |
| Solid industrial | 0.80 | 0.70 | 0.55 | 95 | 40 |

The sand paddle reaches μ 0.95 on sand.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Peak friction by surface for each tire archetype (proposal, tunable)",
  "width": "container",
  "height": 240,
  "data": {"values": [
    {"tire": "Street", "surface": "Asphalt", "mu": 1.05}, {"tire": "Street", "surface": "Dirt", "mu": 0.55}, {"tire": "Street", "surface": "Mud", "mu": 0.30},
    {"tire": "All-terrain", "surface": "Asphalt", "mu": 1.00}, {"tire": "All-terrain", "surface": "Dirt", "mu": 0.80}, {"tire": "All-terrain", "surface": "Mud", "mu": 0.50},
    {"tire": "Mud", "surface": "Asphalt", "mu": 0.85}, {"tire": "Mud", "surface": "Dirt", "mu": 0.85}, {"tire": "Mud", "surface": "Mud", "mu": 0.75},
    {"tire": "Sand paddle", "surface": "Asphalt", "mu": 0.60}, {"tire": "Sand paddle", "surface": "Dirt", "mu": 0.65}, {"tire": "Sand paddle", "surface": "Mud", "mu": 0.55},
    {"tire": "Solid industrial", "surface": "Asphalt", "mu": 0.80}, {"tire": "Solid industrial", "surface": "Dirt", "mu": 0.70}, {"tire": "Solid industrial", "surface": "Mud", "mu": 0.55}
  ]},
  "mark": {"type": "bar", "tooltip": true},
  "encoding": {
    "x": {"field": "tire", "type": "nominal", "title": null, "sort": null},
    "xOffset": {"field": "surface"},
    "y": {"field": "mu", "type": "quantitative", "title": "Peak friction μ"},
    "color": {"field": "surface", "type": "nominal", "title": "Surface"}
  }
}
```

## Tire force model

Each substep the tire raycasts to the ground and computes a brush-model force
from the slip ratio \(\kappa\) and slip angle \(\alpha\):

$$
\sigma_x = \frac{\kappa}{1+\kappa},\quad \sigma_y = \frac{\tan\alpha}{1+\kappa},\quad \sigma = \sqrt{\sigma_x^2 + \sigma_y^2}
$$

$$
F = \mu F_z\, f(\theta\sigma),\quad \theta = \frac{C}{3\mu F_z},\quad
f(s) = \begin{cases} 3s - 3s^2 + s^3 & s < 1 \\ 1 & s \ge 1 \end{cases}
$$

See [Phase 1 §4](../specs/phase1.md) for the full model and its tests.
