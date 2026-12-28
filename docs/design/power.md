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
    - **The 8% floor is faster than "about 20 km/h" on flat ground.** With
      the drivetrain's drag and rolling resistance, 8% of the art pickup's
      106 kW (8.5 kW) holds about 56 km/h on a flat road; on a climb it
      crawls. The owner's rule (never stranded) and the acceptance
      (18 km/h or more) hold either way; the floor is one number in
      `data/power.ron` if it should be lower.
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
| 0 | floor of 8% of rated | off | CELL EMPTY (red) |

The cap limits the engine's torque so its power stays under the cap,
$T_e \le f\,P_\text{rated}/\omega_e$. At 0 the vehicle still drives:
`an_empty_cell_keeps_18_km_h_for_five_minutes` runs the art pickup empty
for 5 minutes and it never drops below 24 km/h (it cruises at about
56 km/h).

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

- `cargo test --release -p fate-game --test power`: the empty cell keeps
  18 km/h or more for 5 minutes; limp mode starts at 10% and caps power at
  15%; a grid point charges at 50 kW within 1%; the range estimate is
  within 15%; a generator tops up once by 25%.
- `cargo test -p fate-sim energy drivetrain`: the limp tiers, the drain,
  and the 8% and 15% caps in the drivetrain.
