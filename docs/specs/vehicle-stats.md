# Vehicle stats from parts

FATE-33, Plane spec 06b §12. Every stat the player sees is computed from the
installed parts, so the number matches how the vehicle drives. The proposal
and the tuning rules are in
[Reference, Vehicle stats](../reference/formulas/stats.md).

??? warning "Differences from Plane (spec 06b §12 and FATE-33)"
    - **`compute` also takes the vehicle definition:**
      `stats::compute(&VehicleDef, &VehicleAssembly, &PartLibrary)`. The
      springs, anti-roll bars, steering, drag and diff choice are in the
      definition, not in the assembly.
    - **Top speed and acceleration are analytic, not simulated.** Top speed
      solves force = resistance in each gear. The 0–100 km/h time integrates
      the same forces with the gearbox's own shift point (92 % of redline) and
      shift time. The acceptance test compares both with the simulated
      `test.pickup.accel` run: +2.1 % and +1.5 %, inside ±8 %.
    - **Roll stiffness ignores the suspension's motion ratio.** It uses
      $k\,t^2/2$ per axle plus the bars.
    - **Payload needs three constants the parts do not have yet:** the usable
      suspension travel (0.12 m), a frame rating per point of frame health
      (0.5 kg) and the cargo density (800 kg/m³, Plane's number). The stock
      pickup's limit is its springs.
    - **Resonance comes from a chip table in `data/stats.ron`.** The core
      chip part has no energy field yet. `chip.core` is set to 20.
    - **Armour is any attached part whose id contains `armour`**, such as the
      FATE-35 `panel.armour_sheet`. There is no armour part kind.
    - **`stats::preview(def, lib)`** assembles a definition in a scratch world
      to get its stats without a live vehicle. The garage's comparison and
      docs-gen use it.
    - **FATE-35's interim tyre means are gone.** `garage::stats_of` returns
      these stats, and `test.craft.fit` checks the street → all-terrain change
      through `stats::compare`.

## The scale

Each stat maps a physical value $x$ onto 0–100:

$$
s = \operatorname{clamp}\!\left(100 \cdot \frac{x - x_{\min}}{x_{\max} - x_{\min}},\ 0,\ 100\right)
$$

Generated from `data/stats.ron`:

--8<-- "reference/generated/stats-constants.md"

## Estimators

**Top speed.** With mass $m$, wheel radius $r$, overall ratio $G_i$ in gear
$i$, gearbox efficiency $\eta$ and engine torque $T(\omega)$:

$$
F_i(v) = \min\!\left(\frac{T(\omega)\,G_i\,\eta}{r},\ \mu\,f_\text{load}\,m g\,\phi\right),
\qquad
\omega = \frac{v\,G_i}{r}, \qquad
R(v) = \tfrac12 \rho C_d A\, v^2 + c_\text{rr}\, m g
$$

Here $\phi$ is 1 with a centre diff (all four wheels drive) and 0.5 without.
$v_\max$ is the highest $v$ at or below the redline where some gear has
$F_i(v) \ge R(v)$.

**Acceleration.** $x = 1 / t_{0\text{–}100}$. The time integrates
$\dot v = (F_i(v) - R(v)) / m_\text{eff}$ in steps of 0.01 s. In first gear
the clutch slips at the launch rpm. The car shifts up at 92 % of redline and
coasts for the gearbox's shift time. The effective mass adds the wheels'
spin inertia, plus the engine's when the clutch is closed:

$$
m_\text{eff} = m + \frac{I_\text{wheels}}{r^2} + \frac{I_\text{engine}\, G_i^2}{r^2}
$$

**Handling.** A weighted blend of three normalised terms: steering rate, the
inverse of the centre-of-gravity height (mass-weighted from the parts'
poses) and roll stiffness
$K = \sum_\text{axles} k\,t^2/2 + \sum K_\text{bars}$.

**Grip.** The tyres' asphalt $\mu_\text{peak}$ times the tyre model's load
factor at the static load $F_z = mg/4$:
$f_\text{load} = 1 - 0.10\,(F_z / 3700 - 1)$.

**Traction.** The tyres' mean off-road $\mu_\text{peak}$ (dirt, sand, mud,
rock), times the mean diff factor of the two axles.

**Durability.** Frame health, plus armour health, plus the sum of the
mounts' break impulses / 1000. It uses current health, so damage lowers it.

**Payload.** The smallest of the spring capacity
$\sum k \cdot 0.12\ \text{m} / g$, the frame rating and the bed volume
× 800 kg/m³.

**Efficiency.** $x = 1 / E$, where $E$ is the energy per km at 60 km/h
through the gearbox:

$$
E = \frac{R(v)\cdot 1000\ \text{m}}{\eta \cdot 3.6\times10^6\ \text{J/kWh}}
$$

**Resonance.** The core chip's energy capacity.

## Worked example: the stock pickup

The art pickup weighs 1,503 kg on 0.375 m tyres. It has the rusted inline-4
(210 N·m peak at 4,000 rpm) and a five-speed (final drive 4.1,
$\eta = 0.9$), and $C_dA = 1.45\ \text{m}^2$. In 4th gear
($G = 4.1$) at 160 km/h ($v = 44.4$ m/s), the engine turns
$44.4 / 0.375 \times 4.1 \times 60/2\pi = 4{,}640$ rpm, where it makes
199.3 N·m (between 210 N·m at 4,000 rpm and 185 N·m at 5,500 rpm):

$$
F = \frac{199.3 \times 4.1 \times 0.9}{0.375} = 1{,}961\ \text{N}, \qquad
R = \tfrac12 \cdot 1.2 \cdot 1.45 \cdot 44.4^2 + 0.015 \cdot 1503 \cdot 9.81 = 1{,}940\ \text{N}
$$

The force is still slightly above the resistance, so the solver settles a
little higher, at 160.8 km/h. The simulated run tops out at 157.5 km/h.
That gives

$$
s_\text{top} = 100 \cdot \frac{160.8 - 60}{300 - 60} = 42
$$

The analytic 0–100 km/h is 11.63 s (the simulation takes 11.45 s), so
$x = 0.086$ and $s_\text{acc} = 100 \cdot (0.086 - 0.04) / (0.333 - 0.04) = 16$.

## Every vehicle

Generated by `fate-tools docs-gen` from `data/vehicles/*.ron`. Each cell is
the score, with the physical value in brackets. More pack vehicles appear here
as FATE-109 adds their files.

--8<-- "reference/generated/vehicle-stats.md"

--8<-- "reference/generated/vehicle-stats-chart.md"

## In the game

`stats::install` keeps a `StatsOf` component on every vehicle. Scenes and
clients that show stats call it (it is not part of `vehicle::install`: adding
a system there reorders the schedule and so changes existing golden replays). Each tick it hashes which parts are attached and their
health, and recomputes only when the hash changes. A garage swap makes a new
vehicle entity, which gets fresh stats. `stats::compare(current, with_part)`
gives the score change of every stat, for the garage's preview.
`compute` takes 0.03 ms in release (budget 0.1 ms), and a release-build test
checks that.

The acceptance tests (`crates/game/tests/stats.rs`, and unit tests on
each stat in `game::stats`) check that:

- the analytic top speed and 0–100 km/h time are within ±8 % of
  `test.pickup.accel`;
- damage to the frame lowers durability by exactly the lost health;
- street → all-terrain tyres lower grip and raise traction, by sizes like the
  parts table's (`test.craft.fit`).
