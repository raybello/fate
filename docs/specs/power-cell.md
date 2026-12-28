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

Below 10% of capacity the engine's torque is capped so its power stays at
or below 15% of rated, and at 0 at 8% of rated:

$$
T_e \le \frac{f\,P_\text{rated}}{\omega_e}, \qquad f = \begin{cases} 0.15 & 0 < E < 0.1\,E_\text{max} \\ 0.08 & E = 0 \end{cases}
$$

The vehicle slows down but **never strands**: the art pickup holds about
56 km/h on flat ground with an empty cell.

--8<-- "reference/generated/drivetrain-diffs-cells.md"

| Telemetry (`DrivetrainTelemetry`) | Meaning |
| --- | --- |
| `charge_kwh`, `charge_frac` | Energy left, and as a share of capacity |
| `limp` | Below 10%: power capped, abilities off |
| `empty` | At 0: power at its floor |
| `drain_kw` | What the cell gave last tick |
| `kw` | Engine output now |
| `heat` | Accumulated heat |

The unit test `a_drained_cell_keeps_an_8_percent_floor_and_a_low_one_15`
checks both caps. `driving_drains_the_cell_and_makes_heat` checks the drain.
