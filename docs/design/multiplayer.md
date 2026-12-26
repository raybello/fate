# Multiplayer, servers and backend

!!! info "Source"
    Carried over from the owner's design plan in Plane, page "01b · Architecture and design plan (part 2: backend, loot, story)", as of 2026-12-26. The text is unchanged; only heading levels and page splits differ. Numbers here are proposals, not measurements.

Split the backend in two: SpacetimeDB for everything persistent, and your own native Rust servers for anything that moves at 60 Hz. Each SpacetimeDB database runs its transactions one at a time on a single thread, and reducers cannot make network calls ([SpacetimeDB docs](https://spacetimedb.com/llms.txt)), so it is a poor host for jointed-vehicle physics but an excellent one for inventory and crafting.

## What runs where

| Mode | Physics authority | Server |
| --- | --- | --- |
| Sandbox | Client only | None; nothing carries over |
| Solo world and solo PVE | Client | SpacetimeDB records edits and capped rewards |
| Friends in one world | World server | One process per shared world |
| Group activities (10 to 30) and PVP | Activity server | Many instances per machine; this is how a server holds hundreds of players |
| Story missions | Client, or activity server when played in a group | Rewards granted by SpacetimeDB |

## SpacetimeDB's role
- Accounts and identity, friends, parties and matchmaking queues.
- Inventory, every item and its perk rolls, materials, crafting and dismantling.
- Settlements and their projects (see the story section), world seeds and chunk edit logs.
- Loot rolls: an activity server reports results through a trusted reducer, and SpacetimeDB rolls the drops with its seeded random generator. Clients never roll anything that carries over.
- Use views and private tables to show each player only their own items.
- Check before committing: the self-hosted licence is the Business Source License 1.1, which allows one production instance per application. Confirm with Clockwork Labs that splitting into several databases on your own machines fits, or plan on their hosted Maincloud (24 GiB memory per database on paid plans, per its [limits page](https://spacetimedb.com/docs/resources/limits)).

If SpacetimeDB disappoints, the fallback is Postgres behind a small Rust service; the activity servers do not change.

## Activity servers and netcode
- Native Rust process that runs the same sim crate as the client, authoritative at 60 Hz, with at most 30 players per instance.
- Transport: WebTransport, which reached every major browser when Safari 26.4 shipped it in March 2026 ([WebRTC.ventures](https://webrtc.ventures/2026/04/webtransport-is-now-baseline-what-it-means-for-real-time-media/)). Unreliable datagrams carry snapshots and inputs; reliable streams carry events such as hits, pickups and chat. WebSocket is the fallback.
- Own vehicle: the client predicts its own vehicle with the full part model. When a snapshot disagrees beyond a small threshold, it rewinds only its own vehicle to the server state and re-runs its recent inputs; other vehicles stay fixed during that re-run. Small errors are smoothed visually.
- Other vehicles: shown from snapshots 2 to 3 ticks in the past. Snapshots send chassis and wheel states with quantized positions and rotations, as deltas from the last acknowledged snapshot, prioritised by distance. The client re-poses suspension and loose parts locally, which is cheap and looks alive.
- Weapons: the server simulates projectiles and checks hits against vehicle hitboxes rewound to what the shooter saw (lag compensation, capped at about 200 ms).
- Orchestration: SpacetimeDB holds the match queue; a small orchestrator starts activity server processes on your machines and hands players a join token.

## Voice chat
Self-host [LiveKit](https://raw.githubusercontent.com/livekit/livekit/master/README.md), an Apache 2.0 WebRTC server written in Go with a browser SDK, Docker images and multi-region support. Give each activity and each party a room. For proximity voice, the client lowers each speaker's volume by distance using positions it already has. Your backend issues LiveKit tokens only after checking the player's identity, and players can mute or report anyone.

## Desktop builds
The native client is the same Rust code with wgpu and a window library (winit), so Windows, macOS and Linux builds come almost free and get full threads and Vulkan, Metal or DX12. Electron or Tauri would only wrap the slower web build. Linux players get a native build, which also covers the missing WebGPU in Linux browsers.

## Protecting the loot economy
- There is no trading between players at launch, so items stay with whoever earned them; trading can come later. High-tier items drop only from server-authoritative play.
- Local PVE and solo worlds give common and uncommon materials with daily caps and plausibility checks (no 50 tonnes of copper in 3 minutes).
- Sandbox items carry a flag that blocks them from ever leaving the sandbox.
- Every inventory change is a SpacetimeDB reducer, logged, so duplication bugs can be found and reversed.
- Activity servers keep short replays of each match for reviewing reports.
