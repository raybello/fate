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

!!! warning "Known gap: a server knock at the 5 cm threshold"
    The position threshold is 07b's 5 cm. In the Phase 3 gate's server-knock case (PR 255) the
    drawn own vehicle can then be 14.4 cm off before a correction, against the gate's "none
    visible over 10 cm"; at 2 cm it stays under 10 cm. But the one-body stand-in for a touching
    vehicle sits about 2.4 cm off, so at 2 cm two vehicles in contact cost 449 corrections a
    minute (limit 5). Going to 2 cm needs a closer stand-in, or a looser limit while touching.
    Measured before the stand-in:

    | Case | 5 cm | 2 cm |
    | --- | --- | --- |
    | Toy car, clean link / 100 ms, 2 % loss (`tests/prediction.rs`) | 0 / 0 corrections | 0 / 0 |
    | Toy car, knocked every 5 s | 7 (one per knock), max error 13.5 cm | 7, max 12.1 cm |
    | Game duel (`netplay` test) | 0 | 0 |
    | Two vehicles colliding: impact / the push after | 5 / 0 a minute | 9 / 0 a minute |
    | Late joiner | 6 | 6 |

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
- which of those bodies are the terrain's colliders, chunk by chunk;
- the soil clumps, with how long each has lain still and lived;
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
| Go back 20 ticks 30 times while 12 bots drive over voxel ground (`test.brawl.bots12`) | the terrain has the same colliders on every tick; the same state hash until the first damage, which is the server's and is not rewound |
| Go back 10 ticks from every tick while an explosion's soil clumps settle (`test.dig.drive`) | the same bodies and clumps on every tick (the terrain's own colliders aside: chunks that streamed in meanwhile get theirs sooner); a state from either side of a clump settling does not fit |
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
  C->>L: Join {protocol 6, build hash, token}
  L->>S: LinkEvent::Join
  S-->>L: Reply::Accepted {slot}
  L-->>C: Loadout {slot, loadout} for each player's own vehicle
  L-->>C: JoinAccepted {slot, own vehicle id, activity, seed}
  Note over C: build the activity's scene, fast-forward on hold inputs to the server's tick
  opt joined after the start
    L-->>C: WorldState pieces {tick, part, parts, bytes}
    Note over C: load the server's world, predict from its tick
  end
  L-->>C: MatchPhase {playing_from}
  loop every tick
    C->>L: Input (8 frames, aim point, view tick)
    L-->>C: Snapshot (30 Hz), OwnVehicleState (15 Hz), TimeSync
    L-->>C: Damage, PartDetached, Wreck (everyone), HitConfirm (the shooter)
    Note over C: predict own vehicle, re-run on a correction, pose the others
  end
