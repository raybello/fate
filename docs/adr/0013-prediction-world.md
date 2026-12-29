# ADR 0013: A prediction world for your own vehicle

- **Status:** Proposed (FATE-57)
- **Date:** 2026-12-29

## Context

The client predicts only its own vehicle (spec 07b §4). When the server
disagrees, the client resets that vehicle to the server's state at tick S
and re-runs its inputs from S + 1 to now. Other vehicles and the terrain stay
frozen at their interpolated poses. A re-run of 20 ticks must take 3 ms or
less on a mid-range laptop. The reference machines are an Apple M1 or a
Ryzen 5 5600U.

07b leaves two ways open:

1. **Step a subset**: `PhysicsWorld::step_subset(&[BodyHandle])` on the
   client's full world.
2. **A prediction world**: a second, small `PhysicsWorld` holding your
   vehicle, the static colliders near it, and kinematic stand-ins for
   nearby moving objects.

Facts from the code:

- Vehicle wheels hang on Rapier multibody joints (`multibody: true` on the
  hub anchors in `data/parts/*_hub.ron`).
  A multibody's pose lives in its joint coordinates, and the link bodies'
  poses are derived from them. Setting each part body's position does not
  rewind a multibody. An exact rewind has to restore the multibody state, the
  solver's warm-start contacts and the island and broad-phase data with it.
- The vendored rapier3d (ADR 0005) already solves each solver group with its
  own substep count. Even so, a subset step would still run the broad phase,
  narrow phase and island update over the whole client world.

## Decision

**A prediction world.** The client keeps a second Rapier world with:

- your own vehicle, built from the same assembly as the main world's copy;
- the terrain and static colliders within a radius of the vehicle (tunable,
  starting at 64 m), added and removed as it moves;
- kinematic stand-ins for the dynamic objects in that radius (other
  vehicles, cargo, debris), posed each tick from the interpolated snapshots
  and frozen during a re-run.

The prediction ring stores a clone of that small world each tick. A clone
restores everything exactly: multibody coordinates, contacts, islands. A
re-run is then `load(ring[S])`, then `apply_server(OwnVehicleState)` for the
vehicle's bodies and drivetrain, then one step per stored input. The main
world draws your vehicle from the prediction world's pose plus the smoothing
offset.

`fate_net::predict` (part 1 of FATE-57) holds everything that does not depend
on the engine:

- the ring of 128 ticks;
- the thresholds of 5 cm, 2° and the wheel limits;
- smoothing with τ = 33 ms, and a snap above 2 m;
- the tick clock that leads by RTT/2 plus 1 tick, slewing by ±2 %.

The engine sits behind `PredictedSim`: `save`, `load`, `apply_server`,
`step` and `chassis`.

## Consequences

- No change to `PhysicsWorld` for the main world, and no golden can move.
  The prediction world is client-only and new.
- Memory: 128 clones of a world of one vehicle and its nearby colliders. The
  terrain colliders are shared (`Arc` shapes), so a clone copies only the
  bodies, joints and contacts. Part 2 measures this.
- `OwnVehicleState` must carry what a multibody needs: the part bodies as
  raw f32, plus the multibody joint coordinates and the drivetrain and tyre
  state in `aux`. Its layout is defined by the adapter in part 2.
- Part 2 measures the 3 ms re-run budget on the M1 reference. If a clone per
  tick costs too much, it falls back to keeping a clone every 4th tick and
  re-running from the nearest older one.
- Determinism: client and server run the same crates with Rapier's
  `enhanced-determinism`. The 600-tick client-versus-server test in part 2
  expects bit-identical own-vehicle states.
