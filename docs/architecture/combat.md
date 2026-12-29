# Combat

How weapons fire, how rounds fly and what they hit (FATE-49). The design and
the numbers are in [Light weapons](../design/weapons.md); this page is the
code.

## Where it lives

| Piece | Where |
| --- | --- |
| Data types, `resolve`, `Mount::step`, the systems | `fate_game::weapons` |
| Weapon part stats, `ArmourKind`, `Obb` | `fate_sim::vehicle::part` (`PartStats::Weapon`) |
| Damage from hits | `fate_game::damage::apply_damage` (reads `HitEvent`) |
| Scenario | `fate_game::scenarios::TestWeaponsMg` (`test.weapons.mg`) |
| Bench | `crates/game/examples/projectile_bench.rs` |
| Models | `assets/weapons/<id>/`, made by `tools/blender/split_weapon.py` |

## The fixed step

`weapons::install` adds one chain in `FixedUpdate`, in the `WeaponsStep` set
after `PhysicsStep`. Damage runs later, in `FixedPostUpdate`, so a hit
lands in the tick it is made.

```mermaid
flowchart LR
    In[InputFrame: BUTTON_FIRE, aim_yaw, aim_pitch] --> R[read_weapon_input]
    R --> WC[WeaponControl]
    A[arm_vehicles] --> Arm[Armaments, Hitboxes]
    WC --> F[fire_weapons]
    Arm --> F
    F --> P[Projectiles]
    F --> V1[VfxEvent MuzzleFlash, AudioEvent Gunshot]
    P --> Fly[fly_projectiles]
    Fly --> H[HitEvent]
    Fly --> V2[VfxEvent Sparks / ImpactDust]
    H --> D[damage::apply_damage]
    D --> W[VehicleWrecked]
    W --> K[kill_credit: Scrap Feeder]
```

1. **`read_weapon_input`** turns the driver's frame into a `WeaponControl`:
   fire held, next weapon (an edge), and the world aim direction from
   `aim_yaw` and `aim_pitch` (i16, a full turn per 65,536). The clients aim
   where the camera looks.
2. **`arm_vehicles`** finds, for each vehicle, the part at each weapon mount
   whose data has weapon stats, resolves its profile once
   (`resolve(archetype, perks)`), and caches each part's hit box and hit
   class (`VehicleBoxes`) with a bounding radius.
3. **`fire_weapons`** turns each turret towards the aim within the mount's
   limits, steps the active mount (`Mount::step`: heat, lock, reload,
   cooldown) and spawns its rounds at the muzzle. The spread cone's draw
   is a hash of the tick and the round count: no shared random stream, so
   the order of vehicles cannot change it.
4. **`fly_projectiles`** moves each round one segment, $v\,\Delta t$ with
   gravity, and tests it:
    - once a tick, each vehicle's live, intact parts with their world boxes;
    - per round, a segment against each vehicle's bounding sphere, then
      against the boxes of the vehicles it passes (`segment_obb_span`);
    - `pick_hit` chooses the part by class (armour, shielded, other, frame;
      see the design page);
    - one ray against the terrain, up to the part, so a round cannot hit
      through a hill.
5. **`kill_credit`** gives Scrap Feeder's refill when a vehicle its owner
   hit in the last 300 ticks is wrecked.

**Targets that are not vehicles** (FATE-50: the Hollow drones) carry a
`Hitbox { pos, rot, obb }` component, kept current by their owner. Once a
tick, `fly_projectiles` collects them in entity order; a round that meets
one before any vehicle part (and before terrain) writes a
`TargetHit { shooter, target, damage, pos, tick }` with the falloff applied
and no armour, and the owner applies it (`ai::take_target_hits`). With no
`Hitbox` entities the step is unchanged, so `test_weapons_mg` keeps its
hashes. `read_weapon_input` and `fire_weapons` are public so a scenario can
order an aim script between them (`test.hollow.gunfight`).

`HitEvent { shooter, target_vehicle, part, damage, pos, tick }` is the
interface FATE-59 will send over the net. Damage reads it beside the impact
damage, so health, part loss and wrecks work as for crashes.

## Determinism

The step uses only `libm` (`atan2f`, `sinf`, `cosf`, `tanf`) and exact float
operations, and iterates `BTreeMap`s and the `Vehicles` list in order. The
golden replay `test_weapons_mg` covers it on both CI platforms. Its hash is
the physics state, so it moves when a door comes off at a different tick.

