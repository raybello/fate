# Prediction

Your own vehicle answers your input at once: the client simulates it ahead
of the server and corrects it when the server disagrees (FATE-57, spec 07b
§4). Everything else is interpolated (FATE-58). `fate_net::predict` holds the
part that does not depend on the physics engine. The engine side is a small
prediction world ([ADR 0013](../adr/0013-prediction-world.md)).

```mermaid
sequenceDiagram
  participant C as Client (tick T, ahead)
  participant S as Server (tick T − lead)
  C->>C: predict tick T with input T, store (T, input, state) in the ring
  C->>S: Input frames T−7..T
  S->>S: simulate tick T when it comes (input on time)
  S-->>C: Snapshot at S (chassis, wheels): compare with ring[S]
  S-->>C: OwnVehicleState at S (exact), 15 Hz
  alt off by more than 5 cm, 2° or a wheel limit
    C->>C: load ring[S], apply the server state, re-run S+1..T
    C->>C: drawn pose = new prediction + offset (old − new), decaying
  end
```

## The clock

The client sends the input for its tick $t_c$ now, and the server must have
it before it simulates that tick. So the client's tick leads the server's:

$$
t_c = t_s + \frac{\text{RTT}/2 + 2\sigma_\text{RTT}/2}{16.7\text{ ms}} + 1
$$

Here $t_s$ is the server's tick estimated from `TimeSync` (its tick when it
answered, plus half a round trip since), and $\sigma_\text{RTT}$ is the RFC
6298 RTT deviation. For example, at 100 ms RTT with a 10 ms deviation the
lead is $(50 + 10)/16.7 + 1 \approx 4.6$ ticks. The client jumps to that on
joining. After that it changes its tick rate by up to ±2 %, closing a one-tick
error in about a second, so the simulation never stalls or skips. It jumps
again only when more than 30 ticks off.

## Reconciling

| Check | Threshold (`data/prediction.ron`) |
| --- | --- |
| Chassis position | 5 cm |
| Chassis rotation | 2° |
| Wheel spin, steer, suspension | 0.5 rad, 0.05 rad, 2 cm |

A snapshot, at 30 Hz, carries the chassis at 1 mm and its wheels, which are
enough to detect a misprediction. The reset needs the exact state, which
`OwnVehicleState` brings at 15 Hz. So a snapshot that disagrees marks the
prediction, and the next `OwnVehicleState` at or after that tick corrects
it. An `OwnVehicleState` that disagrees by itself corrects too.

## Smoothing

A correction moves the predicted vehicle at once. The drawn vehicle carries
the difference as an offset that decays exponentially:

$$
\Delta(t) = \Delta_0\, e^{-t/\tau}, \qquad \tau = 33\text{ ms}
$$

After 100 ms, $e^{-3} \approx 5\%$ of it is left. For example, a 6 cm
correction is drawn 3 mm off after 100 ms. Over 2 m the vehicle snaps
instead: smoothing a teleport would look like sliding. Rotation decays the
same way, by a slerp towards identity.

## Results (toy vehicle)

`crates/net/tests/prediction.rs` runs a server and a predicting client
through the real protocol over `sim_link` for 40 s each. The vehicle is a
deterministic toy car in place of the physics engine, so the tests check
the clock, the ring, the correction and the smoothing on their own. The
Rapier prediction world is part 2.

| Run | Corrections | Ticks without an input | Visual error, mean / max | Budget |
| --- | --- | --- | --- | --- |
| Clean (30 ms ± 2 ms), scripted lap | 0 | 2 | 0 / 0 m | ≤ 1 per 10 s |
| CI link (100 ms ± 20 ms, 2 % loss), scripted lap | 0 | 6 | 0 / 0 m | ≤ 6 per 10 s; mean < 3 cm, max < 10 cm |
| CI link, knocked sideways by the server every 5 s | 7 | 5 | 0.006 / 0.135 m | one per knock; no snaps |

The visual error is the drawn pose for each tick against the server's pose
for that tick. Without knocks the prediction is exact, because inputs arrive
on time and the simulation is deterministic. The few ticks without an input
fall at the very start, where the repeated input is identical. A knock the
client cannot know about shows for one round trip plus up to 67 ms (the
15 Hz state), then is corrected and smoothed away.

## The game side (part 2)

`fate_game::rewind` saves and loads a whole simulation exactly:

- the physics world's snapshot (`PhysicsWorld::snapshot`), which holds the
  bodies, the joints with their multibody coordinates, the contacts, and the
  solver caches;
- each vehicle's state outside physics: tyres, drivetrain, suspension
  telemetry, wheel torque, the impact-boost count, and the steering
  controller's rate-limited command and accumulated hub error;
- the tick.

`SimHost::save_rewind` and `SimHost::load_rewind` wrap it. The client's
`SimHost` is the prediction world of ADR 0013: its own vehicle, the terrain,
and kinematic stand-ins for the vehicles it draws from snapshots. So
rewinding that world rewinds only what the client predicts.

