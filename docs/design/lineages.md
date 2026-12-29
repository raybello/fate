# Alien lineages

FATE-51, spec 07a §12. **The alien has abilities, never weapons**; weapons
belong to vehicle mounts (FATE-49). A lineage is chosen once, at the end of
Mission 1, and stored on the account (`MetaStore::select_lineage`). In
Phase 2 only **Conduit** (lightning) can be chosen. Forge and Drift resolve
as ids but are not selectable until Phase 5 (FATE-77).

??? warning "Differences from Plane (spec 07a §12 and FATE-51), and what is next"
    - **Parts 1 and 2 are in.** The pure rules are in `fate_game::abilities`
      and the sim systems in `fate_game::ability_systems` (see
      [In play](#in-play)): the cast inputs, Storm Host's strikes on the
      Hollow, the EMP on engines and drones, the dash on the body, the
      power-cell drain and Limp, the HUD ability bar and the VFX.
    - **Storm Host and the EMP act on the Hollow drones only** (and the EMP
      also stalls engines). Hitting other players' vehicles waits for PvP
      (FATE-59).
    - **The meter fills with damage dealt.** The objective and drifting
      sources (`meter_per_objective_s`, `meter_per_drift_s`) wait for the
      systems that report them; the data has them.
    - **The alien takes the account's lineage and chips** (FATE-53). In
      store mode the clients load the account's lineage and its four slots'
      summed chip stats into the player's alien at attach and after every
      store refresh, so a chip slotted in the garage applies at once
      (`inventory_store::refresh_world`; test
      `the_accounts_lineage_and_chips_reach_the_alien_in_play`). A new
      account is Conduit with no chips, and so are headless scenes and the
      golden replays. In play the totals set the Super rate (Resonance),
      the Pulse and Surge cooldowns, the damage the driven vehicle takes
      from hits (Integrity), its steering rate (Sync) and its weapons' heat
      dissipation and reload (Overclock); see the
      [core chips table](core-chips.md#effects). Sync's aim-assist cone is a
      hook only (`ability_systems::sync_aim_cone_rad`) until FATE-143 builds
      aim assist.
    - **The power cell is the drivetrain's charge** until FATE-97's charge
      system: `ability_systems::cell_of` and `set_charge` are the seam.
    - **The VFX reuse library effects**: the EMP is a shockwave and an
      energy burst, the dash an energy vortex, each strike an energy burst
      with an impact frame. A lightning bolt between strikes is a render
      follow-up; the crimson-slash-hit effect (FATE-130) does not fit a
      lightning lineage, so no ability asks for it.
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

## In play

`fate_game::ability_systems` (FATE-51 part 2) runs the rules each tick.

```mermaid
flowchart LR
  I["input: Pulse, Surge, Super (press)"] --> C[cast_abilities]
  A["Aliens: lineage, chips, AbilityState (per player)"] --> C
  Cell["vehicle cell (drivetrain charge)"] --> C
  C -->|EMP| S["EngineStall on vehicles, DroneHit disable on drones"]
  C -->|dash| V["+Δv on every attached body"]
  C -->|Storm Host strikes| H["HollowHits: damage, credited to the vehicle"]
  W["HitEvent, TargetHit by the vehicle"] --> M[charge_meters] --> A
  C --> F["VfxEvent: EmpBurst, Dash, StormStrike, StormHostAura"]
  A --> HUD["HUD bar: hud_charges"]
```

- **The alien, not the vehicle,** holds the state: `Aliens` maps each player
  (their `DriverInput` number) to a lineage, the summed chip stats and the
  `AbilityState`. A vehicle swap or a possession keeps cooldowns, charges and
  the meter.
- **A cast fires on the press** of `BUTTON_PULSE`, `BUTTON_SURGE` or
  `BUTTON_SUPER` (bits 13 to 15 of the input frame), not while held. A refused
  cast (cooldown, no charge, meter not full, Limp, no energy) is logged and
  does nothing.
- **Energy** comes out of the driven vehicle's cell when the cast succeeds.
  At 0 kWh the cell is in Limp mode and every ability is refused.
- **EMP burst:** `throw_m` (30 m) ahead of the vehicle; other vehicles within
  `radius_m` (12 m) get `EngineStall` for `engine_stall_s` (no throttle), and
  drones are disabled for `drone_disable_s` (they neither move nor attack).
- **Magnetic dash:** every attached body of the vehicle gains `delta_v_mps`
  (9 m/s) sideways toward the steering, or straight ahead with the wheel
  centred. Two charges, which recharge one after another.
- **Storm Host:** strikes every `interval_s` for `duration_s`; each strike is
  `storm_host_strike` on the drones near the vehicle, and the damage goes
  through `ai::HollowHits` credited to the vehicle, so the kills count in the
  solo claim.
- **The HUD bar** (`hud_charges`): Pulse fills as its cooldown runs down,
  Surge shows the charges ready plus the next one's progress, and the Super
  shows the meter. An ability the cell cannot pay for shows empty.

### Worked example

Four Skitters (60 HP) stand within 25 m. Storm Host's first strike hits all
four for 35; there is no fifth enemy to chain to. Half a second later
(`interval_s` 0.5) the second strike deals 35 more: $35 + 35 = 70 \ge 60$,
so all four fall about 0.5 s after the cast. That is
`test.abilities.storm_host`, which also checks that the cast cost
`energy_kwh` (2 kWh) and that a second press during the Super is refused.

| Test | What it checks |
| --- | --- |
| `test.abilities.storm_host` (golden) | 4 grouped Skitters dead within 31 ticks of the cast, by strikes alone; 2 kWh spent; a second press refused (active); the kills in the ledger |
| `test.abilities.emp` | A parked pickup at the burst point stalled for exactly 150 ticks, all 3 Skitters disabled, 0.5 kWh spent, a second press refused (cooldown) |
| `test.abilities.dash` | Two dashes, each moving the pickup sideways by most of 9 m/s; the third refused (no charge) |
| `test.abilities.limp` | An empty cell refuses the EMP and the dash (Limp) |

