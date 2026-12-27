# Mobile crane

FATE-125, an owner request after the FATE-37 playtest: a K-51 mobile crane
with a scrapyard magnet on its hook replaces the forklift in Mission 1. It is
a utility vehicle with no weapons and no inventory. The boom raises, lowers
and slews. The hook hangs on a rope and swings as a pendulum with the boom,
the slew and the truck's own motion. The magnet picks up an item under it
and drops it again. The systems are in `crates/game/src/crane.rs`, and the
tuning is in `data/crane.ron`.

![The crane loading the crate in Mission 1](../assets/missions/first-host-crane.gif){ width="480" }

*From the Mission 1 autoplay (`fate-client-native --mission-capture`): the
alien climbs into the crane, magnets the crate, raises the boom, slews over
the pickup's bed, lets the swing settle, swings the crate out over the bed and
drops it, then raises the boom clear. One frame every 0.2 s of play.*

??? warning "Differences from Plane (spec 06b §17 and FATE-125)"
    - **The crane replaces the forklift in Mission 1** (owner request). 06b
      §17 has the player possess a forklift to lift a crate onto the bed. The
      forklift machine stays in the game (`test.possess.forklift`), but
      Mission 1 no longer spawns it.
    - **The crane is a vehicle, not a machine.** Possessing it makes it the
      home, like any vehicle, so there is no time limit or cooldown. The
      mission's truck checks skip it: `mission::player_vehicle` is still the
      truck while the alien drives the crane.
    - **Climbing into the crane is not the Possession ability.** It uses its
      own possessable, `possess.crane`, with `effects: false`: holding F on it,
      or jumping back out of it, plays no siphon, spark or gate effects and no
      camera transition (owner playtest).
    - **The rope is rigid and has a fixed length.** It is a ball joint at the
      boom tip, 1.2 m above the hook. There is no winch: the magnet goes up and
      down only with the boom.
    - **The boom is driven by PD torques, not joint motors.** The engine's
      motors are force-based and too weak to hold a 450 kg boom out at 8 m
      against gravity. The joint motors are switched off.
    - **Slew and luff ramp up and down** at an acceleration from the data,
      like hydraulics. A dead stop at full speed flung the load about 2 m.
    - **The swing is damped** by a drag force on the hook, standing in for
      rope and air losses. Without it the swing never settled.
    - **The magnet attaches with a fixed joint.** A press snaps the item onto
      the magnet face. Items are picked by a crude size check (a box of
      water-dense material within `magnet_max_kg`), not by their real mass.
    - **Cargo in a bed is always pickable** (owner playtest). The magnet lifts
      a crate back out of the pickup's bed, welded or loose: the crate leaves
      the bed's manifest and is a loose body again.
    - **Lowering a crate until it rests in the bed loads it,** even while it
      is still on the magnet: the mission's Load check sees it resting there.

## Rig

The crane is assembled from part data like every vehicle
(`data/vehicles/crane_k51.ron`, `data/parts/crane_k51_*.ron`). Three parts
make the rig:

```mermaid
flowchart LR
  F["frame<br/><small>6,200 kg, 4 wheels</small>"] -- "slew hinge<br/>(vertical)" --> T["turntable<br/><small>1,800 kg</small>"]
  T -- "luff hinge<br/>(limited)" --> B["boom<br/><small>450 kg, 8.3 m</small>"]
  B -- "ball joint<br/>(rope, 1.2 m)" --> H["hook and magnet<br/><small>250 kg</small>"]
  H -. "fixed joint<br/>(magnet on)" .-> I["item"]
```

`crane::rigs` finds every vehicle with the turntable, boom and hook parts
attached. The mesh comes from `tools/blender/split_crane.py`, which splits
the source model into those parts and the wheels, stands the stowed hook
upright, hangs the magnet's ring in the hook's bowl, and centres both under
the rope.

## Controls

| Key | Pad | Action |
| --- | --- | --- |
| 1 | — | Raise the boom (verb A) |
| 2 | — | Lower the boom (verb B) |
| 3 | — | Slew left (verb C) |
| 4 | — | Slew right (verb D) |
| E (press) | X | Magnet: pick up the item under the magnet |
| E (hold) | X | Drop what the magnet holds |
| W / S, A / D | triggers, stick | Drive the crane |

