# Power cell

FATE-24 implements the power-cell drain, an owner-approved mechanic.
FATE-97 builds the full charge system later. This page covers the drain and
limp mode.

Every vehicle carries a power cell, a part of kind `Battery` with
`Battery((capacity_kwh, limp_power_frac))` stats. The engine's output power
drains it every tick:

$$
P = T_e\,\omega_e \ (\ge 0), \qquad E \leftarrow \max(0,\ E - P\,\Delta t)
$$

When the cell is empty, the engine's torque is capped so that its power
stays at or below `limp_power_frac` of rated power:

$$
T_e \le \frac{f_\text{limp}\,P_\text{rated}}{\omega_e}
$$

The vehicle slows down but **never strands**: 35% of the stock engine's
106 kW is 37 kW, enough to cruise at about 100 km/h on flat ground and to
crawl up most slopes in low range.

*Worked example:* the stock 20 kWh cell at full throttle and peak power
(106 kW) lasts $20 / 106 \times 60 \approx 11$ minutes. Cruising at
80 km/h needs about 25 kW against drag, so it lasts about 48 minutes.

--8<-- "reference/generated/drivetrain-diffs-cells.md"

| Telemetry (`DrivetrainTelemetry`) | Meaning |
| --- | --- |
| `charge_kwh` | Energy left |
| `limp` | The cell is empty and power is capped |
| `kw` | Engine output now |
| `heat` | Accumulated heat, for Cooling later |

The unit test `a_drained_cell_caps_power_at_35_percent` checks the cap.
`driving_drains_the_cell_and_makes_heat` checks the drain: 88 kW for 1 s uses
0.024 kWh.

!!! note "Later"
    FATE-97 adds charge points, charging rates and the HUD gauge. Electric
    motors and turbines keep this data shape (Phase 5).
