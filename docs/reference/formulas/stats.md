# Vehicle stats

!!! info "Implemented in FATE-33"
    The constants live in `data/stats.ron`, and the generated table below
    is built from it by `fate-tools docs-gen`. The estimators, a worked
    example and the stats of every vehicle are in the
    [vehicle stats spec](../../specs/vehicle-stats.md).

Every displayed stat comes from a physical quantity \(x\) computed from the
installed parts, mapped onto 0 to 100:

$$
s = \operatorname{clamp}\!\left(100 \cdot \frac{x - x_{\min}}{x_{\max} - x_{\min}},\ 0,\ 100\right)
$$

`game::stats::compute(&VehicleAssembly) -> VehicleStats` computes the physical
values analytically. A headless test checks Top speed and Acceleration against
a simulated run, within ±8%.

--8<-- "reference/generated/stats-constants.md"

## Worked example: Top speed and Acceleration

A pickup whose simulated top speed is 160 km/h gets

$$
s_{\text{top}} = 100 \cdot \frac{160 - 60}{300 - 60} = 41.7
$$

If it reaches 100 km/h in 8 s, \(x = 1/8 = 0.125\ \text{s}^{-1}\), so

$$
s_{\text{acc}} = 100 \cdot \frac{0.125 - 0.04}{0.333 - 0.04} = 29.0
$$

Because Acceleration uses the reciprocal of the 0–100 time, the stat rises
slowly for slow vehicles and steeply near the top:

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Acceleration stat against 0-100 km/h time (proposal, tunable)",
  "width": "container",
  "height": 240,
  "data": {"sequence": {"start": 3, "stop": 25.5, "step": 0.5, "as": "t"}},
  "transform": [
    {"calculate": "max(0, min(100, 100 * (1 / datum.t - 1 / 25) / (1 / 3 - 1 / 25)))", "as": "stat"}
  ],
  "layer": [
    {"mark": {"type": "line", "tooltip": true},
     "encoding": {
       "x": {"field": "t", "type": "quantitative", "title": "0–100 km/h time (s)"},
       "y": {"field": "stat", "type": "quantitative", "title": "Acceleration stat (0–100)"}}},
    {"data": {"values": [{"t": 8, "stat": 29.0, "label": "8 s → 29"}]},
     "mark": {"type": "point", "filled": true, "size": 80, "color": "#e4572e"},
     "encoding": {"x": {"field": "t", "type": "quantitative"}, "y": {"field": "stat", "type": "quantitative"}}},
    {"data": {"values": [{"t": 8, "stat": 29.0, "label": "8 s → 29"}]},
     "mark": {"type": "text", "dx": 30, "dy": -8},
     "encoding": {"x": {"field": "t", "type": "quantitative"}, "y": {"field": "stat", "type": "quantitative"}, "text": {"field": "label"}}}
  ]
}
```

Tuning adds +1 to one stat per level, up to the tier's cap (Common 0,
Uncommon 2, Rare 5, Legendary and Exotic 10).