A yellow marker sits on the item E would pick up, and the HUD prompt reads
"Press E Magnet" over an item or "Hold E Drop" with a load on. The client
draws the rope from the boom tip to the hook every frame.

## Boom control

Each input moves a target angle, and a PD torque makes the boom follow it.
The target's speed $\omega^*$ ramps towards the input's speed at the
acceleration limit $a$, so the boom starts and stops smoothly:

$$
\omega^*_{t+\Delta t} = \omega^*_t + \operatorname{clamp}\!\left(u\,\omega_\text{max} - \omega^*_t,\; -a\,\Delta t,\; a\,\Delta t\right),
\qquad
\theta^*_{t+\Delta t} = \theta^*_t + \omega^*_{t+\Delta t}\,\Delta t
$$

where $u \in \{-1, 0, 1\}$ is the input. The luff target stays within its
limits. The torque on the turntable (slew, about the frame's up axis) or on
the boom (luff, about the turntable's cross axis) is

$$
\tau = \operatorname{clamp}\!\left(k_p\,(\theta^* - \theta) - k_d\,\omega_\text{rel},\; -\tau_\text{max},\; \tau_\text{max}\right)
$$

and the opposite torque goes on the body below it, so the rig does not push
itself round. The boom's reach from the slew axis at luff $\lambda$ is

$$
r(\lambda) = a_0 + L\cos(p_0 + \lambda)
$$

with the boom pivot $a_0 = 1.0$ m out from the axis, the boom $L = 8.31$ m
long and its stowed pitch $p_0 = 0.19$ rad. Over the luff range that is
9.0 m (lowest) to 4.8 m (highest).

## Pendulum

The hook and magnet swing about the boom tip as a physical pendulum. Its
period sets an effective length $L_\text{eff}$, which is the rope plus the
depth of the hook and magnet's centre of mass:

$$
T = 2\pi\sqrt{\frac{L_\text{eff}}{g}}
$$

`test.crane` measures $T = 3.8$ s, so $L_\text{eff} = gT^2/4\pi^2 \approx
3.6$ m. The drag on the swing is a force against the hook's horizontal speed
relative to the boom tip,

$$
\mathbf F = -c\,\mathbf v_\text{rel,h}
$$

with the opposite force on the boom tip. With $c = 150$ N·s/m on the 250 kg
hook alone, the swing's amplitude decays by $1/e$ in about $2m/c \approx 3$ s.
An item on the magnet adds its mass and makes the decay slower.

## Magnet

`crane::magnet_target` picks the best item under the magnet face. It must
be a loose dynamic body or cargo in a bed (not a vehicle part), its top within
`magnet_radius_m` of the face sideways and up to `magnet_reach_m` below it,
and pass the size check. The nearest wins. Pressing E snaps it onto the face
with a fixed joint. Holding E for `drop_hold_s` removes the joint, and the
item falls. Cargo in a bed comes out of the bed's manifest first
(`cargo::take_item`).

## Tuning

Generated from `data/crane.ron`:

--8<-- "reference/generated/crane.md"

## Mission 1

The crane parks at `crane_bay` facing up the settlement road with the crate
under its hook. The player parks the truck in `loading_bay`, which puts the
bed 8.5 m to the crane's left, inside its reach. They possess the crane
(objective `Possess("crane")`, a spawn tag), swing the crate into the bed
(`Load("crate")`), then raise the boom, jump back to the truck and deliver
the crate. If the crate is lifted back out of the bed, the mission tracks
it again and loads it once it rests in the bed. The autopilot
(`test.m1.autoplay`) does the same in closed loop: it aims against the boom's
smooth target angles, waits for the swing to settle before it drops, and
parks again if it stopped in the bay crooked.

## Tests

- `cargo test --release -p fate-game --test crane`:
    - `the_crane_swings_lifts_carries_and_drops`: the crane stays upright, the
      hook swings with a period between 1.5 and 5 s, the boom luffs and slews,
      the magnet picks up a crate, carries it 35 m while the crane drives, and
      drops it;
    - `the_magnet_lifts_cargo_back_out_of_a_bed`: a crate welded into a
      pickup's bed is a magnet target, E lifts it out of the manifest, and the
      boom raises it clear.
- `cargo test --release -p fate-game --test m1_autoplay`: Mission 1 with the
  crane, start to finish and resumed from the site checkpoint.