| Check | Result |
| --- | --- |
| Save at tick 60, 240 or 500 of `test.longdrive`, run 20 ticks, load, re-run them (`crates/game/tests/rewind.rs`) | the same state hash on every tick, bit for bit |
| Re-run 20 ticks from the same checkpoints in `smoke.pickup_art`, `test.pickup.slalom`, and `test.wreck.wall` | the same state hash on every tick, including steering driven by the saved integral |
| Client and server on the same inputs for 600 ticks, the server's taken from fate-net `Input` packets over `sim_link` at 100 ms ± 20 ms with 2 % loss (`crates/server-activity/tests/prediction_determinism.rs`) | the same state hash after 600 ticks; no input arrived late |

`cargo run --release -p fate-game --example resim_bench`, M-series Mac
(07b's reference is an Apple M1):

| Cost | Measured | Budget |
| --- | --- | --- |
| A tick of `test.longdrive` | 0.045 ms | |
| Saving the rewind state, every tick | 0.026 ms, 36.6 KB (4.7 MB for 128 ticks) | |
| Load and re-run 20 ticks | **1.04 ms** | 3 ms (checked in CI) |

## Joining a match (part 3)

`fate_net::netplay::NetPlay` (fate-net feature `game`) ties the pieces to a client's game world.
It takes bytes in and gives bytes out, so the native client (`NativeClient`) and the web client
(the network worker) share it. On the server, `fate_server_activity::netlink::NetLink` is the
activity server's `Link` over the same transport. How to run a match is in
[Run an activity server](../guides/run-server.md#play-a-networked-match).

```mermaid
sequenceDiagram
  participant C as Client (NetPlay + its own scene)
  participant L as NetLink
  participant S as ActivityServer
  C->>L: Join {protocol 2, build hash, token}
  L->>S: LinkEvent::Join
  S-->>L: Reply::Accepted {slot}
  L-->>C: JoinAccepted {slot, own vehicle id, activity, seed}
  Note over C: build the activity's scene, fast-forward on hold inputs to the server's tick
  L-->>C: MatchPhase {playing_from}
  loop every tick
    C->>L: Input (8 frames, aim point, view tick)
    L-->>C: Snapshot (30 Hz), OwnVehicleState (15 Hz), TimeSync
    Note over C: predict own vehicle, re-run on a correction, pose the others from interpolation
  end
```

| Step | Where |
| --- | --- |
| The scene's ids match the server's: `NetIds` are given in spawn order on both | `NetPlay::on_event(JoinAccepted)` |
| Snapshots before `JoinAccepted` only set up the session: until then the own vehicle cannot be told from the others | `NetPlay::on_datagram` |
| Before `playing_from` every input is the server's hold input, so the prediction holds too | `NetPlay::inputs` |
| A ring of 128 rewind states, one per tick; a correction loads one, moves the vehicle to the server's chassis and re-runs | `NetPlay::reconcile` |
| Remote vehicles are posed each tick from `RemoteVehicles` (FATE-58), every part body moved with the chassis | `NetPlay::pose_remotes` |
| The overlay: slot, tick, RTT, corrections per minute, buffer depth, interpolation delay, snapshot bytes, link | `Overlay::lines` |

### Results

`crates/server-activity/tests/netplay.rs`: one `ActivityServer` on `NetLink`, two headless clients,
WebTransport on 127.0.0.1, `activity.net_duel`. Slot 0 backs away firing over the yard, and slot
1 drives a weave, for 600 ticks of play. The test runs in simulated time: each turn of its loop is
one server tick and one client frame, and the server's `TimeSync` reads the same clock
(`NetLink::clock`), so a busy machine slows the test down without stretching the round trip
(in wall time a stalled CI runner measured 590 ms and more, and the test failed).

| Slot | Own chassis vs the server's, same tick | Corrections | Snapshots | RTT |
| --- | --- | --- | --- | --- |
| 0 | 0.0000 m, 0.000° | 0 | 301 | 17 ms |
| 1 | 0.0000 m, 0.000° | 0 | 301 | 17 ms |

With a 600 ms freeze of the test every 100 ticks the RTT stays 20 to 29 ms and the results are
the same.

Two desktop clients and a browser in one `activity.net_trio` match on an M1 Pro, all over
WebTransport, each with the debug overlay. Server ticks 1500 to 2100, aligned on the overlays'
server tick:

![Two desktop clients and a web client in one match](../assets/net/clients-trio.gif)

| Client | RTT | Interpolation delay | Corrections | Frame rate |
| --- | --- | --- | --- | --- |
| Desktop, slot 1 | 23 to 30 ms | 2.00 intervals | 21 to 37 a minute, last about 5 cm | 75 to 96 fps |
| Desktop, slot 2 | 23 to 28 ms | 2.00 intervals | 21 to 29 a minute, last about 5 cm | 74 to 84 fps |
| Browser (WebGPU, cross-origin isolated), slot 0 | 16 ms | 2.00 intervals | 0 to 7 a minute | 60 fps |

All three circle near each other (autodrive), so they touch. A client's world only poses the
other vehicles from snapshots, so contacts come out a little different from the server's and are
corrected. Two clients that keep apart (the loopback test, or a two-client duel on this Mac) need
none.

Not yet:
- Damage on your own vehicle is not replicated into your scene (the server's hits arrive only as
  corrections), so the test fires over its target.
- Joining a match under way needs a world snapshot; today a client joins in the lobby or
  countdown.
- `OwnVehicleState` carries the chassis only, and a correction carries the part bodies with it.
