# Tuning vehicles

FATE-23. The pickup's handling numbers are data in `data/vehicles/*.ron` and
`data/parts/*.ron`, never code. This guide explains each number, how to check a
change, and the formulas behind them. The architecture is in
[sim: suspension and stability](../architecture/sim.md#suspension-and-stability),
and the file format in [Part data format](../specs/part-data-format.md).

![The art pickup in test.pickup.slalom, native client (one colour per part body)](../assets/img/fate-23/slalom.gif)

## The loop

1. Change a number in `data/vehicles/pickup_4x4_art.ron` (the pickup the tests
   drive) and `pickup_4x4.ron` (the primitive twin), or in a part file.
2. Run the four acceptance tests:
   `cargo test --release -p fate-game --test pickup -- --nocapture`. Each one
   prints what it measured.
3. Watch it: `cargo run --release -p fate-client-native -- --scene test.pickup.slalom`.
4. Run `cargo run -p fate-tools -- docs-gen`, so the tables in the docs follow.
5. If a golden replay changes (`scripts/ci/golden.sh`), say so in the PR. It
   needs the owner's approval.

## Suspension

Each corner has a trailing arm on a revolute joint (±0.35 rad). A spring
link runs from the frame's `ANCHOR_spring_*` to the arm's hub end
`ANCHOR_hub_*`, 0.45 m below it. The spring acts at the hub, so the wheel rate
is the spring rate.

$$
\omega_n = \sqrt{\frac{k}{m_c}}, \qquad
\zeta = \frac{c}{2\sqrt{k\,m_c}}, \qquad
\Delta_\text{static} = \frac{m_c\,g}{k}
$$

*Worked example:* the pickup is 1,503 kg, so each corner carries
$m_c \approx 376$ kg. With $k = 45{,}000$ N/m and $c = 4{,}500$ N·s/m:

- $\omega_n = 10.9$ rad/s (1.74 Hz);
- $\zeta = 4{,}500 / (2\sqrt{45{,}000 \times 376}) = 0.55$;
- static sag $= 376 \times 9.81 / 45{,}000 = 8.2$ cm.

Lower $\zeta$ bounces more after a jump. Higher $\zeta$ feels harsh over bumps.

## Anti-roll bars

A bar is a torsion spring between the two arms of an axle. With arm angles
$\theta_l$ and $\theta_r$ relative to the frame, it applies

$$
\tau = k_\text{ar}\,(\theta_l - \theta_r)
$$

to the left arm and $-\tau$ to the right, about the frame's X axis, so the
frame gets no net torque. For trailing arms of length $L$, it adds a
differential wheel rate of $k_\text{ar} / L^2$.

*Worked example:* the front bar has $k_\text{ar} = 8{,}000$ N·m/rad and
$L = 0.5$ m, so it adds 32,000 N/m against roll. The rear bar (5,000 N·m/rad)
adds 20,000 N/m. A stiffer front understeers more.

## Steering

The commanded angle follows the input at no more than `rate_rad_s`, within a
lock that shrinks with speed $v$:

$$
\delta_\text{max}(v) = \delta_0 + (\delta_\text{min} - \delta_0)\,
\mathrm{clamp}\!\left(\frac{v}{v_\text{min}}, 0, 1\right)
$$

*Worked example:* with $\delta_0 = 0.6$ rad, $\delta_\text{min} = 0.25$ rad and
$v_\text{min} = 33.3$ m/s (120 km/h), the lock at 60 km/h (16.7 m/s) is
$0.6 - 0.35 \times 0.5 = 0.425$ rad.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "Steering lock against speed",
  "width": "container",
  "height": 220,
  "data": {"values": [
{"kmh": 0, "rad": 0.600},
{"kmh": 10, "rad": 0.571},
{"kmh": 20, "rad": 0.542},
{"kmh": 30, "rad": 0.512},
{"kmh": 40, "rad": 0.483},
{"kmh": 50, "rad": 0.454},
{"kmh": 60, "rad": 0.425},
{"kmh": 70, "rad": 0.396},
{"kmh": 80, "rad": 0.367},
{"kmh": 90, "rad": 0.337},
{"kmh": 100, "rad": 0.308},
{"kmh": 110, "rad": 0.279},
{"kmh": 120, "rad": 0.250},
{"kmh": 130, "rad": 0.250},
{"kmh": 140, "rad": 0.250},
{"kmh": 150, "rad": 0.250},
{"kmh": 160, "rad": 0.250}
  ]},
  "mark": {"type": "line", "point": true, "tooltip": true},
  "encoding": {"x": {"field": "kmh", "type": "quantitative", "title": "Speed (km/h)"},
               "y": {"field": "rad", "type": "quantitative", "title": "Full lock (rad)", "scale": {"domain": [0, 0.65]}}}
}
```

Each front hub's steering motor drives its angle to the command with a PI
controller (P `gain`, I `integral_gain`). The integral term removes the 0.25°
toe-out that tyre drag leaves under a P controller alone.

**Self-centring (FATE-25).** The tyres' self-aligning torque
$M_z = (t_p + t_c)\,F_y$ acts on each front hub, where $t_p$ is the pneumatic
trail from the [tyre model](../architecture/sim.md#tyre-model) and $t_c$ the
caster trail (`caster_trail_m`). With the wheel centred and the truck above
3–8 m/s, the steering hold eases from `max_torque_nm` to `centred_torque_nm`
(150 N·m), as with hands off the wheel. The aligning torque then centres the
wheels. Parked or crawling, the hold stays firm.

FATE-23's driver aids (yaw damping and heading hold) are gone; the tyre model
replaces them.

![Straight-line drift against the heading-hold gain, before the aid was removed](../assets/img/fate-25/drift-vs-gain.svg)

## Temporary drive (until FATE-24)

Each wheel's spin-joint motor delivers a torque. It targets a speed well
beyond top speed and uses the torque as the motor's limit, which works for
impulse and multibody joints alike. The tyre model turns that torque into
grip. The torque fades out over `speed_fade_mps` below the speed cap
$u\,v_\text{max}$:

$$
\tau = \tau_d\,u\cdot\mathrm{clamp}\!\left(\frac{u\,v_\text{max} - v_w}{v_f}, 0, 1\right)
$$

Here $u$ is the throttle after its ramp, $v_w$ the wheel's tread speed and
$v_f$ the fade band.

*Worked example:* at full throttle ($u = 1$, $v_\text{max} = 40$ m/s,
$v_f = 2$ m/s) with the tread at 39 m/s, each wheel gets
$600 \times (40 - 39)/2 = 300$ N·m.

FATE-23's traction control and locked-diff coupling are gone. The tyre model
limits wheelspin, and FATE-24 adds the differentials.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.pickup.straight: speed against time (full throttle from 0.5 s)",
  "width": "container",
  "height": 220,
  "data": {"values": [
{"t": 0.02, "kmh": 0.6, "x": -0.008, "y": 0.986, "z": 0.5, "err_mm": 0.00},
{"t": 0.52, "kmh": 0.3, "x": -0.008, "y": 0.883, "z": 0.5, "err_mm": 0.04},
{"t": 1.02, "kmh": 1.9, "x": -0.008, "y": 0.890, "z": 0.6, "err_mm": 0.05},
{"t": 1.52, "kmh": 7.3, "x": -0.008, "y": 0.889, "z": 1.2, "err_mm": 0.07},
{"t": 2.02, "kmh": 14.3, "x": -0.008, "y": 0.888, "z": 2.8, "err_mm": 0.08},
{"t": 2.52, "kmh": 21.3, "x": -0.008, "y": 0.888, "z": 5.2, "err_mm": 0.08},
{"t": 3.02, "kmh": 28.3, "x": -0.008, "y": 0.888, "z": 8.7, "err_mm": 0.08},
{"t": 3.52, "kmh": 35.3, "x": -0.007, "y": 0.887, "z": 13.1, "err_mm": 0.08},
{"t": 4.02, "kmh": 42.2, "x": -0.006, "y": 0.886, "z": 18.5, "err_mm": 0.08},
{"t": 4.52, "kmh": 49.1, "x": -0.005, "y": 0.884, "z": 24.9, "err_mm": 0.09},
{"t": 5.02, "kmh": 55.7, "x": -0.004, "y": 0.881, "z": 32.1, "err_mm": 0.09},
{"t": 5.52, "kmh": 62.2, "x": -0.003, "y": 0.881, "z": 40.3, "err_mm": 0.13},
{"t": 6.02, "kmh": 68.2, "x": -0.003, "y": 0.878, "z": 49.4, "err_mm": 0.11},
{"t": 6.52, "kmh": 74.1, "x": -0.003, "y": 0.878, "z": 59.3, "err_mm": 0.07},
{"t": 7.02, "kmh": 79.7, "x": -0.004, "y": 0.878, "z": 70.0, "err_mm": 0.12},
{"t": 7.52, "kmh": 85.2, "x": -0.004, "y": 0.878, "z": 81.4, "err_mm": 0.14},
{"t": 8.02, "kmh": 90.6, "x": -0.005, "y": 0.879, "z": 93.6, "err_mm": 0.06},
{"t": 8.52, "kmh": 96.0, "x": -0.006, "y": 0.879, "z": 106.6, "err_mm": 0.06},
{"t": 9.02, "kmh": 101.3, "x": -0.006, "y": 0.879, "z": 120.3, "err_mm": 0.06},
{"t": 9.52, "kmh": 106.6, "x": -0.007, "y": 0.879, "z": 134.8, "err_mm": 0.06},
{"t": 10.02, "kmh": 111.9, "x": -0.007, "y": 0.879, "z": 149.9, "err_mm": 0.06},
{"t": 10.52, "kmh": 117.1, "x": -0.008, "y": 0.879, "z": 165.8, "err_mm": 0.06},
{"t": 11.02, "kmh": 122.2, "x": -0.009, "y": 0.879, "z": 182.5, "err_mm": 0.06},
{"t": 11.52, "kmh": 127.3, "x": -0.010, "y": 0.879, "z": 199.8, "err_mm": 0.06},
{"t": 12.02, "kmh": 132.4, "x": -0.011, "y": 0.879, "z": 217.8, "err_mm": 0.06},
{"t": 12.52, "kmh": 136.6, "x": -0.012, "y": 0.879, "z": 236.6, "err_mm": 0.06},
{"t": 13.02, "kmh": 138.9, "x": -0.013, "y": 0.880, "z": 255.7, "err_mm": 0.05},
{"t": 13.52, "kmh": 140.3, "x": -0.013, "y": 0.880, "z": 275.1, "err_mm": 0.07},
{"t": 14.02, "kmh": 141.0, "x": -0.014, "y": 0.880, "z": 294.6, "err_mm": 0.07},
{"t": 14.52, "kmh": 141.4, "x": -0.014, "y": 0.880, "z": 314.3, "err_mm": 0.08},
{"t": 15.02, "kmh": 141.7, "x": -0.014, "y": 0.880, "z": 333.9, "err_mm": 0.06},
{"t": 15.52, "kmh": 141.8, "x": -0.014, "y": 0.879, "z": 353.6, "err_mm": 0.06},
{"t": 16.02, "kmh": 142.0, "x": -0.014, "y": 0.879, "z": 373.3, "err_mm": 0.06},
{"t": 16.52, "kmh": 142.1, "x": -0.015, "y": 0.879, "z": 393.0, "err_mm": 0.05},
{"t": 17.02, "kmh": 142.1, "x": -0.015, "y": 0.879, "z": 412.8, "err_mm": 0.06},
{"t": 17.52, "kmh": 142.2, "x": -0.015, "y": 0.879, "z": 432.5, "err_mm": 0.06},
{"t": 18.02, "kmh": 142.2, "x": -0.015, "y": 0.879, "z": 452.3, "err_mm": 0.06},
{"t": 18.52, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 472.0, "err_mm": 0.05},
{"t": 19.02, "kmh": 142.3, "x": -0.014, "y": 0.879, "z": 491.8, "err_mm": 0.05},
{"t": 19.52, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 511.6, "err_mm": 0.05},
{"t": 20.02, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 531.3, "err_mm": 0.06},
{"t": 20.52, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 551.1, "err_mm": 0.12},
{"t": 21.02, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 570.9, "err_mm": 0.08},
{"t": 21.52, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 590.6, "err_mm": 0.07},
{"t": 22.02, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 610.4, "err_mm": 0.08},
{"t": 22.52, "kmh": 142.3, "x": -0.014, "y": 0.879, "z": 630.2, "err_mm": 0.06},
{"t": 23.02, "kmh": 142.3, "x": -0.013, "y": 0.879, "z": 649.9, "err_mm": 0.08},
{"t": 23.52, "kmh": 142.3, "x": -0.013, "y": 0.879, "z": 669.7, "err_mm": 0.07},
{"t": 24.02, "kmh": 142.3, "x": -0.013, "y": 0.879, "z": 689.5, "err_mm": 0.08},
{"t": 24.52, "kmh": 142.3, "x": -0.013, "y": 0.879, "z": 709.2, "err_mm": 0.08},
{"t": 25.02, "kmh": 142.3, "x": -0.013, "y": 0.879, "z": 729.0, "err_mm": 0.08},
{"t": 25.52, "kmh": 142.3, "x": -0.014, "y": 0.879, "z": 748.8, "err_mm": 0.08},
{"t": 26.02, "kmh": 142.3, "x": -0.014, "y": 0.879, "z": 768.5, "err_mm": 0.08},
{"t": 26.52, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 788.3, "err_mm": 0.08},
{"t": 27.02, "kmh": 142.3, "x": -0.015, "y": 0.879, "z": 808.1, "err_mm": 0.08},
{"t": 27.52, "kmh": 142.3, "x": -0.016, "y": 0.879, "z": 827.8, "err_mm": 0.08},
{"t": 28.02, "kmh": 142.3, "x": -0.016, "y": 0.879, "z": 847.6, "err_mm": 0.08},
{"t": 28.52, "kmh": 142.3, "x": -0.016, "y": 0.879, "z": 867.4, "err_mm": 0.08},
{"t": 29.02, "kmh": 142.3, "x": -0.017, "y": 0.879, "z": 887.1, "err_mm": 0.08},
{"t": 29.52, "kmh": 142.3, "x": -0.017, "y": 0.879, "z": 906.9, "err_mm": 0.08},
{"t": 30.02, "kmh": 142.3, "x": -0.018, "y": 0.879, "z": 926.7, "err_mm": 0.08},
{"t": 30.52, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 946.4, "err_mm": 0.07},
{"t": 31.02, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 966.2, "err_mm": 0.08},
{"t": 31.52, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 986.0, "err_mm": 0.08},
{"t": 32.02, "kmh": 142.3, "x": -0.020, "y": 0.879, "z": 1005.7, "err_mm": 0.08},
{"t": 32.52, "kmh": 142.3, "x": -0.020, "y": 0.879, "z": 1025.5, "err_mm": 0.13},
{"t": 33.02, "kmh": 142.3, "x": -0.020, "y": 0.879, "z": 1045.3, "err_mm": 0.12},
{"t": 33.52, "kmh": 142.3, "x": -0.020, "y": 0.879, "z": 1065.0, "err_mm": 0.12},
{"t": 34.02, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1084.8, "err_mm": 0.12},
{"t": 34.52, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1104.6, "err_mm": 0.12},
{"t": 35.02, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1124.3, "err_mm": 0.13},
{"t": 35.52, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1144.1, "err_mm": 0.13},
{"t": 36.02, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1163.9, "err_mm": 0.13},
{"t": 36.52, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1183.6, "err_mm": 0.13},
{"t": 37.02, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1203.4, "err_mm": 0.13},
{"t": 37.52, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1223.2, "err_mm": 0.13},
{"t": 38.02, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1242.9, "err_mm": 0.13},
{"t": 38.52, "kmh": 142.3, "x": -0.019, "y": 0.879, "z": 1262.7, "err_mm": 0.13},
{"t": 39.02, "kmh": 142.3, "x": -0.020, "y": 0.879, "z": 1282.4, "err_mm": 0.13},
{"t": 39.52, "kmh": 142.3, "x": -0.020, "y": 0.879, "z": 1302.2, "err_mm": 0.13}
  ]},
  "layer": [
    {"mark": {"type": "line", "tooltip": true},
     "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"},
                  "y": {"field": "kmh", "type": "quantitative", "title": "Speed (km/h)"}}},
    {"mark": {"type": "rule", "strokeDash": [4, 4], "color": "#c0392b"}, "encoding": {"y": {"datum": 100}}}
  ]
}
```

