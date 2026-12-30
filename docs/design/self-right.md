# Getting back on the wheels

A vehicle that rolled over is stuck: nothing on it reaches the ground. The owner's rule (2026-12-30):
hold a key or a pad button for 2 s while it lies upside down or on its side and it flips upright,
without damage, at most once every 10 s. It works in every mission and activity.

![A pickup on its roof gets back on its wheels; laid on its side, it has to wait for the cooldown](../assets/img/self-right/self-right.gif)

!!! info "Differences from Plane"
    The specs have no rule for this. Mission 1's own rule stays: a vehicle that lies rolled over for
    4 s respawns at the last checkpoint. That count waits while the player holds the button, so the
    player who acts gets up where they lie.

## Rules

--8<-- "reference/generated/self-right.md"

The numbers are `data/self_right.ron`. The key and the pad button are the `SelfRight` action in
`data/settings.ron`, **T** and **B / Circle** by default, and players can rebind them
([Controls](../guides/controls.md)).

```mermaid
stateDiagram-v2
  [*] --> Upright
  Upright --> RolledOver: up axis 60° off or more, slower than 3 m/s
  RolledOver --> Upright: rolls back by itself
  RolledOver --> Holding: button down, cooldown over
  Holding --> RolledOver: let go
  Holding --> Upright: 2 s, and there is room
  Holding --> Holding: 2 s, but no room yet
  note right of Upright: after a flip, 10 s before the next hold counts
```

Rolled over means the up axis $u$ of the vehicle satisfies

$$
u_y \le 0.5 \quad\Longleftrightarrow\quad \text{lean} = \arccos u_y \ge 60^\circ
$$

Worked example: flat on its side $u_y = 0$, a 90° lean, so it counts. Parked across a 30° slope
$u_y = 0.87$, so it does not.

## How it stands up

```mermaid
flowchart LR
  B["held 2 s"] --> H["keep the heading"]
  H --> G["a ray down at each wheel:<br/>ground height and slope"]
  G --> R{"room here?<br/>no wall, no vehicle"}
  R -->|yes| P["every attached part to its rest pose,<br/>3 cm above the ground, at rest"]
  R -->|no| A["1.5 m aside, then 3 m,<br/>in eight directions"]
  A --> R
  A -->|none| W["wait at a full ring"]
  P --> C["10 s cooldown"]
```

- **No damage** because there is no fall: the parts start at rest, just above the ground, along its
  slope.
- **A tractor brings its trailer.** The whole rig stands up straight behind it, still coupled.
- **Loads that lie loose stay where they are.** Only the vehicle's own parts move.
- **A wreck stays down**, and so does a vehicle nobody drives.

## Who decides

The hold is a bit in the player's input (`InputFrame::buttons`, bit 16), and the fixed step does the
rest (`crates/game/src/self_right.rs`). So the server decides, every machine gets the same result, and
the hold and the cooldown are part of the state a predicting client rewinds. The bit was unused: the
replay and packet formats are the same, and old replays decode and play as before.

## On the HUD

While the vehicle lies rolled over the prompt says *Hold Flip upright* with the bound key, and its ring
fills with the hold. During the cooldown the ring drains and the prompt counts the seconds, until it is
over or something else needs the prompt.

## Try it

`test.self_right` plays both cases: on the roof, then on the side with the cooldown running.

```sh
cargo run -p fate-client-native -- --scene test.self_right
```
