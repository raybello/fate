# Towing, walking beams and class tyres

FATE-109, second PR: the semi tractor tows its trailer, its tandem axles
share their load on walking beams, and each vehicle class has its own tyres.
The fleet itself (axles, drive reaction, tie rods, centre of mass, trim) is
in [fate-sim: The fleet](sim.md#the-fleet-fate-109); the vehicles' GIFs and
spec tables are in the [fleet reference](../reference/fleet.md).

## Towing

The semi tractor tows the box trailer (`data/vehicles/trailer.ron`, class
`Trailer`: no engine, brakes only). The semi carries a fifth-wheel plate
(`semi_tractor.fifth_wheel`, 400 kg) on a hinge across the frame at
`ANCHOR_hitch` that lets it rock fore and aft ±0.3 rad, the plate's
trunnions. `tow::couple` locks the trailer's kingpin (`TowedDef::kingpin`,
the model's `ANCHOR_kingpin`) to the plate's `ANCHOR_fifth_wheel` with a
revolute joint about the plate's up axis, limited to
`HitchDef::yaw_limit_rad` (1.4 rad, 80°) either way and breakable above
`HitchDef::break_impulse_ns`. Pitch comes from the plate and yaw from the
kingpin; roll is locked, as on a real fifth wheel. `tow::spawn_rig` places
the trailer so its kingpin sits on the plate and couples them.

**Brakes.** The trailer has no driver: it brakes with the tractor, after the
air brakes' lag, and its spring brakes come on when the coupling breaks:

$$
b_\text{trailer} \leftarrow b_\text{trailer} + \big(b_\text{tractor} - b_\text{trailer}\big)\,\min\!\Big(\frac{\Delta t}{\tau}, 1\Big),\qquad \tau = 0.3\ \text{s}
$$

*Worked example:* the tractor brakes at 0.4. After 0.3 s (18 ticks) the
trailer's command is $0.4\,(1 - (1 - 1/18)^{18}) = 0.26$; the step from 0 to
0.4 in one tick had jolted the plate's hinge by 25 mm. The trailer's brakes
are sized to 0.6 of a wheel's grip at rest (3,290 N·m), so a normal stop
does not lock them.

**The break threshold** is compared with the coupling's linear solver
impulse in a substep (`PhysicsWorld::joint_impulse`, Rapier). At rest it
carries the kingpin load, 35% of the trailer's 7 t, about
$0.35 \times 7000 \times 9.81 / 240 \approx 100$ N·s a substep. The peaks in
the rig scenes set the threshold at 15,000 N·s, with margin both ways:

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Coupling impulse per substep, median and peak, in each rig scene, against the 15,000 N·s break threshold", "width": "container", "height": 220, "data": {"values": [{"scene": "fleet.semi_trailer (full-lock turn)", "kind": "median", "ns": 108}, {"scene": "fleet.semi_trailer (full-lock turn)", "kind": "peak", "ns": 2842}, {"scene": "test.rig.brake (balanced stop)", "kind": "median", "ns": 105}, {"scene": "test.rig.brake (balanced stop)", "kind": "peak", "ns": 5878}, {"scene": "test.rig.jackknife (full stop, trailer unbraked)", "kind": "median", "ns": 102}, {"scene": "test.rig.jackknife (full stop, trailer unbraked)", "kind": "peak", "ns": 7198}, {"scene": "test.rig.crash (70 km/h into a wall)", "kind": "median", "ns": 100}, {"scene": "test.rig.crash (70 km/h into a wall)", "kind": "peak", "ns": 27928}]}, "layer": [{"mark": {"type": "bar", "tooltip": true}, "encoding": {"y": {"field": "scene", "type": "nominal", "title": null}, "yOffset": {"field": "kind"}, "x": {"field": "ns", "type": "quantitative", "title": "Impulse per substep (N·s)", "scale": {"type": "symlog"}}, "color": {"field": "kind", "type": "nominal", "title": null}}}, {"mark": {"type": "rule", "color": "#c0392b", "strokeDash": [4, 3]}, "encoding": {"x": {"datum": 15000}}}]}
```

A tractor and its trailer always overlap, so the impact boost's look-ahead
between vehicles skips coupled pairs.

`crates/game/tests/rig.rs` (release-only) checks that through
`fleet.semi_trailer` the coupling holds, the trailer swings up to 73° at full
lock and never past the limit, with joint error and hitch gap under 2 cm;
that a balanced stop from 60 km/h in a curve moves the articulation 2°;
and that a 70 km/h wall crash breaks the coupling. The jackknife test is
there but ignored until FATE-121 (below).

## Walking beams

The semi's tandem axles (`m`, `r`) share their load through walking beams
(`VehicleDef::walking_beams`). Each beam is a torsion bar of negative
stiffness between the two arms on one side, applied with the anti-roll bars:
it takes `share` of the springs' stiffness out of the mode where the two
axles move opposite ways, so one wheel dropping into a pothole lifts less
load off its neighbour. With $k_\text{eq} = k\,\ell^2$ a corner's spring rate
about its arm pivot:

$$
k_\text{beam} = -\tfrac12\,s\,\bar k_\text{eq},\qquad
k_\text{diff} = \bar k_\text{eq} + 2\,k_\text{beam} = (1 - s)\,\bar k_\text{eq}
$$

*Worked example:* the semi's tandem springs are 67,300 N/m on 0.70 m arms,
so $k_\text{eq} = 67300 \times 0.70^2 = 32{,}980$ N·m/rad; with $s = 0.6$ the
bar is $-9{,}890$ N·m/rad and the opposed mode keeps 40% of its stiffness.
Sharing the spring forces outright each tick (an ideal beam) rocked the
frame and broke the coupling under braking; the bar is stable.

The semi passes the bump course's 95% bar on its left tandem wheels, but
only just: across damping scales 1.0 to 1.3 the worst left wheel reads
94.7–96.4% (the shipped 1.1 gives 96.0%), so one point in six misses. The
beam did not change that much; tyre compliance (FATE-113, evaluated in the
third PR) is the next candidate.

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Semi tractor at 90 km/h: worst left tandem wheel contact against damping scale, with the 95% bar", "width": "container", "height": 200, "data": {"values": [{"damp": 1.0, "contact": 95.2}, {"damp": 1.05, "contact": 95.3}, {"damp": 1.1, "contact": 96.0}, {"damp": 1.15, "contact": 94.7}, {"damp": 1.2, "contact": 95.0}, {"damp": 1.3, "contact": 96.4}]}, "layer": [{"mark": {"type": "line", "point": true, "tooltip": true}, "encoding": {"x": {"field": "damp", "type": "quantitative", "title": "Damping scale", "scale": {"zero": false}}, "y": {"field": "contact", "type": "quantitative", "title": "Worst left tandem contact (%)", "scale": {"domain": [93, 98]}}}}, {"mark": {"type": "rule", "color": "#c0392b", "strokeDash": [4, 3]}, "encoding": {"y": {"datum": 95}}}]}
```

## Tyre grip by class

Each class's tyres have their own asphalt $\mu_\text{peak}$ and slip
stiffness (`data/parts/<vehicle>_tyre_*.ron`), so the grip stat (FATE-33)
lands near the plan's class table: cars about 80, vans about 55, trucks and
the bus about 40. Off-road grip is the same for all.

| Class | Asphalt $\mu_\text{peak}$ | Slip stiffness × |
| --- | --- | --- |
| Sedan, police car | 1.16, 1.18 | 1.15 |
| Panel van, ambulance | 0.94, 0.92 | 1.0 |
| Armoured van, armoured car | 0.90, 0.95 | 1.0 |
| Cab truck, box truck, semi, trailer | 0.84, 0.82, 0.84, 0.84 | 0.85 |
| City bus | 0.80 | 0.85 |

```vegalite
{"$schema": "https://vega.github.io/schema/vega-lite/v5.json", "description": "Grip stat (FATE-33) per vehicle after the class tyres", "width": "container", "height": 260, "data": {"values": [{"vehicle": "police_sedan", "grip": 85}, {"vehicle": "sedan", "grip": 82}, {"vehicle": "pickup_4x4_art", "grip": 63}, {"vehicle": "armoured_car", "grip": 56}, {"vehicle": "panel_van", "grip": 55}, {"vehicle": "ambulance", "grip": 52}, {"vehicle": "armoured_van", "grip": 50}, {"vehicle": "cab_truck", "grip": 42}, {"vehicle": "box_truck", "grip": 40}, {"vehicle": "semi_tractor", "grip": 40}, {"vehicle": "city_bus", "grip": 37}]}, "mark": {"type": "bar", "tooltip": true}, "encoding": {"y": {"field": "vehicle", "type": "nominal", "sort": "-x", "title": null}, "x": {"field": "grip", "type": "quantitative", "title": "Grip stat (0-100)", "scale": {"domain": [0, 100]}}}}
```

## Locked tyres (FATE-121)

A locked tyre still has its full lateral grip in our tyre model, which goes
against the combined-slip brush model of FATE-25: at a slip ratio of −1 the
friction circle should leave almost no lateral force. So a locked trailer
drags straight behind the tractor instead of swinging out, the classic
jackknife (the trailer pushing a braking tractor whose drive axles have
locked) does not happen, and locked rear wheels do not spin a car. FATE-121
fixes the tyre model; until then `rig.rs`'s jackknife test and
`lock_spin.rs` are ignored. `lock_spin.rs` locks the pickup's rear wheels
with the handbrake in a 50 km/h turn and asks for more than 30° between the
body's heading and its velocity within 2 s. Today the pickup yaws 88° in
those 2 s but its velocity turns with it: the slip stays at 8.5°, so the
rear never slides out.

??? warning "Differences from Plane (FATE-109, second PR)"
    - **The fifth wheel is a hinge and a swivel, not a ball joint**: pitch on
      the plate's hinge, yaw on the kingpin, roll locked, as on a real
      fifth wheel. The articulation limit is 80° either way.
    - **The jackknife test is ignored** until FATE-121: a locked tyre keeps
      its lateral grip, so neither a too-hard trailer nor an under-braked
      one folds the rig. The balanced stop and the crash break are tested.
    - **The box body is not towed yet.** It has no wheels; it mounts on the
      cab truck's `ANCHOR_mount_body` with the same breakable coupling in
      the third PR, with the props (which need vehicles without wheels), and
      the cab truck's weapon mount moves to its roof then.
