# Power cell

FATE-24 implemented the power-cell drain; FATE-97 built the full charge
system. The design, the limp tiers, grid points and the range estimate are
on [Power cell, limp mode and grid points](../design/power.md). This page
keeps the drivetrain side.

Every vehicle carries a power cell, a part of kind `Battery` with
`Battery((capacity_kwh))` stats. Every tick the cell feeds the engine's
output, the abilities and a 0.2 kW idle draw (`data/power.ron`):

$$
P = T_e\,\omega_e + P_\text{abilities} + 0.2, \qquad E \leftarrow \max(0,\ E - P\,\Delta t)
$$

Below 10% of capacity the power delivered at the driven wheels is capped
at 15% of rated, and at 0 at 3% of rated. Past the cap, every positive
wheel torque is scaled by the same factor:

$$
\sum_i \max(0,\ T_i\,\omega_i) \le f\,P_\text{rated}, \qquad f = \begin{cases} 0.15 & 0 < E < 0.1\,E_\text{max} \\ 0.03 & E = 0 \end{cases}
$$

The vehicle slows down but **never strands**. With an empty cell the art
pickup climbs the steepest road (8.7%) at 6.8 km/h and still moves at 26%.
The game cuts the drive above `empty_top_kmh` (22 km/h) on the flat. While
capped, the cell pays for the wheel power divided by the efficiency.
`PowerRules::cap_at = Engine` keeps the first model, a torque cap of
$f\,P_\text{rated}/\omega_e$ at the engine, for comparison: it stalls on a
2% climb.

--8<-- "reference/generated/drivetrain-diffs-cells.md"

| Telemetry (`DrivetrainTelemetry`) | Meaning |
| --- | --- |
| `charge_kwh`, `charge_frac` | Energy left, and as a share of capacity |
| `limp` | Below 10%: power capped, abilities off |
| `empty` | At 0: power at its floor |
| `drain_kw` | What the cell gave last tick |
| `kw` | Engine output now |
| `wheel_kw` | Power at the driven wheels now (what the cap limits) |
| `heat` | Accumulated heat |

The unit test `a_drained_cell_keeps_a_3_percent_floor_and_a_low_one_15`
checks both caps, and `the_wheel_cap_pulls_away_where_the_engine_cap_could_not`
the launch torque. `driving_drains_the_cell_and_makes_heat` checks the drain.