## Stability rules (06b §2) and how the pickup meets them

| Rule | How | Measured |
| --- | --- | --- |
| Mass ratio ≤ 1:60 across a joint | Arms 40 kg and hubs 30 kg (FATE-101 conditioning); the frame gives the mass back; chip 12 kg | Largest ratio 44:1 (frame to chip) |
| Inertia scale 4 on hubs and wheels | `inertia_scale: 4.0` in the arm, hub and tyre files | — |
| Multibody where the engine supports it | The hub → wheel spin joint (`multibody: true`); other joints stay impulse joints | See the table below |
| 4 substeps | `StepConfig` (2 outer × 2 inner, FATE-101) | — |
| CCD on wheels above 30 m/s | Off; `ccd: true` in a tyre file turns it on | No tunnelling at 142 km/h on flat ground |
| Joint error ≤ 2 cm in all tests | Mass conditioning plus the multibody spin joint | 0.3 mm (straight, slalom), 4.3 mm (jump landing), 1.7 mm (crash) |

`PhysicsWorld` cannot switch CCD on above a speed without a trait change (an
ADR), and always-on CCD costs time (0.258 against 0.244 ms per step). On flat
ground the wheels do not tunnel at 142 km/h. Terrain with thin features
(FATE-26, FATE-29) is where `ccd: true` would earn its cost.

