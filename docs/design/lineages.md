# Alien lineages

FATE-51, spec 07a §12. **The alien has abilities, never weapons**; weapons
belong to vehicle mounts (FATE-49). A lineage is chosen once, at the end of
Mission 1, and stored on the account (`MetaStore::select_lineage`). In
Phase 2 only **Conduit** (lightning) can be chosen. Forge and Drift resolve
as ids but are not selectable until Phase 5 (FATE-77).

??? warning "Differences from Plane (spec 07a §12 and FATE-51), and what is next"
    - **This is part 1: the rules and the data.** The pure rules are in
      `fate_game::abilities`: the lineage registry, cooldowns, Storm Host's
      targeting and chaining, the EMP's stalls, the dash impulse, cell costs
      and Limp mode. They are unit tested.
    - **Part 2** (after FATE-50's Hollow drones) wires them into the sim.
      It covers the cast inputs, damage through FATE-49's hit events, the
      EMP on the drivetrain and on drones, the dash on the body, the
      power-cell drain, the HUD ability bar and the VFX. It also adds the
      headless "Storm Host kills 4 Skitters" scenario.
    - **The ability state travels with the alien**, not the vehicle, so a
      vehicle swap keeps cooldowns, charges and the Super meter.
    - **Dash charges recharge one after another**, 12 s each.
    - **The two Trait slots are reserved** in the data (`traits: [None,
      None]`).

## Conduit

--8<-- "reference/generated/lineage-conduit.md"

### Storm Host (the Super)

While it lasts, every 0.5 s the nearest four enemies within 25 m each take
35 damage. Each strike chains once, to the nearest other enemy within 10 m
of it, for half the damage. **No enemy is hit twice in one strike.** Ties
break by id, so a replay strikes the same targets. With $n$ enemies grouped
within the chain radius, one strike deals

$$
D(n) = 35\,\min(n, 4) + 17.5\,\min\left(n - \min(n,4),\ \min(n,4)\right)
$$

**Worked example: four Skitters (60 HP) within 10 m of each other.** All
four are primary targets, so there is no one left to chain to. Each strike
deals 35 to each, and the second strike, 0.5 s (30 ticks) after the first,
leaves each at $60 - 70 < 0$. Storm Host kills the group at tick 30
(`storm_host_kills_four_grouped_skitters`).

The Super meter fills from damage dealt (1 point per hit point), from
objective time (4 a second) and from the Drift Charger perk (6 a second of
drifting), all scaled by Resonance. Casting it costs 2 kWh of cell energy.

### EMP burst (the Pulse)

Thrown 30 m, it bursts with a 12 m radius:

- vehicle engines inside make **no power for 2.5 s, which is exactly
  150 ticks**;
- drones inside are disabled for 3 s.

The cooldown is 30 s, cut by the Pulse stat, and a cast costs 0.5 kWh.

### Magnetic dash (the Surge)

A sideways impulse at the centre of mass, $J = m\,\Delta v$ with
$\Delta v = 9$ m/s. For an 1,800 kg pickup that is
$J = 1800 \times 9 = 16{,}200$ N·s. It has 2 charges, each recharging in 12 s
(cut by the Surge stat).

## The power cell

Abilities draw on the vehicle's power cell (FATE-97). They refuse when the
cell is in Limp mode, or when it holds less than the cast's energy.
