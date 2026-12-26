# Client and server split

Every build runs the same simulation crates, so physics and rules cannot drift
between client and server. What differs is who is authoritative and which
crates are linked.

```mermaid
flowchart TB
  subgraph browser["Browser: client-web (wasm32)"]
    direction TB
    bin_web["input, frame loop"] --> sim_c["core + sim + world + game<br/>predicts own vehicle"]
    sim_c --> view_c["render (WebGPU / WebGL2)<br/>audio, ui"]
    net_c["net client<br/>WebTransport, WebSocket fallback"]
  end
  subgraph desktop["Desktop: client-native"]
    direction TB
    sim_d["same crates as the browser<br/>with real threads"]
  end
  subgraph activity["server-activity (native)"]
    direction TB
    sim_s["core + sim + world + game<br/>authoritative 60 Hz"]
    net_s["net server<br/>snapshots, input replication"]
  end
  subgraph worldsrv["server-world (native)"]
    sim_w["shared open world<br/>one process per world"]
  end
  stdb[("SpacetimeDB<br/>accounts, inventory, loot rolls,<br/>crafting, settlements, edits")]

  net_c <-->|"inputs up, snapshots down"| net_s
  sim_d <-->|same protocol| net_s
  net_s -->|"trusted reducer: match results"| stdb
  stdb -->|"loot rolled server-side"| net_c
  sim_w --> stdb
```

## Who is authoritative

| Mode | Physics authority | Server | Persistent effects |
| --- | --- | --- | --- |
| Sandbox | Client | None | None |
| Solo world and solo PVE | Client | SpacetimeDB records edits | Capped rewards, plausibility checks |
| Friends in one world | `server-world` | One process per shared world | Through SpacetimeDB |
| Group activities (10 to 30) and PVP | `server-activity` | Many instances per machine | Loot rolled only by SpacetimeDB |
| Story missions | Client, or activity server in a group | | Rewards granted by SpacetimeDB |

Source: [Design › Multiplayer](../design/multiplayer.md).

## What each binary links

| Binary | core | sim | world | game | net | render | audio | ui |
| --- | --- | --- | --- | --- | --- | --- | --- | --- |
| `client-web` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `client-native` | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ | ✓ |
| `server-activity` | ✓ | ✓ | ✓ | ✓ | ✓ | | | |
| `server-world` | ✓ | ✓ | ✓ | ✓ | ✓ | | | |
| `tools` (`fate-sim-run`) | ✓ | ✓ | ✓ | ✓ | ✓ | | | |

The empty cells are enforced: `crates/tools/tests/dependency_rules.rs` fails if
a server or `tools` reaches `render`, `audio` or `ui`, even transitively.
