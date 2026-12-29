# Core chips

FATE-51, spec 07a §12. The alien carries four core chips: Cortex, Sensor,
Conduit and Heart. Each chip item rolls points across six stats.
**The chips belong to the account, not to a vehicle**, so they and the
abilities they tune follow the player from vehicle to vehicle. The
vehicle's `chip.core` part is where the alien sits, and has no slots.

??? warning "Differences from Plane (spec 07a §12 and FATE-51)"
    - **The chip slots are on the account** (`account.chips`;
      `MetaStore::equip_chip` and `unequip_chip`), so a vehicle swap keeps
      them. 07a leaves open where the four slots live.
    - **Chips drop; nothing crafts them.** Their points are rolled by the
      server's loot roller (`fate_meta::loot`), like every valuable roll.
    - **Each chip has a primary and a secondary stat** (owner decision,
      FATE-51 review). It rolls them from its slot's options, and they take
      most of its points: 50 % and 30 %, with the rest spread over the other
      four. Every stat is a primary option in two slots and a secondary
      option in the other two, so a matched set can reach the cap. With an
      even spread a stat almost never reached it. See
      [what four chips sum to](#what-four-chips-sum-to).
    - **Exotic chips** roll Legendary's range, plus their table entry's
      fixed perk.

## Points

A chip of tier $r$ rolls a total $T$ uniformly in that tier's range. It
picks a primary stat from its slot's primary options and a secondary stat
from its secondary options. Each point then goes to the primary with
probability $w_p = 0.5$, to the secondary with $w_s = 0.3$, and otherwise
to one of the other four stats ($0.05$ each):

| Slot | Primary options | Secondary options |
| --- | --- | --- |
| Cortex | Resonance, Pulse, Integrity | Surge, Sync, Overclock |
| Sensor | Pulse, Surge, Sync | Resonance, Integrity, Overclock |
| Conduit | Resonance, Surge, Overclock | Pulse, Integrity, Sync |
| Heart | Integrity, Sync, Overclock | Resonance, Pulse, Surge |

The points are summed over the four slots, and each sum is capped at 100. A stat's points are
summed over the four slots, and the sum is capped at 100:

$$
S_k = \min\left(100,\ \sum_{\text{slots}} p_{k}\right)
$$

## Effects

| Stat | Formula | Applied in the sim |
| --- | --- | --- |
| Resonance | Super charge rate $\times\,(1 + R/100)$ | The Super meter (`ability_systems`) |
| Pulse | EMP cooldown $\times\,(1 - 0.5\,P/100)$ | The EMP's cooldown |
| Surge | Dash cooldown $\times\,(1 - 0.5\,S/100)$ | The dash's cooldown |
| Integrity | Damage taken $\times\,(1 - \min(0.25,\ 0.0025\,I))$ | Weapon and drone hits on the driven vehicle (`damage`) |
| Sync | Steering rate $\times\,(1 + 0.0015\,\text{Sync})$; aim-assist cone $0.02° \times \text{Sync}$ | The steering response (`vehicle::apply_vehicle_controls`); the aim cone takes effect with FATE-143, whose aiming calls `ability_systems::sync_aim_cone_rad` |
| Overclock | Heat dissipation and reload speed $\times\,(1 + 0.003\,O)$ (FATE-49's weapons) | `weapons::Mount::step_overclocked` |

A stat applies only when the alien has chips, so a scene or golden replay
without chips runs the plain arithmetic. The driven vehicle is the one whose
`DriverInput` is the alien's player. Integrity does not reduce crash or
contact damage, only hits (`HitEvent`). Tests: `crates/game/tests/chip_stats.rs`.

!!! note "Aim assist is not built yet"
    The 07a spec defines Sync's aim-assist cone, but the weapons have no aim
    assist. The cone takes effect with FATE-143, whose aiming calls
    `sync_aim_cone_rad`. Until then Sync changes only the steering. Sync has
    no turret slew-rate rule.

**Worked example.** A Cortex chip with 30 Pulse and a Heart chip with 40
Pulse sum to $P = 70$. The EMP's 30 s cooldown becomes

$$
30 \times (1 - 0.5 \times 70/100) = 30 \times 0.65 = 19.5\ \text{s} = 1170\ \text{ticks}
$$

A third chip with 50 Pulse would make the sum 120, capped at 100, so the
cooldown is 15 s. That is the floor.

--8<-- "reference/generated/core-chip-effects.md"

## What four chips sum to

A **matched set** has two chips with the stat as their primary and two
with it as their secondary. Over four chips of about $\bar T$ points, it
gets

$$
\mathbb{E}[S] = 2\,w_p\,\bar T + 2\,w_s\,\bar T = 1.6\,\bar T
$$

**Worked example.** Four Legendary chips of 64 points each give
$1.6 \times 64 = 102.4$ points: the cap, about two times in three. Before
the slot weights, the same four chips gave a stat $\text{Binomial}(256, 1/6)$
points, with a mean of 42.7, and never reached the cap. A random set, with
no attention to primaries, still averages 42.7.

--8<-- "reference/generated/core-chip-totals.md"
