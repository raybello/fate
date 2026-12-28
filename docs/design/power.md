# Power cell, limp mode and grid points

FATE-97, Plane spec 07a §8 (owner-approved mechanic, FATE-88). Every
vehicle runs on its power cell, combustion engines included ("alien
conversion"), so charge is the one resource. The cell is recharged at grid
points. **A flat cell slows the vehicle to a crawl but never strands it.**

The rules are `fate_sim::energy::PowerRules`, which the drivetrain runs
every tick; grid points, the range estimate and the generator top-up are
`fate_game::power`. Every number is in `data/power.ron`; the cell's
capacity is its part's (`data/parts/battery_*.ron`).

??? warning "Differences from Plane (spec 07a §8 and FATE-97)"
    - **The floor is 3% of rated power at the wheels, with a 22 km/h
      governor**, not an 8% engine cap. Plane asks for "about 20 km/h" on
      flat ground and never stranded. 8% of the art pickup's 106 kW held
      56 km/h on the flat. Capped at the engine, it also stalled on any
      climb over 2%. 3% at the wheels climbs to 26%, and the governor
      (`empty_top_kmh`) holds 22 km/h on the flat. See
      [Empty cell](#empty-cell) for the chart.
    - **The cell is the `Battery` part.** The vehicles' existing cells keep
      their capacities (the art pickup's is 20 kWh, lead-acid); the lithium
      (45 kWh) and solid-state (70 kWh) cells and their perks come with the
      loot and crafting data. Limp mode is the same for every cell, so the
      per-part `limp_power_frac` (FATE-24's 35% cap) is gone.
    - **Abilities pay per cast.** FATE-51's casts spend their kWh from the
      cell at once (`ability_systems::cell_of`, `set_charge`) and are refused
      in limp mode, which now starts below 10% (it was 0 kWh). The steady
      `ability_kw` term in the drain is wired for abilities that hold a
      draw, and is 0 today.
    - **Activities start full.** The garage keeps each vehicle's charge
      (`GarageVehicle::charge`, `garage::set_charge` to restore it); a
      vehicle spawned for a run starts with a full cell.
    - **The range estimate is a distance.** Plane divides the charge left
      by the average draw, which is a time; times the average speed over
      the same minute it is the range in km, as the HUD shows it.

## Drain

Every tick the cell gives

$$
P_\text{drain} = P_\text{engine} + P_\text{abilities} + 0.2\ \text{kW},
\qquad E \leftarrow \max(0,\ E - P_\text{drain}\,\Delta t)
$$

where $P_\text{engine} = T_e\,\omega_e \ge 0$ is the engine's output: the
power at the wheels divided by the drivetrain's efficiency, as Plane's
`wheel_power / drivetrain_eff` asks. Engine braking gives nothing back.

**Worked example.** The art pickup at a light throttle (0.3) cruises at
72 km/h on the flat and draws about 14 kW: its 20 kWh cell lasts
$20 / 14 \approx 1.4$ h, about 100 km. Flat out at its 106 kW peak it lasts
about 11 minutes.

## Limp mode

| Charge | Engine power | Abilities | HUD |
| --- | --- | --- | --- |
| 10% or more | full | on | CHARGE |
| below 10% | capped at 15% of rated | off | LIMP MODE (red) |
| 0 | floor of 3% of rated, at the wheels; drive cut above 22 km/h | off | CELL EMPTY (red) |

The cap limits the power delivered at the driven wheels. When
$\sum_i \max(0,\ T_i\,\omega_i)$ is above $f\,P_\text{rated}$, every
positive wheel torque is scaled down by the same factor. The cell then pays
for the wheel power divided by the efficiency.

## Empty cell

At 0 the floor is $f = 0.03$, and the game's governor fades the throttle
to 0 over the last 2 km/h below `empty_top_kmh` (22 km/h). The wheels get
the floor's power at any speed. A slow wheel therefore gets a large torque,
so the vehicle pulls away uphill:

$$
v = \frac{f\,P_\text{rated}}{m g\,(\sin\theta + C_r\cos\theta) + \tfrac12\rho\,C_dA\,v^2}
$$

**Worked example.** The art pickup (1,503 kg, $C_r = 0.015$) has
$0.03 \times 106 = 3.18$ kW at the wheels. On the steepest road grade,
8.7% ($\theta = 4.97°$), the climb takes 1,278 N and rolling takes 220 N.
That gives $3180 / 1498 = 2.1$ m/s, or 7.6 km/h; the simulation gives
6.8 km/h with tyre slip. On the flat the floor alone would reach about
32 km/h, so the governor holds it to 22 km/h.

The steepest road grade is the steepest 4 m stretch of the road from the
spawn to the settlement over world seeds 1 to 10. Mission 1's drive and
Mission 2's camp both use that road. Off the road, the empty pickup still
moves up to a 26% grade and stalls at 28%.

The first model capped the engine's torque at $f\,P_\text{rated}/\omega_e$
instead. Pulling away, the engine turns fast while the wheels turn slowly
through a slipping clutch, so the wheels got almost no torque. The pickup
stalled on anything steeper than 2% (`CapAt::Engine`, kept for this
comparison).

```mermaid
xychart-beta
    title "Empty art pickup: speed against grade, 3% floor, km/h"
    x-axis "grade, %" [0, 2, 4, 6, 8, 10, 12, 14, 16, 18, 20, 22, 24, 26, 28, 30]
    y-axis "km/h" 0 --> 24
    line [21.8, 20.1, 13.3, 9.6, 7.4, 5.8, 4.6, 3.8, 3.4, 3.2, 3.1, 2.9, 2.8, 2.7, 0, 0]
    line [10.3, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0]
```

The upper line is the cap at the wheels (shipped); the lower is the cap at
the engine. The data comes from `slope_chart` in `tests/power.rs`. Lowering
the floor slows every climb:

| Floor | Flat (no governor) | 8.7% road | 10% |
| --- | --- | --- | --- |
| 2.0% | 24.8 | 4.2 | 3.6 |
| 2.5% | 28.8 | 5.5 | 4.7 |
| **3.0%** | 32.3 | 6.8 | 5.8 |
| 3.5% | 35.6 | 8.0 | 6.9 |
| 4.0% | 38.5 | 9.3 | 8.0 |

`an_empty_cell_keeps_18_km_h_for_five_minutes` drives the art pickup empty
for 5 minutes on the flat. It holds 21.7 km/h throughout.

## Grid points

A grid point charges a vehicle within 4 m that is slower than 5 km/h, at
50 kW (150 kW once the settlement's Power grid project is built, FATE-78).
Charging starts by itself; the HUD shows CHARGING. The camp's `grid_point`
slot (`data/settlements/camp.ron`, the pylon) is a grid point once the camp
is unlocked.

**Worked example.** From half charge (10 kWh), 60 s at a grid point adds
$50 \times 60 / 3600 = 0.833$ kWh, less 0.003 kWh of idle draw; a full
20 kWh cell takes 24 minutes from empty.

A **derelict generator** (`possess.generator`) tops the home vehicle's cell
up by 25% of its capacity the first time it is possessed, and never again.

## Range estimate

The HUD shows the charge in kWh and the range left:

$$
R = \frac{E}{\bar P}\,\bar v
$$

with $\bar P$ the average draw and $\bar v$ the average speed over the last
60 s. `the_range_estimate_is_within_15_percent` drives a steady loop and
compares the estimate with the distance actually driven to empty: 3.01 km
against 3.01 km.

## Tests

- `cargo test --release -p fate-game --test power`:
    - the empty cell keeps 18 to 23 km/h for 5 minutes;
    - limp mode starts at 10% and caps power at 15%;
    - a grid point charges at 50 kW within 1%;
    - the range estimate is within 15%;
    - a generator tops up once by 25%;
    - the empty pickup climbs the steepest road at 5 km/h or more;
    - at 24% it still makes 2 km/h, where the engine cap is stranded.
- `-- --ignored --nocapture` also runs `sweep_the_empty_floor` and
  `slope_chart`, which give the table and the chart above.
- `cargo test -p fate-sim energy drivetrain`: the limp tiers, the drain,
  the 3% and 15% caps at the wheels, and
  `the_wheel_cap_pulls_away_where_the_engine_cap_could_not`.