Which joints are multibody (one pickup, M1 Pro, release):

| Configuration | Step p50 | Jump peak error | Crash peak error |
| --- | --- | --- | --- |
| All impulse joints | 0.210 ms | 9.5 mm | 23.7 mm |
| Spin joints multibody (shipping) | **0.244 ms** | **5.6 mm** | **1.1 mm** |
| Arm, steering, hub and spin joints multibody | 0.347 ms | 2.6 mm | 1.3 mm |

## The four acceptance tests

| Test | What it checks (06b §2) | Result |
| --- | --- | --- |
| `test.pickup.straight` | Reaches 100 km/h; drifts < 0.5 m over 500 m | 8.0 s to 100 km/h on the temporary drive (FATE-24 re-checks the < 12 s target with the stock inline-4); 0.18 m drift |
| `test.pickup.slalom` | No part separates; joint error ≤ 2 cm | 25 of 25 parts attached; 0.3 mm |
| `test.pickup.jump` | 2 m drop, settles within 1.5 s | Settles 0.47 s after landing; 4.3 mm at touchdown |
| `test.pickup.crash` | Wall at 80 km/h breaks panels, never the frame joints | 85 km/h impact; 3 panels off; arms, hubs, wheels and internals stay on; 1.7 mm |

The art pickup's weight split is part of the tuning. Its frame hulls put the
centre of mass forward, so 125 kg of the frame's mass sits in the utility bed
(`ART_BED_EXTRA` in the data generator). That gives roughly 55/45
front/rear; at 72/28 the truck oversteered and spun in the slalom. The
results above are sensitive to this split: with 150 or 175 kg the crash
joint error rose to 52–62 mm, and with 100 kg braking took 45.8 m.

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.pickup.jump: frame height and joint error after a 2 m drop",
  "width": "container",
  "height": 220,
  "data": {"values": [
{"t": 0.02, "kmh": 0.6, "x": -0.008, "y": 2.966, "z": 0.5, "err_mm": 0.00},
{"t": 0.07, "kmh": 2.4, "x": -0.008, "y": 2.945, "z": 0.5, "err_mm": 0.00},
{"t": 0.12, "kmh": 4.1, "x": -0.008, "y": 2.899, "z": 0.5, "err_mm": 0.00},
{"t": 0.17, "kmh": 5.9, "x": -0.008, "y": 2.828, "z": 0.5, "err_mm": 0.00},
{"t": 0.22, "kmh": 7.7, "x": -0.008, "y": 2.733, "z": 0.5, "err_mm": 0.00},
{"t": 0.27, "kmh": 9.4, "x": -0.008, "y": 2.614, "z": 0.5, "err_mm": 0.00},
{"t": 0.32, "kmh": 11.2, "x": -0.008, "y": 2.470, "z": 0.5, "err_mm": 0.00},
{"t": 0.37, "kmh": 12.9, "x": -0.008, "y": 2.301, "z": 0.5, "err_mm": 0.00},
{"t": 0.42, "kmh": 14.7, "x": -0.008, "y": 2.108, "z": 0.5, "err_mm": 0.00},
{"t": 0.47, "kmh": 16.5, "x": -0.008, "y": 1.890, "z": 0.5, "err_mm": 0.00},
{"t": 0.52, "kmh": 18.2, "x": -0.008, "y": 1.648, "z": 0.5, "err_mm": 0.00},
{"t": 0.57, "kmh": 20.0, "x": -0.008, "y": 1.381, "z": 0.5, "err_mm": 0.00},
{"t": 0.62, "kmh": 21.8, "x": -0.008, "y": 1.090, "z": 0.5, "err_mm": 0.00},
{"t": 0.67, "kmh": 13.0, "x": -0.008, "y": 0.841, "z": 0.5, "err_mm": 0.51},
{"t": 0.72, "kmh": 2.8, "x": -0.008, "y": 0.803, "z": 0.5, "err_mm": 1.58},
{"t": 0.77, "kmh": 2.7, "x": -0.007, "y": 0.841, "z": 0.5, "err_mm": 0.15},
{"t": 0.82, "kmh": 2.1, "x": -0.007, "y": 0.875, "z": 0.5, "err_mm": 0.10},
{"t": 0.87, "kmh": 1.3, "x": -0.007, "y": 0.899, "z": 0.5, "err_mm": 0.08},
{"t": 0.92, "kmh": 0.5, "x": -0.007, "y": 0.912, "z": 0.5, "err_mm": 0.09},
{"t": 0.97, "kmh": 0.0, "x": -0.007, "y": 0.915, "z": 0.5, "err_mm": 0.10},
{"t": 1.02, "kmh": 0.3, "x": -0.007, "y": 0.913, "z": 0.5, "err_mm": 0.10},
{"t": 1.07, "kmh": 0.5, "x": -0.007, "y": 0.907, "z": 0.5, "err_mm": 0.10},
{"t": 1.12, "kmh": 0.5, "x": -0.007, "y": 0.901, "z": 0.5, "err_mm": 0.10},
{"t": 1.17, "kmh": 0.4, "x": -0.007, "y": 0.895, "z": 0.5, "err_mm": 0.09},
{"t": 1.22, "kmh": 0.3, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 1.27, "kmh": 0.2, "x": -0.007, "y": 0.888, "z": 0.5, "err_mm": 0.09},
{"t": 1.32, "kmh": 0.1, "x": -0.007, "y": 0.887, "z": 0.5, "err_mm": 0.08},
{"t": 1.37, "kmh": 0.0, "x": -0.007, "y": 0.887, "z": 0.5, "err_mm": 0.08},
{"t": 1.42, "kmh": 0.1, "x": -0.007, "y": 0.887, "z": 0.5, "err_mm": 0.08},
{"t": 1.47, "kmh": 0.1, "x": -0.007, "y": 0.888, "z": 0.5, "err_mm": 0.08},
{"t": 1.52, "kmh": 0.1, "x": -0.007, "y": 0.889, "z": 0.5, "err_mm": 0.08},
{"t": 1.57, "kmh": 0.1, "x": -0.007, "y": 0.890, "z": 0.5, "err_mm": 0.08},
{"t": 1.62, "kmh": 0.1, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 1.67, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 1.72, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 1.77, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 1.82, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 1.87, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 1.92, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 1.97, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 2.02, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 2.07, "kmh": 0.0, "x": -0.007, "y": 0.890, "z": 0.5, "err_mm": 0.08},
{"t": 2.12, "kmh": 0.0, "x": -0.007, "y": 0.890, "z": 0.5, "err_mm": 0.08},
{"t": 2.17, "kmh": 0.0, "x": -0.007, "y": 0.890, "z": 0.5, "err_mm": 0.08},
{"t": 2.22, "kmh": 0.0, "x": -0.007, "y": 0.890, "z": 0.5, "err_mm": 0.08},
{"t": 2.27, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.08},
{"t": 2.32, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.37, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.42, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.47, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.52, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.57, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.62, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.67, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.72, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.77, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.82, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.87, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.92, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 2.97, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 3.02, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 3.07, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 3.12, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.09},
{"t": 3.17, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.22, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.27, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.32, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.37, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.42, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.47, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.52, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.57, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.62, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.67, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.72, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.10},
{"t": 3.77, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 3.82, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 3.87, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 3.92, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 3.97, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 4.02, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 4.07, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 4.12, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 4.17, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.11},
{"t": 4.22, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.27, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.32, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.37, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.42, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.47, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.52, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.57, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.62, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.67, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.72, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.77, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.82, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.87, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.92, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12},
{"t": 4.97, "kmh": 0.0, "x": -0.007, "y": 0.891, "z": 0.5, "err_mm": 0.12}
  ]},
  "layer": [
    {"mark": {"type": "line", "color": "#2f6db5", "tooltip": true},
     "encoding": {"x": {"field": "t", "type": "quantitative", "title": "Time (s)"},
                  "y": {"field": "y", "type": "quantitative", "title": "Frame height (m)"}}},
    {"mark": {"type": "line", "color": "#c0392b", "strokeDash": [3, 2], "tooltip": true},
     "encoding": {"x": {"field": "t", "type": "quantitative"},
                  "y": {"field": "err_mm", "type": "quantitative", "title": "Joint error (mm)"}}}
  ],
  "resolve": {"scale": {"y": "independent"}}
}
```

```vegalite
{
  "$schema": "https://vega.github.io/schema/vega-lite/v5.json",
  "description": "test.pickup.slalom: path seen from above",
  "width": "container",
  "height": 220,
  "data": {"values": [
{"t": 0.02, "kmh": 0.6, "x": -0.008, "y": 0.986, "z": 0.5, "err_mm": 0.00},
{"t": 0.52, "kmh": 0.3, "x": -0.008, "y": 0.883, "z": 0.5, "err_mm": 0.04},
{"t": 1.02, "kmh": 1.9, "x": -0.008, "y": 0.890, "z": 0.6, "err_mm": 0.05},
{"t": 1.52, "kmh": 5.0, "x": -0.008, "y": 0.890, "z": 1.1, "err_mm": 0.05},
{"t": 2.02, "kmh": 8.2, "x": -0.008, "y": 0.890, "z": 2.0, "err_mm": 0.06},
{"t": 2.52, "kmh": 11.3, "x": -0.008, "y": 0.890, "z": 3.4, "err_mm": 0.07},
{"t": 3.02, "kmh": 14.4, "x": -0.008, "y": 0.890, "z": 5.2, "err_mm": 0.08},
{"t": 3.52, "kmh": 17.6, "x": -0.008, "y": 0.890, "z": 7.4, "err_mm": 0.08},
{"t": 4.02, "kmh": 20.7, "x": -0.008, "y": 0.889, "z": 10.1, "err_mm": 0.08},
{"t": 4.52, "kmh": 23.8, "x": -0.007, "y": 0.889, "z": 13.2, "err_mm": 0.09},
{"t": 5.02, "kmh": 27.0, "x": -0.007, "y": 0.889, "z": 16.7, "err_mm": 0.08},
{"t": 5.52, "kmh": 30.1, "x": -0.006, "y": 0.889, "z": 20.7, "err_mm": 0.08},
{"t": 6.02, "kmh": 33.2, "x": -0.006, "y": 0.888, "z": 25.0, "err_mm": 0.09},
{"t": 6.52, "kmh": 34.6, "x": 0.894, "y": 0.892, "z": 29.6, "err_mm": 0.09},
{"t": 7.02, "kmh": 37.3, "x": 2.897, "y": 0.887, "z": 34.2, "err_mm": 0.08},
{"t": 7.52, "kmh": 39.6, "x": 4.439, "y": 0.890, "z": 39.3, "err_mm": 0.09},
{"t": 8.02, "kmh": 40.6, "x": 4.136, "y": 0.896, "z": 44.8, "err_mm": 0.10},
{"t": 8.52, "kmh": 42.0, "x": 1.639, "y": 0.888, "z": 49.9, "err_mm": 0.08},
{"t": 9.02, "kmh": 44.7, "x": -2.086, "y": 0.886, "z": 54.6, "err_mm": 0.08},
{"t": 9.52, "kmh": 46.9, "x": -5.488, "y": 0.888, "z": 60.0, "err_mm": 0.08},
{"t": 10.02, "kmh": 47.8, "x": -7.129, "y": 0.896, "z": 66.4, "err_mm": 0.13},
{"t": 10.52, "kmh": 49.0, "x": -6.458, "y": 0.889, "z": 73.0, "err_mm": 0.11},
{"t": 11.02, "kmh": 51.6, "x": -4.082, "y": 0.885, "z": 79.6, "err_mm": 0.08},
{"t": 11.52, "kmh": 53.9, "x": -2.223, "y": 0.888, "z": 86.6, "err_mm": 0.11},
{"t": 12.02, "kmh": 54.7, "x": -2.403, "y": 0.895, "z": 94.2, "err_mm": 0.15},
{"t": 12.52, "kmh": 55.3, "x": -4.913, "y": 0.889, "z": 101.3, "err_mm": 0.13},
{"t": 13.02, "kmh": 57.3, "x": -9.247, "y": 0.884, "z": 107.8, "err_mm": 0.07},
{"t": 13.52, "kmh": 58.4, "x": -13.209, "y": 0.889, "z": 114.8, "err_mm": 0.11},
{"t": 14.02, "kmh": 57.9, "x": -15.188, "y": 0.895, "z": 122.6, "err_mm": 0.15},
{"t": 14.52, "kmh": 57.7, "x": -14.788, "y": 0.889, "z": 130.6, "err_mm": 0.14},
{"t": 15.02, "kmh": 59.1, "x": -12.387, "y": 0.884, "z": 138.3, "err_mm": 0.08},
{"t": 15.52, "kmh": 59.8, "x": -10.482, "y": 0.890, "z": 146.4, "err_mm": 0.12},
{"t": 16.02, "kmh": 59.1, "x": -10.740, "y": 0.895, "z": 154.6, "err_mm": 0.16},
{"t": 16.52, "kmh": 58.6, "x": -13.316, "y": 0.890, "z": 162.3, "err_mm": 0.15},
{"t": 17.02, "kmh": 59.8, "x": -17.767, "y": 0.883, "z": 169.2, "err_mm": 0.08},
{"t": 17.52, "kmh": 60.3, "x": -21.837, "y": 0.889, "z": 176.5, "err_mm": 0.12},
{"t": 18.02, "kmh": 59.4, "x": -23.868, "y": 0.895, "z": 184.5, "err_mm": 0.15},
{"t": 18.52, "kmh": 58.8, "x": -23.511, "y": 0.890, "z": 192.6, "err_mm": 0.14},
{"t": 19.02, "kmh": 59.9, "x": -21.125, "y": 0.883, "z": 200.5, "err_mm": 0.08},
{"t": 19.52, "kmh": 60.4, "x": -19.229, "y": 0.890, "z": 208.7, "err_mm": 0.13},
{"t": 20.02, "kmh": 59.6, "x": -19.507, "y": 0.895, "z": 217.0, "err_mm": 0.16},
{"t": 20.52, "kmh": 59.0, "x": -22.102, "y": 0.890, "z": 224.7, "err_mm": 0.15},
{"t": 21.02, "kmh": 60.1, "x": -26.575, "y": 0.883, "z": 231.7, "err_mm": 0.07},
{"t": 21.52, "kmh": 60.5, "x": -30.669, "y": 0.889, "z": 239.0, "err_mm": 0.12},
{"t": 22.02, "kmh": 59.5, "x": -32.718, "y": 0.895, "z": 247.0, "err_mm": 0.16},
{"t": 22.52, "kmh": 58.9, "x": -32.378, "y": 0.890, "z": 255.2, "err_mm": 0.14},
{"t": 23.02, "kmh": 60.0, "x": -30.006, "y": 0.883, "z": 263.1, "err_mm": 0.10},
{"t": 23.52, "kmh": 60.5, "x": -28.123, "y": 0.890, "z": 271.3, "err_mm": 0.13},
{"t": 24.02, "kmh": 59.7, "x": -28.416, "y": 0.895, "z": 279.6, "err_mm": 0.16},
{"t": 24.52, "kmh": 59.1, "x": -31.025, "y": 0.890, "z": 287.4, "err_mm": 0.15},
{"t": 25.02, "kmh": 60.1, "x": -35.512, "y": 0.883, "z": 294.3, "err_mm": 0.07},
{"t": 25.52, "kmh": 60.6, "x": -39.620, "y": 0.889, "z": 301.6, "err_mm": 0.12},
{"t": 26.02, "kmh": 59.5, "x": -41.683, "y": 0.895, "z": 309.7, "err_mm": 0.15},
{"t": 26.52, "kmh": 58.9, "x": -41.358, "y": 0.890, "z": 317.8, "err_mm": 0.15},
{"t": 27.02, "kmh": 60.0, "x": -39.000, "y": 0.883, "z": 325.7, "err_mm": 0.08},
{"t": 27.52, "kmh": 60.5, "x": -37.131, "y": 0.890, "z": 333.9, "err_mm": 0.13},
{"t": 28.02, "kmh": 59.7, "x": -37.439, "y": 0.895, "z": 342.2, "err_mm": 0.16},
{"t": 28.52, "kmh": 59.1, "x": -40.062, "y": 0.890, "z": 350.0, "err_mm": 0.15},
{"t": 29.02, "kmh": 60.1, "x": -44.560, "y": 0.883, "z": 356.9, "err_mm": 0.12},
{"t": 29.52, "kmh": 60.6, "x": -48.681, "y": 0.889, "z": 364.2, "err_mm": 0.12}
  ]},
  "mark": {"type": "line", "point": true, "tooltip": true},
  "encoding": {"x": {"field": "z", "type": "quantitative", "title": "Distance forward (m)"},
               "y": {"field": "x", "type": "quantitative", "title": "Sideways (m)"},
               "order": {"field": "t"}}
}
```

## The tuning tables

Generated from `data/vehicles/pickup_4x4_art.ron`:

--8<-- "reference/generated/vehicle-pickup_4x4_art.md"
