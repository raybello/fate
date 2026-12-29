# Interpolation

Other players' vehicles are drawn from snapshots a little in the past, so
there are always two to draw between, and they look alive through local
suspension and part wobble (FATE-58, spec 07b §5). `fate_net::interp` does it
for the renderer. It is display only: nothing in it feeds back into simulated
state. Your own vehicle is predicted instead ([prediction](prediction.md)).

![Nine remote vehicles over the CI link](../assets/net/interp.gif)

*Nine remote vehicles, drawn from snapshots that crossed `sim_link` at
100 ms ± 20 ms with 2 % loss (`cargo run --release -p fate-net --example
interp_capture`). Left: the server's path (grey trail) and the drawn vehicle.
Right: one vehicle's body lean on its suspension, from the side and from
behind, five times exaggerated.*

```mermaid
flowchart LR
  part["snapshot part<br/>ClientConn::fresh"] -->|"records it carried, at its tick"| buf["InterpBuffer per vehicle"]
  view["complete view"] -->|"arrival time; who left"| clock["InterpClock<br/>delay 2 to 4 intervals"]
  clock -->|"drawn tick"| eval["Hermite + slerp<br/>or extrapolate, then hold"]
  buf --> eval
  eval --> wob["Wobble: lean on a spring<br/>LoosePart: pendulums"]
  wob --> pose["RemotePose to render"]
```

## The drawn time

$$
t_\text{draw} = \frac{t_\text{now} - b}{16.7\text{ ms}} - d \cdot 2, \qquad
d = \operatorname{clamp}\!\left(\frac{p_{95}(\ell)}{33.3\text{ ms}} + 1,\ 2,\ 4\right)
$$

The variables:

- $b$ is the earliest arrival in the last 2 s, measured against each snapshot's own tick time.
- $\ell$ is each snapshot's lateness against that earliest arrival.
- $d$ is the delay in snapshot intervals (2 ticks each). It starts at 2.5, about 83 ms, and moves towards its target at 0.5 intervals a second, so the drawn time never jumps.

For example, with one snapshot in five arriving 60 ms late, $p_{95} = 60$ ms.
The delay settles at $60/33.3 + 1 = 2.8$ intervals (93 ms). On a clean link
it stays at the floor of 2.

## Between snapshots

Position follows a cubic Hermite curve through the two snapshots around
$t_\text{draw}$, with their velocities as tangents. With $u$ the fraction of
the way from $a$ to $b$, and $h$ their spacing in seconds:

$$
p(u) = (2u^3 - 3u^2 + 1)\,p_a + (u^3 - 2u^2 + u)\,h\,v_a + (-2u^3 + 3u^2)\,p_b + (u^3 - u^2)\,h\,v_b
$$

The curve is exact for constant acceleration (a unit test checks
$x = t^2$). Rotation is a slerp. The wheels' steer and compression are
lerped, and their spin goes the short way round.

- **Past the newest snapshot**, the vehicle carries on with its velocity and
  the acceleration from the last two velocities, for up to 150 ms. Then it
  holds.
- **Tier-3 records** (beyond 600 m) carry position only, on one snapshot in
  three (10 Hz). They are lerped, and extrapolated with the velocity
  estimated from the last two.
- **Only records a part actually carried count as samples.** A view also
  holds records copied from its baseline. When that baseline is older than a
  snapshot that did carry the record, the copy is older than the view's
  tick. Sampling it would draw the vehicle late. The headless test caught
  this as a tier-3 vehicle drawn 2 m behind.
- **A sample older than the drawn time is dropped.** Slotting it in would
  bend a path already drawn.

## Wobble

The body leans on its suspension. Pitch and roll are each a damped spring
towards a lean set by the chassis acceleration $a$ in vehicle axes:

$$
\ddot\theta = \omega^2(\theta^* - \theta) - 2\zeta\omega\dot\theta, \qquad
\theta^*_\text{pitch} = -k\,a_z, \quad \theta^*_\text{roll} = k\,a_x
$$

The end the vehicle accelerates towards rises: the nose dives under braking,
and the body leans out of a turn. With $\omega = 2\pi \cdot 1.6$ Hz,
$\zeta = 0.35$, $k = 0.006$ rad per m/s² and at most 0.08 rad, braking at
8 m/s² leans the body 0.048 rad (2.8°). Loose parts swing as verlet
pendulums under gravity and the same acceleration. When a part comes off
(`PartDetached`), it becomes cosmetic `Debris` that leaves at the vehicle's
velocity; the salvage position comes from the server. All numbers are in
`data/interp.ron`.

## Results

`crates/net/tests/interp.rs` runs nine remote vehicles of the synthetic
match, plus one 700 m away on a straight line (tier 3), for 30 s. It
compares the drawn position each frame with the server's path at the same
instant.

| Link | Delay | Path error, mean / p99 / max | Largest jump in a frame | Tier 3, max error |
| --- | --- | --- | --- | --- |
| Clean (30 ms) | 2.00 intervals | 0.6 / 1.3 / 1.5 mm | 2.3 mm | 1 mm |
| CI (100 ms ± 20 ms, 2 % loss) | 2.03 intervals | 0.9 / 3.9 / 5.9 mm | 7.9 mm | 7 mm |
| Budget (FATE-58) | 2 to 4 | under 5 cm | under 1 cm (no visible snap) | under 5 cm |

The jump is the snap metric: the largest frame-to-frame change of the error
(drawn minus true). A smooth drift of the error is invisible. A jump of 1 cm
in a frame, on a vehicle that moves 23 cm a frame at 14 m/s, is the
threshold.

`cargo run --release -p fate-net --example interp_bench` times 29 remote
vehicles, each with two loose parts, at **0.006 ms a frame** (median, M-series
Mac). The budget, checked in CI under `[net]`, is 0.5 ms.

!!! warning "Differences from Plane (07b §5, FATE-58)"
    - **Extrapolation uses acceleration** as well as velocity, from the last
      two snapshots, so a turning vehicle keeps turning for the 150 ms.
    - **The suspension wobble is a body lean** (pitch and roll springs), not
      one spring per corner. The corner offsets follow from it
      (`Wobble::corner_offset`), and the wheels take the snapshot's
      compression.
    - **The snap threshold is 1 cm a frame**, the largest per-frame jump of
      the error. Plane names a jerk metric without a number.
    - **The video is a GIF from the headless run**, not a game capture. The
      game client does not draw remote vehicles from snapshots until it is
      hooked to the transport.
