# net

!!! abstract "Status: skeleton"
    `fate-net` exists as a crate skeleton (FATE-8). Phase 3 (07b) builds it out.

**Role:** protocol, snapshot compression, client prediction and reconciliation, input replication.

**Depends on:** see the [dependency rules](overview.md#dependency-rules).

## What a server replicates

`fate_game::replicate` gives each vehicle, Hollow drone and cargo item a
`NetId` that is never reused in a match, and reads its state in id order
(FATE-157). It sits beside the simulation: spawn code does not know about it,
it writes nothing the simulation reads, and it is not in the state hash.
Snapshots (FATE-54) quantise the `Replica` list.

```mermaid
flowchart LR
  tick["tick done"] --> upd["NetIds::update"]
  upd -->|"spawned, despawned"| rel["reliable Spawn and Despawn"]
  upd --> view["replicas(&world)"]
  view -->|"motion, wheels, parts, rpm, gear"| snap["snapshot"]
```

| Object | Identity | Beyond position, rotation and velocities |
| --- | --- | --- |
| Vehicle | its entry in `Vehicles` | definition, driver slot, LOD tier, wheel steer, spin and compression, part health and attachment, rpm, gear |
| Drone | its spawn serial | kind, hit points, brain state |
| Cargo item | its entity | prefab; while welded, the carrying vehicle and the pose in its bed |

Rounds in flight, pickups, props and machines are not in the view yet, and
neither is a crate while the crane's magnet holds it, because it stops being a
cargo item.
Positions are `WorldPos`, so they do not depend on the server's floating origin.
