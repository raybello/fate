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
[`fate.pak`](../specs/asset-pack.md) ships the full glb for the clients to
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

### Aim framing in every camera view (FATE-158)

The camera key (C) cycles through
`demo::CameraMode::ALL`: the **chase** view and the **orbit** view. Both
keep the FATE-143 placement: the reticle sits at screen centre and the
aim ray excludes the own vehicle, its parts, cargo, mounts and trailer.

| View | Character | Framing | Data |
| --- | --- | --- | --- |
| Chase | behind and above, smoothed | look-at `look_up_m` up and `look_ahead_m` ahead of the vehicle | `data/aim.ron`: `chase_*`, `look_up_m`, `look_ahead_m` |
| Orbit | the aim rig: drag turns the line of fire (yaw, and pitch from 80° down to 90° up), scroll zooms | the camera moves round the screen-centre reticle on a boom from a pivot over the vehicle | `data/orbit_camera.ron` |

#### The orbit aim rig

The player aims the orbit view directly, as in third-person shooters: the
drag sets the line of fire's yaw and its look pitch $\theta$, from
`min_pitch_deg` (−80°, the ground just in front of the bumper) to
`max_pitch_deg` (90°, straight up). The reticle never moves; the camera
does (`fate_render::rig_pose`, data in `fate_core::orbit_rig`). It hangs
on a boom of length $B(\theta)$ behind a pivot $P$ and looks along the
line of fire $\hat d = \cos\theta\,\hat f + \sin\theta\,\hat y$, where
$\hat f$ is the view's level heading:

$$
P = R + s\,\hat f + \big(t + u(\theta)\big)\,\hat y + w\,\hat r,
\qquad E = P - B(\theta)\,\hat d
$$

with $R$ the vehicle root, $t$ the vehicle's top above it (from its
collider boxes), $u(\theta)$ the pivot height above the top, $w$ =
`shoulder_m` to the right $\hat r$, and $s$ the pivot's slide along the
heading. $B$, $u$ and the slide share $k(\theta)$ come from the keys
through monotone cubic curves (Fritsch–Butland), so the camera never
snaps and never overshoots a key. Looking down, the pivot slides out over
the vehicle so the line of fire passes over it: past the pivot the ray
drops $\tan(-\theta)$ per metre, so it clears a vehicle that reaches $e$
along the heading by `body_clear_m` = $c$ when

$$
s \;\ge\; s_{\min} = e - \frac{u(\theta) - c}{\tan(-\theta)},
\qquad s = \operatorname{smax}\big(k(\theta)\,e,\ s_{\min}\big)
$$

($\operatorname{smax}$ is a smooth maximum over `slide_soft_m`, at least
the larger of the two). Before the pivot the ray is above $t + u > t$, so
the line of fire never meets the vehicle at any pitch or yaw: a tall
excavator raises the pivot with its top, a semi with its trailer slides it
further when the view looks back over the trailer. Looking up, the boom
swings under the pivot toward the ground behind the vehicle; it is cut
where it would come within $c$ of the vehicle's boxes, where it would
come within `ground_clear_m` of the ground under the eye
($B \le (P_y - g - \text{clear}) / \hat d_y$), and where the chase view's
wall sweep meets the world. A cut boom is shown at once and lets back out
at `CHASE_RELEASE_PER_S`.

Looking up, the camera also moves to a **low pose** behind the vehicle
(key `low`, 0 up to 12°, 1 from 35°), so the roof or rear stays in the
bottom quarter of the frame while the player aims at the sky, as
third-person vehicle cameras do. The line of fire lies in a vertical
plane; the rig cuts the vehicle's boxes with it (each box edge crossing
the plane gives a point $q_i$) and places the eye $E$ in that plane,
`eye_drop_m` under the vehicle's top and at least the ground clearance
up, as close behind the cut as it can be with its highest point
`frame_deg` = $\phi$ below the screen centre:

$$
\min_i \Big(\theta - \operatorname{atan2}\big((q_i - E)_y,\ (q_i - E)\cdot\hat f\big)\Big) = \phi
$$

