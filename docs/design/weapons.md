# Light weapons: machine guns

FATE-49, Plane spec 07a §10. Machine guns mount on a vehicle's weapon mounts
(hood, bed, roof or rear; light, medium or heavy). They fire simulated
rounds, one ray segment per tick, that hit part hit boxes, never physics
bodies. The part hit takes the damage, and armour panels take it for the
parts behind them.

The code is `fate_game::weapons` (see [Combat](../architecture/combat.md)).
Every number is in two data files:

- `data/weapons/mg.ron`: the mounts, the archetypes, the stats every machine
  gun shares and the armour.
- `data/perks/weapons.ron`: the perks.

A weapon is a part (`data/parts/weapon_mg_light_*.ron`, kind `WeaponMount`)
with `stats: Weapon((archetype, perks, pitch_pivot_m, muzzle_m))`. It is fitted
at a weapon mount like any part, through the garage (FATE-98).

??? warning "Differences from Plane (spec 07a §10 and FATE-49)"
    - **A gun cools only while it is not firing.** Plane gives +1.2 heat a
      shot, capacity 100 and cooling at 25/s. If the gun cooled while
      firing, no machine gun could ever overheat: Rapid adds
      $15 \times 1.2 = 18$ heat/s against 25/s of cooling. Here it cools
      once it has gone `cool_delay_s` (0.3 s) without a round, and at once
      during the 2 s lock (Tiny's tuning decision, FATE-49). Every machine gun
      then overheats on its 84th round of one burst, and comes back from the
      lock with $25 \times 2 / 1.2 = 41$ rounds before the next. The delay
      keeps feathering the trigger from shedding the heat at once.
    - **What a round hits is decided by class.** Plane says armour panels
      absorb hits to the frame, engine and power cell. The frame's hit box
      is the whole hull, so it would always be met first. A round therefore
      hits the nearest armour or shielded part (engine, battery, core chip)
      that it meets inside the hull, else the frame; tyres, the bed and
      weapons only when met before the hull. A shielded part hit while an
      armour panel lies on the round's path through it gives the hit to the
      panel. A destroyed part (0 health, still attached) lets rounds through.
    - **The power cell is the battery until FATE-97.** The cell does not
      exist yet; `Battery` is shielded in its place.
    - **Construction machines have no mounts, from the garage's list.**
      `data/garage.ron` already names the construction machines (FATE-98),
      and the garage refuses weapons on them; a test checks that none has a
      weapon mount. There is no new vehicle class.
    - **Hit boxes come from the data.** A part may set `hitbox` (an oriented
      box); otherwise it is the box around its collision hulls, or around
      its primitives for a part hidden inside the frame (the engine has no
      collider while attached).
    - **Perk hooks.** Plane lists the perks; here the always-on ones change
      stats (adds, then multipliers), and Momentum Gunner, Scrap Feeder and
      Convoy-Born are hooks the systems check. Convoy-Born's allies are
      vehicles with the same `Team`.
    - **The models are generated.** Each archetype has its own model
      (GenCraft + TRELLIS.2, split by `tools/blender/split_weapon.py`). The
      client draws the whole weapon at its mount. Turning the yoke and gun
      with the aim, the tracers and the weapon HUD are the render worker's
      part of FATE-49.
    - **Plane is not updated.** Plane writes are paused; the PR description
      carries what would have gone there.

## Archetypes

An archetype fixes the base stats, mostly by fire rate. Every machine gun
deals the same 180 damage per second in a burst; they differ in how that
damage is cut by armour, falloff and heat.

--8<-- "reference/generated/weapons-archetypes.md"

## Firing

A mount fires one round every $\Delta t = 60 / \text{rpm}$ seconds while
the trigger is held and it is ready: rounds left in the magazine, not
reloading, not locked. With heat $H$, capacity $H_{\max}$, heat per shot
$h$ and cooling $c$ per second:

$$
H \leftarrow H + h \text{ per round}, \qquad
H \leftarrow \max(0,\; H - c\,\delta t) \text{ per tick when locked or } t_{\text{idle}} > t_{\text{delay}}
$$

with $\delta t$ the 1/60 s tick, $t_{\text{idle}}$ the time since the last
round and $t_{\text{delay}}$ = `cool_delay_s` (0.3 s). Every archetype fires
faster than one round per 0.3 s, so a held trigger never cools. The gun
locks for $T_{\text{lock}}$ when $H > H_{\max}$, so a burst from cold lasts
$\lfloor H_{\max}/h \rfloor + 1 = 84$ rounds.

**Worked example: feathering a Balanced.** Half a second on fires 5 rounds,
+6 heat. Half a second off cools only for the 0.2 s after the delay,
$0.2 \times 25 = 5$. So feathering gains about 1 heat a second and would take
over a minute and a half to lock, while a held trigger locks in 8.4 s.

--8<-- "reference/generated/weapons-heat-chart.md"

The magazine reloads in 2.5 s when empty. The turret turns towards the aim
at the mount's yaw speed and pitches within its limits at the same rate.

A round leaves the muzzle at $v_0 = 900$ m/s plus the vehicle's velocity,
inside a cone of half-angle

$$
\theta = \theta_{\max} + (\theta_{\min} - \theta_{\max})\,\frac{S}{100}
$$

for stability $S$. The cone's draw is deterministic: a hash of the tick and
the round count, so replays repeat it.

## Damage

A round that hits part $p$ at distance $x$ deals

$$
D = d \cdot f(x) \cdot \bigl(1 - m_p\bigr) \cdot \bigl(1 - r\bigr)
$$

with $d$ the round's damage, $m_p$ the part's armour mitigation (sheet
steel 0.20, composite 0.35, none 0), $r$ the target's Convoy-Born
resistance, and the falloff

$$
f(x) =
\begin{cases}
1 & x \le a \\
1 - (1 - f_{\min})\,\dfrac{x - a}{b - a} & a < x < b \\
f_{\min} & x \ge b
\end{cases}
\qquad a = 120\,k,\; b = 250\,k,\; k = 1 + \frac{R - 50}{100}
$$

for range $R$. Body panels are sheet steel unless their data says
otherwise.

**Worked example: a Heavy at 200 m into a door.** Range 50 gives $k = 1$,
so $f(200) = 1 - 0.5 \times \frac{80}{130} = 0.692$. The door is sheet steel:
$D = 30 \times 0.692 \times 0.8 = 16.6$. At 25 m the same round deals
$30 \times 0.8 = 24$, so the pickup's 300-health door takes
$\lceil 300 / 24 \rceil = 13$ rounds.

**Worked example: Overpressure Rounds on a Heavy.** Its mods are fire rate
×0.8 and damage ×1.3: $360 \times 0.8 = 288$ rpm at $30 \times 1.3 = 39$
damage. The burst DPS stays near the archetype's: $288/60 \times 39 = 187$.

**Worked example: wrecking a parked pickup** (`test.weapons.mg`). A Heavy
fires from 25 m at a pickup parked broadside. The near door takes 13 rounds
and comes off, then the far door 13, then the frame (4,000 health, no
armour) $\lceil 4000 / 30 \rceil = 134$: 160 hits. With the heat locks and
one reload that is about 33 s; the scenario wrecks it at tick 2,044, 33 s
after it opens fire.

--8<-- "reference/generated/weapons-falloff-chart.md"

## Perks

A weapon rolls at most one perk per column (Barrel, Feed, Origin) and two
Traits. Always-on mods add first, then multiply.

--8<-- "reference/generated/weapons-perks.md"

## Models

Each archetype has its own generated model under `assets/weapons/<id>/`,
with its prompt, preview and a manifest (`<id>.ron`). Each is split into its
moving parts, with the pivot at the real hinge:

| Node | Moves | Axis | Limits |
| --- | --- | --- | --- |
| `base` | fixed on the vehicle's mount, origin at the mount point | | |
| `yoke` | yaws about the post | up (+Y) | none |
| `gun` | pitches about its hinge on the post | right (+X) | −10° to +45° |

The hinge positions are in each manifest. The weapon part's `pitch_pivot_m`
and `muzzle_m` equal the `ANCHOR_pitch` and `ANCHOR_muzzle` positions, and a
test checks they agree.

![Rapid, Balanced and Heavy turning on their yoke and gun hinges](../assets/img/fate-49/mg_moving_parts.gif)

## Tests

- `cargo test -p fate-game --lib weapons`: archetype rates and damage over a
  minute of fire, Overpressure at exactly 288 rpm and 39, the 84-round burst
  and the 2 s lock, cooling only after the 0.3 s delay and at once in a lock, the 2.5 s reload, falloff,
  mitigation, the hit-class rules, the box test and the aim angles.
- `cargo test --release -p fate-game --test weapons_mg`: the Heavy wrecks a
  parked pickup; the door is hit first and the frame takes nothing while
  the door is on.
- `content::tests`: the weapon models have their moving parts, hulls,
  anchors and budget; construction machines have no weapon mounts.
- Golden replay `test_weapons_mg` (new).
- Perf: `cargo run --release -p fate-game --example projectile_bench`, 500
  rounds in flight, checked against `projectiles500_p99_ms` (0.3 ms) in CI.