## Cost

Spec 07a §10: 500 rounds in flight within 0.3 ms a tick. The bench keeps 500
rounds in flight over 20 parked pickups and times `fly_projectiles` alone:
about 0.12 ms on an M-series Mac. CI runs it in the `perf` job and checks the
median p99 of five runs, scaled to the reference runner, against
`[sim] projectiles500_p99_ms` in `perf-budgets.toml`. The per-tick part
cache and the bounding spheres keep the per-round work to a few box tests.

## Models and drawing

A weapon part's mesh is a node of its own glb
(`assets/weapons/mg_heavy/mg_heavy.glb#base`), not of the vehicle's model.
The assembly places it with its attach point on the mount's anchor and reads
its hulls and mesh in the node's frame of that glb
(`AssembledPart::visual_frame`). The web client draws every mesh node of
that glb at the part.

The clients tell such a part by its visual frame: a node of the vehicle's
own model is drawn against the part's pose (`visual_frame == pose_vs`), a
weapon against the node's frame in its glb. FATE-107's wheel alignment
turns an aligned wheel's pose after the part is placed, so the assembly
turns its visual frame with it. Before that fix (FATE-37, from PR 90 on) an
aligned wheel looked like a part with its own glb. Each of the four wheels
then drew the whole pickup model at its pose, and Mission 1 opened on five
pickups in a pile. `tests/visual_frames.rs` checks the rule for every
vehicle and the loaded cargo pickup, and `tests/m1_spawn.rs` checks Mission 1 after spawn, after five
reloads and from an older save.

| Reported (hosted, main 12b29a3) | Native before the fix (tick 1400) | Native after |
| --- | --- | --- |
| ![Five pickups in a pile](../assets/img/fate-37-stacked/hosted-report.jpg) | ![The same pile natively](../assets/img/fate-37-stacked/before.jpg) | ![One pickup](../assets/img/fate-37-stacked/after.jpg) |

The same wheels drew the second truck on the loaded cargo pickup
(`test.cargo.brake`, tick 300); `tests/visual_frames.rs` checks that scene
too:

| `test.cargo.brake`, before | After |
| --- | --- |
| ![A second truck on the first](../assets/img/fate-37-stacked/cargo-before.jpg) | ![One truck with its crates](../assets/img/fate-37-stacked/cargo-after.jpg) | `content::WEAPON_MODELS` embeds the geometry-only copy
for the sim (`build.rs` strips it like the vehicles'), and
`scripts/copy-streamed-assets.sh` ships the full glb for the clients to
stream.

## Aiming, convergence and Sync cone (FATE-143)

- **Client aim ray (`fate_game::aim::cast_aim_ray`)**: runs at render rate from the chase camera
  eye along the reticle direction, excluding the player's own vehicle, its parts, mounted weapons,
  cargo, any coupled trailer (`Couplings`), and the possessed machine.
- **Deterministic input encoding (ADR 0011)**: `InputFrame::aim_range` (`u16`, 0.05 m steps)
  encodes the aim point relative to the vehicle's fixed `reference_eye_local` (`data/aim.ron`).
  `aim_range == 0` preserves direction-only behaviour for legacy replays and goldens.
- **Sim convergence (`fate_game::aim::solve_firing_solution`)**: each mount computes its own
  `Hitscan`, `Ray`, or `Ballistic` launch direction from its muzzle to the decoded aim point.
  When the alien has Sync chips, `ability_systems::sync_aim_cone_rad` ($0.02^\circ$/Sync) snaps
  the aim point deterministically to the nearest point on a visible enemy within the cone.
- **Turret follow**: mounts slew at `MountLimits::yaw_deg_s` within pitch limits and expose
  `aligned`, `blocked`, `shortfall_m`, `barrel_dir`, and `muzzle_world` for the HUD's secondary
  barrel marker. Rounds always spawn along the barrel's actual direction.

## Hand-offs

- **Render (FATE-49 render worker):** turn the `yoke` and `gun` nodes from
  `Armaments` (`Mount::yaw`, `Mount::pitch`); draw tracers for
  `Projectile::tracer`; the weapon HUD (active mount label, rounds, heat,
  reload, lock); the `MuzzleFlash` and `Tracer` VFX kinds.
- **Audio:** `AudioEventKind::Gunshot` plays the light impact one-shot as a
  placeholder until a gun sample lands.