(solved by bisection on the distance; where the vehicle is lower even
from 0.8 m behind, the eye comes down instead, and nearer only once it
is at the ground). On screen a point at angle $\alpha$ below the centre
sits at $y = -\tan\alpha / \tan 30°$, so $\phi$ = 14° puts the measured
top at $y = -0.43$; the drawn roof sits a few degrees under its collider
(a mounted gun's box is the highest point), inside the bottom quarter
($-1 \le y \le -0.5$). Because the line of fire can only meet the
vehicle in its own plane, every cut point being $\phi > 5°$ below it
means it clears the vehicle. From 72° $\phi$ rises to 50° at 90°, past
the 30° half field of view, so the vehicle slides out only near
straight up. Between the boom and the low pose the eye blends by `low`;
where a blended eye's line of fire would meet the vehicle, the eye is
lifted along the camera's up (the reticle stays the line of fire) by the
least amount that clears it.

Worked example, the pickup at 60°: $\phi$ = 14°, the eye 0.15 m under
the top. The cut's highest point (the gun mount's box) ends up 14° below
the reticle, $y = -0.43$, and the drawn bed and mount fill the bottom
fifth of the frame (the 60° still below).

Worked example, the pickup (reach $e$ = 2.4 m forward) at
$\theta = -25°$: the curves give $u$ = 1.4 m and $k$ = 0.4, so $k e$ =
0.96 m and $s_{\min} = 2.4 - (1.4 - 0.35)/\tan 25° = 0.15$ m. The two are
0.81 m apart, inside the 1.5 m softness, so
$s = 0.96 + (0.69/1.5)^2 \times 1.5/4 = 1.04$ m: the pivot sits 1.04 m
ahead of the root, 1.4 m above the roof, and the line of fire passes
0.87 m over the front edge. At −80° the slide reaches 2.6 m, just past the
bumper, and the ground 3 m beyond it is under the reticle.

--8<-- "reference/generated/orbit_rig.md"

#### The own vehicle never hides the target

Where the own vehicle would still cover the reticle or the locked target
on screen (a long trailer below the reticle, the cab beside a drone right
at the bumper), the client fades it: `Demo::update_see_through` casts five
rays through each circle (`see_through` in the data) against the own
vehicle's boxes and eases the circle in while any meets the vehicle before
the aimed point. The vehicle's draws carry a see-through mark
(`Frame::see_through`) and draw last in their own pipeline (`fs_cut` in
`lit.wgsl`), which drops pixels in a 4×4 ordered (Bayer) screen-door
pattern: a share $\sigma\,(1 - \operatorname{smoothstep}(0.55, 1, d/r))$
of them at distance $d$ from a circle's centre of radius $r$, $\sigma$ =
`strength`. No blending and no sorting, depth stays exact where pixels
remain, and the other draws keep their pipeline (and early depth), so it
costs nothing on the web when nothing is faded. Shadows stay whole.

```mermaid
flowchart LR
    drag["drag: yaw, look pitch"] --> rig["rig_pose: curves, slide, clamps"]
    body["own vehicle boxes<br/>(parts, trailer, machine)"] --> rig
    ground["ground ray, wall sweep"] --> rig
    rig --> cam["camera: eye on the boom,<br/>reticle = screen centre"]
    cam --> fade["see-through circles<br/>reticle, locked target"]
    body --> fade
    fade --> draw["own vehicle drawn last,<br/>4×4 screen-door in fs_cut"]
```

!!! warning "Differences from Plane (FATE-158, owner's orbit note of 2026-12-30)"
    The orbit view's first FATE-158 framing (look-at past the vehicle,
    pitch kept to 3° .. 34° of eye elevation) is replaced by the aim rig:
    the player sets the line of fire, 80° down to 90° up, and the camera
    moves. Its numbers left `data/aim.ron` for `data/orbit_camera.ron`.
    Scenes and captures that place the orbit camera themselves keep the
    plain orbit (`Demo::orbit_framed` is set only by the camera key), so
    no visual reference moves.

