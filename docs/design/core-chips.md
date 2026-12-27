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
    - **Points spread evenly over the six stats**, one at a time. See
      [what four chips sum to](#what-four-chips-sum-to): with an even spread
      a stat almost never reaches the cap, so chips are generalists. Per-slot
      stat weights would be the lever to make the cap matter; that is a
      tuning decision for the owner.
    - **Exotic chips** roll Legendary's range, plus their table entry's
      fixed perk.

## Points

A chip of tier $r$ rolls a total $T$ uniformly in that tier's range, then
places each point on one of the six stats at random. A stat's points are
summed over the four slots, and the sum is capped at 100:

$$
S_k = \min\left(100,\ \sum_{\text{slots}} p_{k}\right)
$$

## Effects

| Stat | Effect |
| --- | --- |
| Resonance | Super charge rate $\times\,(1 + R/100)$ |
| Pulse | EMP cooldown $\times\,(1 - 0.5\,P/100)$ |
| Surge | Dash cooldown $\times\,(1 - 0.5\,S/100)$ |
| Integrity | Damage resistance $0.25\,\% \times I$, at most 25 % |
| Sync | Steering rate $+0.15\,\% \times \text{Sync}$; aim-assist cone $0.02° \times \text{Sync}$ |
| Overclock | Weapon heat dissipation and reload $+0.3\,\% \times O$ (FATE-49's weapons) |

**Worked example.** A Cortex chip with 30 Pulse and a Heart chip with 40
Pulse sum to $P = 70$. The EMP's 30 s cooldown becomes

$$
30 \times (1 - 0.5 \times 70/100) = 30 \times 0.65 = 19.5\ \text{s} = 1170\ \text{ticks}
$$

A third chip with 50 Pulse would make the sum 120, capped at 100, so the
cooldown is 15 s. That is the floor.

--8<-- "reference/generated/core-chip-effects.md"

## What four chips sum to

With $T$ points spread evenly, one stat of one chip is
$\text{Binomial}(T, 1/6)$. Over four chips of about $\bar T$ points each,
it is $\text{Binomial}(4\bar T, 1/6)$, with mean $4\bar T/6$:

--8<-- "reference/generated/core-chip-totals.md"