```

| Step | Where |
| --- | --- |
| The scene's ids match the server's: `NetIds` are given in spawn order on both | `NetPlay::on_event(JoinAccepted)` |
| Snapshots before `JoinAccepted` only set up the session: until then the own vehicle cannot be told from the others | `NetPlay::on_datagram` |
| Before `playing_from` every input is the server's hold input, so the prediction holds too | `NetPlay::inputs` |
| A ring of 128 rewind states, one per tick; a correction loads one, moves the vehicle to the server's chassis and re-runs | `NetPlay::reconcile` |
| Remote vehicles are posed each tick from `RemoteVehicles` (FATE-58), every part body moved with the chassis | `NetPlay::pose_remotes` |
| A remote vehicle within `contact_radius_m` is posed instead at the tick being stepped, live or in a re-run (see [Vehicles that touch](#vehicles-that-touch)) | `NetPlay::pose_near` |
| Part health, parts coming off and wrecks come from the server; the client's world runs no damage of its own | `NetPlay::on_event`, `damage::ServerAuthority` |
| A player in after the start loads the server's world before predicting | `NetPlay::on_event(WorldState)`, `rewind::load_world` |
| The overlay: slot, tick, RTT, corrections per minute, buffer depth, interpolation delay, snapshot bytes, link | `Overlay::lines` |

### Results

`crates/server-activity/tests/netplay.rs`: one `ActivityServer` on `NetLink`, two headless clients,
WebTransport on 127.0.0.1, `activity.net_duel`. Slot 0 stands and fires at slot 1 where it draws
it, and slot 1 drives straight across its line of fire, for 600 ticks of play. The test runs in
simulated time: each turn of its loop is
one server tick and one client frame, and the server's `TimeSync` reads the same clock
(`NetLink::clock`), so a busy machine slows the test down without stretching the round trip
(in wall time a stalled CI runner measured 590 ms and more, and the test failed).

| Slot | Own chassis vs the server's, same tick | Corrections | Snapshots | RTT |
| --- | --- | --- | --- | --- |
| 0 | 0.0000 m, 0.000° | 0 | 301 | 17 ms |
| 1 | 0.0121 m, 0.000° | 0 | 301 | 17 ms |

The server's target ends with 5 damaged parts and 1 off, the shooter has 33 hits confirmed, and
both clients hold the server's part states (attached the same, health within 0.1 %).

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

### Damage

The server owns damage. `NetLink` compares each vehicle's parts with the last snapshot's and
sends what changed reliably to every player: `Damage {target, part, health}` and
`PartDetached {vehicle, part}`, then `Wreck {vehicle}`. A hit also sends `HitConfirm` to the
shooter only. On `JoinAccepted` the client's world gets `damage::ServerAuthority`, so its own
weapon and collision hits make no damage; `damage::set_part_state` takes the server's health
and breaks a part off as the server did. A part coming off changes the vehicle, which the saved
rewind states do not have, so the prediction ring starts again from that tick.

A saved state holds bodies, not entities. When an entity got or lost its body after the save (a
respawn, a husk or pickup cleared, a soil clump thrown or settled), the state no longer fits (`RewindState::fits`): the client
skips that correction and takes the next one, from a newer snapshot.

The client corrects at most once a frame, from the newest `OwnVehicleState` that arrived. One
correction runs every tick since that state again, so correcting for each one that queued up in a
slow frame made the next frame slower still, until a 12-player Brawl stopped drawing.

### Respawns

The server decides them. A respawn gives the player a new vehicle with a new `NetId`; the server
sends `Spawn {id, kind, def_id, driver, chunk, local, rot}`, and `Despawn {id}` when the husk is cleared away. The
client does not respawn anyone on its own timer. On `Spawn` it runs the scene's own respawn for that
player's slot, at the pose in the event (`activity::follow_respawn`), so both sides build the same
vehicle in the same place, and maps the new id to it. The client does not choose the spot itself: the
server picks it from where vehicles and husks stand, and the client sees those a little later. For its own player it then predicts the fresh vehicle and poses the husk; for another
player it poses the fresh one. The prediction ring starts again. An `OwnVehicleState` about a vehicle
the client does not drive yet is ignored: its `Spawn` is on another stream and may come later.

Why a new id and not the old one kept: an id names one set of bodies and is never used again.
Snapshots, damage by part, lag compensation and the husk itself, which stays for a while, all look
vehicles up by id, so moving an id to another vehicle would have to be told apart by tick in each of
them.

`clients_follow_respawned_vehicles` (`crates/server-activity/tests/netplay.rs`): in a Brawl with two
clients, one is wrecked twice and the other once. At the end each client drives the right vehicle, and
has all 12 within 0.1 m of where the server has them.

### Joining after the start

An activity with `late_join: true` (`net_duel`, `net_open`, `net_trio`) takes new players while it
runs; without it only reconnects come in (FATE-56's grace window). When a player joins or comes
back during play, the server captures its world at the next snapshot
(`rewind::capture_world`: the physics bodies, which of them are terrain colliders and
soil clumps, the terrain edit log, and every vehicle there is now: its `NetId`, definition, slot,
team, bodies, joints and parts)
and `NetLink` sends it as `WorldState` pieces of 48 KiB. The client sees from `MatchPhase` that
play started before its join tick and does not predict until every piece is in. Then
`rewind::load_world` (`crates/game/src/join.rs`) sets the bodies, parts, edits and tick, and the
client fast-forwards from there.

The client's fresh scene has only the starting vehicles, and the server may have respawned some. So
`load_world` matches vehicles by `NetId`: it removes those the server no longer has, builds the
missing ones for their slots, and points each at the server's bodies. `NetPlay` then takes its ids,
and the vehicle it drives, from that list. A capture that cannot be loaded is an error, not a crash.
`a_reconnect_and_a_late_join_after_respawns_have_the_vehicles_there_are_now` has two players
respawn, one of them come back, and a third join after three respawns.

The loopback test `a_late_joiner_and_a_reconnect_play_on_from_the_servers_world`
(`activity.net_open`): slot 0 plays alone and damages the empty slot 1 vehicle; a second player
joins 300 ticks in and takes the world at tick 362, with the damage. It drives, drops at tick 512,
and comes back on the same token 30 ticks later, in the same slot, with the world at tick 544.
At the end both clients hold the server's parts, and the returning player's prediction is
0.0053 m off the server's.

### Vehicles that touch

A client steps its own vehicle ahead of the server (RTT/2 plus a lead), but it drew the others
where they were two snapshot intervals back. So a contact in the client's world met a vehicle
more than 50 ms behind where it was on the server. A re-run after a correction did not move the
others at all. A remote vehicle within `contact_radius_m` (12 m, `data/prediction.ron`) is now
posed at the tick being stepped instead, in live steps and in re-runs. Up to the newest snapshot
that pose is the server's own; past it, it is extrapolated along the snapshot's velocity and
angular velocity. The vehicle is drawn where it is simulated. Farther than 1.5 radii it goes
back to interpolation.

Measured with `touching_vehicles_need_few_corrections` (slot 1 drives into slot 0, which stands
on its handbrake, and pushes it for 20 s), in simulated time at a 17 ms RTT:

| | Slot 0 (pushed): impact, push | Slot 1 (pushing): impact, push |
| --- | --- | --- |
| Others interpolated (`contact_radius_m: 0`) | 12, then 0 a minute | 17, then 96 a minute |
| Posed at the tick, no angular velocity (wall-time runs, the whole 20 s) | 4 to 5 | 33 to 34 |
| Posed at the tick, with angular velocity | 5, then 0 a minute | 2, then 0 a minute |

"Impact" is the first 2.5 s of contact. The overlay at the end of the run reads
`corrections 5 (5/min, last 0.061 m)` and `near 1` for slot 0, and `corrections 2 (2/min, last
0.054 m)` and `near 1` for slot 1. All corrections now fall in the impact: 5 to 10 cm, as each
side meets the other's unknown input (the client steps the other vehicle on the hold input).

#### The stand-in at a 2 cm threshold

A frozen remote vehicle is one chassis body carrying its parts' colliders, with no tyres. At
`position_m: 0.02` (the threshold the server-knock case below wants) that one-body stand-in was not
close enough, so the stand-in now does two things in `NetPlay::pose_near`:

- **Kinematic while it closes on the own vehicle** (faster than 0.05 m/s towards it): the step
  moves it from the server's pose at the tick to the server's pose at the next tick, pushing as
  hard as that takes. As a dynamic body it slowed in the contact and pushed less than the real
  vehicle does with its tyres behind it.
- **Otherwise dynamic, with a drive force**: what its tyres and the ground give it on the
  server, learned each tick, $F_{k+1} = F_k + g\,m\,(v_\text{server} - v_\text{end of step})/\Delta t$
  with $g = 0.5$ and $|F| \le 40\,m$ N. Standing still, it settles at its weight,
  $F \approx m\,g_0$: for the 1,561 kg pickup, 15 kN up (measured 14.9 to 15.1 kN).

`touching_vehicles_need_few_corrections`, corrections a minute in the push after the impact:

| `position_m` | Stand-in | Slot 0 (pushed) | Slot 1 (pushing) |
| --- | --- | --- | --- |
| 0.05 | dynamic | 0 | 0 |
| 0.02 | dynamic | 449 | (not reached: slot 0 fails first) |
| 0.02 | kinematic always | 0 | 449 |
| 0.02 | kinematic while closing | 0 | 168 |
| 0.02 | kinematic while closing, drive otherwise (this branch) | **0** | **127** |
| 0.05 | kinematic while closing, drive otherwise | 0 | 0 |
| 0.02, and 0.05 while touching (`position_touching_m`, shipped) | kinematic while closing, drive otherwise | **0** | **0** |

**The pushing side at 2 cm.** Its corrections came every 28 ticks at the same 2.09 cm and 0.7°,
and a re-run from the server's state came back to them at once: a standing offset, not a drift.
The pushing vehicle rests 2 cm off where it rests on the server, most likely because the pushed
vehicle's parts give on their joints there, which a rigid one-body stand-in cannot do, and the
snapshots carry no part poses. So the own state is compared at `position_touching_m` (5 cm)
while any stand-in is posed (within `contact_radius_m`, released at 1.5 radii), and at
`position_m` (2 cm) otherwise. The later fix is to replicate the part poses of a vehicle in
contact, so the stand-in gives as the real one does and one threshold serves both.

#### A knock the client cannot predict

`server_only_knocks_are_reconciled_within_the_budget` knocks the server's pickup sideways at
1.5 m/s three times, at 100 ms RTT and 2 % loss. The gate (07b, row 5) allows 10 cm of drawn
error. The largest drawn error is the same before and after smoothing: it is prediction error
from before the correction arrives, so blending a correction over more frames cannot lower it.
What sets it is how soon the client learns of the knock: the wait for an own state, the 50 ms
one way, and the client's lead.

Two changes bring that in, both numbers in `data/`:

- **An own state early after a hit** (`own_state_jolt_mps: 0.3`, `data/net.ron`): when the own
  chassis's velocity changes by more than 0.3 m/s between two snapshots, its player gets an
  OwnVehicleState with that snapshot instead of at the next 4-tick slot. The slalom changes it
  by at most 0.198 m/s per snapshot; the knocks show as 0.38 to 0.56 m/s (the chassis shares
  the impulse with its parts). It costs one extra own state per hit.
- **Velocity in the comparison** (`velocity_mps: 0.3`, `data/prediction.ron`): one tick after
  the knock the position is still under 2 cm off, so the early own state alone corrected
  nothing; its velocity is off by about 0.4 m/s. Not compared while touching.

| | Knock 0 | Knock 1 | Knock 2 | Max | Margin to 10 cm | Corrections |
| --- | --- | --- | --- | --- | --- | --- |
| `position_m` 0.05 (#255) | | | | 14.4 cm | −4.4 cm | 4 |
| `position_m` 0.02 | 8.46 cm | 10.15 cm | 7.86 cm | 10.15 cm | −0.15 cm | 3 |
| own state every 2 ticks (tried, not shipped) | 7.94 cm | 9.40 cm | 7.86 cm | 9.40 cm | 0.60 cm | 3 |
| early own state alone | 7.94 cm | 10.15 cm | 7.86 cm | 10.15 cm | −0.15 cm | 3 |
| **early own state and velocity (shipped)** | **6.83 cm** | **7.87 cm** | **6.92 cm** | **7.87 cm** | **2.13 cm** | 3 |

The peaks now come 133 to 150 ms after each knock instead of 183 ms. Mean drawn error over the
600 ticks: 0.25 cm.

Tried and dropped, in wall-time runs (none moved the numbers beyond run-to-run noise):
- **Re-running when a snapshot shows a nearby vehicle off its pose** (1 cm, then 2 mm): 1 to 35
  extra re-runs, the same corrections.
- **Wider correction thresholds while touching** (10 cm, 3°): the errors grow to the new
  threshold within 20 ticks, so the same number of corrections, only larger.
- **Stepping the others on a neutral input instead of the hold input**: corrections before the
  vehicles met.

!!! warning "Differences from Plane (FATE-57)"
    - **Nearby vehicles are posed on the server's path at the predicted tick, not as kinematic
      bodies on their interpolated paths.** The interpolated path is the past, which is what
      made the contacts wrong. The stand-in is kinematic only while it drives into the own
      vehicle; otherwise it is dynamic, set again every tick with its velocities, and driven by
      a learned force for its tyres (see [above](#the-stand-in-at-a-2-cm-threshold)).
    - **The target of fewer than 5 corrections a minute holds while touching (0 a minute in a
      20 s push). A first contact still costs 2 to 5 corrections in its first 2.5 s.**
    - **No correction blend.** Corrections were already drawn smoothed (see
      [Smoothing](#smoothing)), and wider thresholds only made them larger.
    - **Late joiners get the world as one capture** (bodies, parts, terrain edit log) rather than
      a full snapshot plus the edit log as separate messages.

Not yet:
- `OwnVehicleState` carries the chassis only, and a correction carries the part bodies with it.
- The other players' inputs are unknown to a client, so in a contact it steps their vehicles on
  the hold input.
- A three-vehicle touching run (the trio above) has not been measured again since this change:
  on this Mac, under the other workers' builds, a three-client loopback run reached RTTs of
  800 ms.