`crates/client-web/tests/camera_aim.rs` checks the chase view as before
and the orbit rig for every Source pack vehicle (the fleet, the pickup,
the semi with its trailer, the bus chassis, the locomotive, the cab truck
with its box body) and the excavator: from 8 yaws, every 5° from −80° to
90° and three zooms, the line of fire is at the look pitch and meets
none of the own vehicle's boxes (nor its hit boxes), the eye stays above
the ground clearance and outside the vehicle, from 35° to 70° part of
the vehicle sits under the reticle in the bottom of the frame
($-0.95 \le y \le -0.4$, $|x| \le 0.35$), and facing the vehicle's
heading some pitch puts the reticle on a drone 3 m in front of the bumper
at ground level with nothing of the vehicle in between. The FATE-143
self-occlusion ray still hits an enemy through the pickup from every
view's eye. `fate-client-native --orbit-pitch-capture <dir>` renders the
evidence below.

| Before: the first framing, looking as far down as it went | After: looking 60° down, the ground past the bumper under the reticle |
| --- | --- |
| ![Orbit view before: the horizon framing, no way to look down](../assets/img/fate-158/native-orbit-after.png) | ![Orbit rig at −60°: over the cab, the reticle on the ground ahead](../assets/img/fate-158/orbit-look-down-60.jpg) |

| Look level | Look 60° up |
| --- | --- |
| ![Orbit rig level: the reticle on the horizon over the roof](../assets/img/fate-158/orbit-look-level.jpg) | ![Orbit rig 60° up: the bed and gun mount in the bottom of the frame](../assets/img/fate-158/orbit-look-up-60.jpg) |

Pitch swept from the lowest (−80°) to 90° and back, behind the pickup,
the semi with its trailer, the city bus and the excavator:

| Pickup | Semi and trailer |
| --- | --- |
| ![Pickup pitch sweep](../assets/img/fate-158/orbit-sweep-pickup.gif) | ![Semi and trailer pitch sweep](../assets/img/fate-158/orbit-sweep-semi-trailer.gif) |
| **City bus** | **Excavator** |
| ![City bus pitch sweep](../assets/img/fate-158/orbit-sweep-city-bus.gif) | ![Excavator pitch sweep](../assets/img/fate-158/orbit-sweep-excavator.gif) |

Locking and firing at a Hollow drone held 3 m in front of the pickup's
bumper at ground level (locked 138 of 150 frames; the first are the pitch
coming down onto it):

![Close-range lock and fire in the orbit rig](../assets/img/fate-158/orbit-close-lock.gif)

The see-through fade, looking back over the semi's trailer at −15° (its
end under the reticle's circle): the first frame, opaque, and once eased
in, with the circle zoomed 2×:

| Before | After |
| --- | --- |
| ![Trailer end opaque under the reticle](../assets/img/fate-158/orbit-fade-semi-before.jpg) | ![Trailer end dithered round the reticle](../assets/img/fate-158/orbit-fade-semi-after.jpg) |
| ![Zoomed: opaque](../assets/img/fate-158/orbit-fade-semi-zoom-before.png) | ![Zoomed: the 4×4 screen door showing the ground through the trailer](../assets/img/fate-158/orbit-fade-semi-zoom-after.png) |

The first FATE-158 framing's stills:

| Mode | Before | After |
| --- | --- | --- |
| Chase (unchanged) | ![Chase view before](../assets/img/fate-158/native-chase-before.png) | ![Chase view after](../assets/img/fate-158/native-chase-after.png) |
| Orbit | ![Orbit view before: the reticle on the pickup](../assets/img/fate-158/native-orbit-before.png) | ![Orbit view after: the reticle above the roof](../assets/img/fate-158/native-orbit-after.png) |

| Chase lock | Orbit lock |
| --- | --- |
| ![Chase view locking a Hollow drone](../assets/img/fate-158/native-chase-lock.gif) | ![Orbit view locking a Hollow drone](../assets/img/fate-158/native-orbit-lock.gif) |

## Hand-offs

- **Render (FATE-49 render worker):** turn the `yoke` and `gun` nodes from
  `Armaments` (`Mount::yaw`, `Mount::pitch`); draw tracers for
  `Projectile::tracer`; the weapon HUD (active mount label, rounds, heat,
  reload, lock); the `MuzzleFlash` and `Tracer` VFX kinds.
- **Audio:** `AudioEventKind::Gunshot` plays the light impact one-shot as a
  placeholder until a gun sample lands.
