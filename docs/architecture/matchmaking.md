# Matchmaking

FATE-60 (07b §7). A player queues with one vehicle; the orchestrator picks the players of a match,
starts an [activity server](server-activity.md) for them and hands each a signed join token.

!!! abstract "Status"
    The whole loop works from the title screen: Play online, an activity, a vehicle from the
    garage, the queue, a server and its token, the match, and the results with the drops (see
    [The player's way through it](#the-players-way-through-it)). The clients talk to SpacetimeDB
    directly, their ticket, items and garage pushed. A test does the loop with two headless clients,
    on the memory store and on a local SpacetimeDB.

```mermaid
sequenceDiagram
  participant C as Client
  participant M as fate-meta store
  participant O as fate-tools orchestrator
  participant S as fate-server-activity
  C->>M: enqueue(activity, vehicle)
  loop every second
    O->>M: queue_depths
  end
  O->>M: claim_match(activity, slots, teams)
  M-->>O: match id, players, teams
  O->>S: start --listen --match-id --players --orchestrator-key
  S-->>O: answers on its WebSocket port
  O->>M: register_instance(server id, address, one token per player)
  M-->>C: my_ticket: address and token
  C->>S: Join with the token, over WebTransport
  S->>S: check the signature, match and expiry
  S-->>C: JoinAccepted, or Kick and why
  Note over S: once everyone is in, the countdown
  S-->>C: MatchPhase: the first tick of play
  S->>M: report_match_result (FATE-61)
  S-->>O: exits when the match is over
  O->>M: close_match: vehicles are free again
```

## When a match starts

An activity with $w$ players waiting, the first of them for $t$ seconds, gets a server when

$$w \ge w_\text{min} \quad\text{or}\quad (w > 0 \ \text{and}\ t \ge 60\ \text{s})$$

$w_\text{min}$ is the activity's `min_players`. For example, with $w_\text{min} = 8$, seven players
wait until the first of them has waited a minute, and an eighth starts the match at once. The players
who have waited longest go first, up to the number of slots.

The server knows how many are coming (`--players`). It starts its countdown as soon as they are all
there, and that many are enough even below `min_players`.

A client needs a moment before the start: it learns its slot from `JoinAccepted`, then catches up with
the server's tick while every vehicle still holds. So with known players, a match starts no sooner than
30 ticks (0.5 s) after the last new player joined at tick $t$, even when the activity's countdown $c$
is shorter or almost over:

$$t_\text{start} = \max(t_\text{countdown} + c,\ t + 30)$$

For example, a player who joins 1 tick before the end of a countdown moves the start back by 29 ticks.
Coming back to a slot does not move it, so nobody can hold a match up.

| `data/matchmaking.ron` | Value | Meaning |
| --- | --- | --- |
| `poll_s` | 1 s | Time between looks at the queue |
| `longest_wait_s` | 60 s | Longest wait before starting with fewer players |
| `token_life_s` | 60 s | How long a token works for a first join |
| `server_start_s` | 20 s | How long a server has to come up |
| `retry_s` | 10 s | Pause after a server failed to come up |

## A ticket's life

```mermaid
stateDiagram-v2
  [*] --> Queued: enqueue
  Queued --> [*]: dequeue
  Queued --> Starting: claim_match
  Starting --> Queued: the server never came up
  Starting --> Ready: register_instance
  Ready --> Ready: report_match_result (the match is Reported)
  Ready --> [*]: close_match
```

- **The result** comes from the activity server named in `register_instance` (its `server_key`
  id; `fate-tools orchestrator --activity-server-id`), and only while the match runs. See
  [Match results](match-results.md).
- **The vehicle is locked** from `enqueue` until the match closes. Nobody can queue twice, or queue
  while in a match.
- **A failed start costs no waiting time.** Players go back with their old ticket and time, so they
  are first in line again.
- **Every call can be repeated.** After a lost reply the orchestrator asks again and gets the same
  match.
- **An orchestrator that crashed** closes the matches it left open when it starts again. Players
  whose server had not come up go back to the queue.

## Teams

An activity with `teams` gets a snake draft by rating: 1st to team 0, 2nd and 3rd to team 1, 4th and
5th to team 0, and so on. For six players:

| Rating | 1900 | 1800 | 1700 | 1600 | 1500 | 1400 |
| --- | --- | --- | --- | --- | --- | --- |
| Team | 0 | 1 | 1 | 0 | 0 | 1 |

The teams' ratings add up to 5,000 and 4,900. Everyone's rating is `mmr_start` (1000, `data/meta.ron`)
until match results move it (FATE-61). The team is in the token, and the server seats the player in
a slot of that team.

## Join tokens

| Field | |
| --- | --- |
| `match_id` | The only match it opens |
| `account`, `vehicle` | Who, and what they bring |
| `team` | Where they sit |
| `brought` | That vehicle as the store has it: class, name, state and every fitted item ([below](#the-vehicle-a-player-brings)) |
| `exp_ms` | Last moment of a first join |

The orchestrator signs the token with its ed25519 key. The server gets the public key on its command
line and checks tokens without asking the store (`fate_server_activity::door`).

| A player presents | Result |
| --- | --- |
| A good token, in time | They get a slot |
| The same token within 30 s of dropping, even after it expired | They get their slot back |
| The same token after their slot was given up | Refused: expired |
| A token that expired before they ever joined | Refused: expired |
| A token for another match, a changed one, or another key's | Refused before the match sees it |
| A second token on the same connection | Ignored |

Every refusal of a token reaches the client as `Kick(BadToken)`; the server's log says which it was. A
full match is `Kick(Full)`. A connection waits up to 0.5 s for the client to have the reason before it
closes.

## The vehicle a player brings

Players drive the garage vehicle they queued with, with its parts, their wear and its weapons. The
client only ever names a vehicle id. The store checks at `enqueue` that the player owns it and that it
drives, locks it, and copies it into the claim. The orchestrator signs that copy into the token, so
the activity server can trust it without asking the store.

```mermaid
sequenceDiagram
  participant C as Client
  participant M as Meta store
  participant O as Orchestrator
  participant S as Activity server
  C->>M: enqueue(activity, vehicle id)
  M->>M: owned, in working order, lock it
  O->>M: claim_match
  M-->>O: each player's vehicle and its items
  O-->>C: signed token (through my_ticket)
  C->>S: Join(token)
  S->>S: loadout_for: may it play?
  alt it may
    S->>S: bring: build it in the player's slot
    S-->>C: Loadout(slot, vehicle), to every client
  else it may not
    S-->>C: Notice(why); the slot keeps the scene's vehicle
  end
  S-->>C: JoinAccepted
```

![A duel seen by both players: one in their sedan with a hood gun, the other in their police sedan](../assets/net/own-vehicles.jpg)

`fate_game::match_vehicle` holds both steps. The server, every client and a replay call the same
`bring`, so each world holds the same vehicle under the same network id. `Loadout` events come in the
server's order and before `JoinAccepted`.

| What the player brings | What they drive | What they read |
| --- | --- | --- |
| A garage vehicle that passes the garage's rules | It, worn as it is | Nothing |
| The loaner | The scrap loaner | Nothing |
| Nothing (a bot, or a dev join with no token) | The scene's vehicle | Nothing |
| One with no weapon, where `armed_only` is set (Scrapyard Brawl) | The scene's vehicle | "… cannot play: it has no weapon, and this activity takes armed vehicles only" |
| A wrecked one, an unknown class, a part where it does not fit, or an engine, tyre or other needed part missing | The scene's vehicle | "… cannot play:" and why |
| Any of these, joining a match that already runs (`late_join`) | The same as before the start: built before the tick they join on, in every world and the replay | The same |

![The message a player reads when their vehicle has no weapon in Scrapyard Brawl](../assets/net/own-vehicle-refused.jpg)

A vehicle that stays home cannot be lost: wrecking the stand-in is not reported as a wreck of it. If a
player leaves, before the start or during it, and somebody else takes the slot, they do not inherit the
vehicle: the slot gets the scene's back, or the newcomer's own.

## The player's way through it

The client's side is `fate_net::lobby::MatchFlow` (feature `lobby`), a state machine with no I/O.
It makes its calls through a `fate_meta::lobby::LobbyBackend`:

| Backend | Where | Reads | Calls |
| --- | --- | --- | --- |
| `fate_meta_spacetime::lobby::SpacetimeLobby` | The clients on the real store (`--meta-url`/`--meta-db` native, `?meta=&db=` web), and the SpacetimeDB test | `my_ticket`, `my_items`, `my_garage` (and the views `item_view` needs), pushed by the server | `meta_call`, sent without waiting: a refusal arrives in `Changes::refused` |
| `StoreBackend` | A store in the same process: the memory-store test and the dev host's rival | Calls, every 500 ms | Answered at once |
| `online::WireLobby` | The native client on the dev host (`--lobby`) | Calls over TCP, every 500 ms | Answered at once |
| `web_lobby::ModuleLobby` | The web client: the `SpacetimeLobby` in the [lobby module](#the-browsers-lobby-module) | As `SpacetimeLobby` | As `SpacetimeLobby` |

`SpacetimeLobby` never blocks, so the same code runs in the browser (the SDK's `browser` feature),
where nothing may wait on the network. With it the flow reads the ticket every frame from what was
pushed, and a drop shows as soon as its `my_items` row arrives. Only `match_result` stays a call:
it is asked every 500 ms until the server's report is in, and asked again when an answer is 2 s
overdue (a lost reply was seen once in a few runs).

**Signing in (FATE-99).** The first launch connects with no token and gets a new anonymous identity;
`SignIn` makes its account with the display name. The token is kept for next time: in the native
client's save folder (`meta-token`) and in the web page's `localStorage` (`fate.meta.token`).

### The browser's lobby module

The SpacetimeDB SDK is a third of a megabyte of gzip that a solo player never runs. So the web client
does not link it: `crates/lobby-web` builds the `SpacetimeLobby` into a wasm module of its own,
`fate_lobby_web`, which the page fetches only when it has a meta store (`?meta=`) and is not already in
a match. It loads beside the client's start and never holds it up. If it cannot load, the title shows no
**Play online** and the console says why.

```mermaid
sequenceDiagram
  participant S as SpacetimeDB
  participant L as fate_lobby_web (wasm)
  participant P as The page
  participant C as fate_client_web (wasm)
  C->>P: window.fateLobby() when ?meta= is set
  P->>L: import and start the module
  C->>L: connect(url, db, name)
  L->>S: WebSocket, SignIn, the seven views
  loop every frame
    C->>L: update()
    L-->>C: nothing, or the encoded Changes
  end
  C->>L: call(encoded wire::Call): garage, enqueue, ticket...
  L-->>C: encoded Result<Reply, MetaError>, from what was pushed
```

The two modules share no memory. What crosses is `fate_meta::wire` bytes, the format the calls
already have on the network: `CallLobby` is the client's end (the TCP dev lobby uses it too) and
`fate_meta::lobby::answer` the module's. In a frame with no news `update` returns nothing and nothing is
encoded. A trap in the lobby module ends online play with a message, and the game goes on.

![Online play in the browser: the garage, the queue, the match and its results](../assets/img/fate-60/lobby-module.jpg)

*Net duel in headless Chrome on a local store: the vehicle picker, the queue, the match and the results
with its drop, every row of them read through the lobby module.*

```mermaid
stateDiagram-v2
  [*] --> Idle
  Idle --> Queued: Play online, an activity, a vehicle (enqueue)
  Queued --> Idle: Cancel (dequeue)
  Queued --> Starting: ticket Starting
  Starting --> Ready: ticket Ready (address and token)
  Starting --> Failed: ticket None (the server never came up)
  Ready --> Playing: connected with the token
  Playing --> Reporting: the server closed the match
  Reporting --> Results: match_result
  Reporting --> Failed: no result in 60 s
  Results --> Idle: Continue
  Failed --> Idle: Continue
```

| Screen | What it shows | Where |
| --- | --- | --- |
| Title | **Play online**, when the client has a lobby (`--meta-url`, `--lobby`, `?meta=`) | `fate_ui::menu` |
| Play online | Each activity that reports a result, with its players and length (`Net duel · 2 to 2 players · 0:45`) | `Screen::Online` |
| Choose a vehicle | The garage roster (FATE-98) in Pick mode, with the store's vehicles: each card's class, condition, stats (top speed, handling, traction, durability) and mounts from its fitted items | `fate_ui::roster`, `Online::roster_view`, `garage::store::vehicle_loadout` |
| Queue | The time waited, players needed, the vehicle, and **Cancel** (Esc too) | `Screen::Queue` |
| Connecting | "Match found": the server starting, then the address it joins | `Screen::Connecting` |
| The match | The other vehicle has an objective cue: a marker, an edge arrow, and the hint line | `objective_cues::match_targets` |
| Results | Placement, score, role, rating change, and each drop with its tier, marked as it arrives in `my_items` | `Screen::Results`, `online::results_view` |

Cancel only works while queued: once the orchestrator has picked the players, the match goes ahead.
A match whose server never starts sends the player back to the title with a message.

**On the web** a match is a page load: when the queue finds one, the page reloads into the
networked match with its join token (`?join=…&tokenhex=…&lobby_match=…`), and when the server
closes the match it reloads back to the title with `?results=<match id>`, where the results screen
waits for the store's line. The other URL options (`meta=`, `db=`, `hash=`) are kept.

### On a local SpacetimeDB

```sh
tools/dev/spacetime.sh up           # SpacetimeDB 2.19 on 127.0.0.1:3010, the module published
tools/dev/spacetime.sh match-loop   # the match loop on the production build
```

`match-loop` runs `the_loop_on_spacetimedb` in `crates/server-activity/tests/match_loop.rs`: it
registers fresh orchestrator and activity keys, the orchestrator starts a real
`fate-server-activity` that delivers its own signed report (`--meta-url`, `--meta-db`), and two
`SpacetimeLobby` players queue, play the duel and read their results and drops. It is a step of
the `spacetime` CI job.

### The whole loop on one machine

`fate-tools dev-match` (`fate_tools::dev_match`) runs everything but the clients. It holds a memory
store with the game's rules and loot, serves the player calls on `--lobby` (127.0.0.1:7400), runs
the orchestrator with fixed dev keys and a dev certificate, and delivers the servers' spooled match
reports to the store. `--rival net_duel` adds a headless player who queues whenever someone else
waits. See [Play the whole loop](../guides/run-server.md#play-the-whole-loop).

```sh
cargo build --release -p fate-tools -p fate-server-activity -p fate-client-native
target/release/fate-tools dev-match --rival activity.net_duel
# It prints the lobby address and the certificate hash.
target/release/fate-client-native --menu --lobby 127.0.0.1:7400 --join-hash <hash> --join-token ada
```

`crates/server-activity/tests/match_loop.rs` is the same loop without a window: two players queue
for `activity.net_duel`, the orchestrator starts a real `fate-server-activity`, both join over
WebTransport and play the 45 s match, and each reads the result and sees the drops arrive. It takes
about a minute.

![The match loop from the title screen](../assets/net/match-loop.gif)

## Running one

```sh
openssl rand -hex 32 > orchestrator.key && chmod 600 orchestrator.key
fate-tools admin register-server --server-id 3 --role orchestrator --key orchestrator.key \
  --url $URL --db $DB          # as the database's publisher
fate-tools admin register-server --server-id 4 --role activity --key activity.key \
  --url $URL --db $DB
fate-tools orchestrator --server-id 3 --key orchestrator.key \
  --activity-server-id 4 --report-key activity.key --spool /var/lib/fate/reports \
  --host 203.0.113.7 --url $URL --db $DB
```

`--report-key` is the file with the secret key the activity servers sign their
[match reports](match-results.md) with. Each server it starts gets the file's path, never the key, and
the store's address, so it delivers its own report. Reports the store has not taken wait in `--spool`.
Without `--report-key` matches still run, but nobody gets their
drops, and the orchestrator warns about it.

`--min-players N` replaces every activity's `min_players`, for a session with a known number of people: with
12 testers and Brawl's own minimum of 8, the match would start with the first 8 and leave 4 behind. The
60 s limit on waiting still holds.

`--host` is the address players reach this machine at. Give the servers its TLS certificate with
`--cert cert.pem --cert-key key.pem`. Without one, each server makes its own, which no client trusts. For
development, `tools/dev/certs.sh` makes a pair and prints the hash that clients pin.

Each server listens for WebTransport on a free UDP port $p$ and for the WebSocket fallback on TCP port
$p + 1$. The ticket holds `host:p`. Open both ranges in the firewall. Its metrics are on
`127.0.0.1:p` over TCP, which only this machine can reach. The orchestrator runs
`fate-server-activity` from its own folder, or the one given with `--server-bin`. It keeps one core
free, so a machine with 8 cores runs up to 7 servers. Never commit a key.

!!! info "Differences from Plane (07b §7)"
    - **One orchestrator runs servers on its own machine only.** Choosing between machines is written
      and tested, but starting a server on another machine needs an agent there.
    - **The machine is chosen by servers running for its number of cores,** not by CPU load. Each
      server is given a whole core, so that is what runs out.
    - **The orchestrator registers the instance,** not the server. The activity server needs no key
      and no connection to the store to start.
    - **The token also names the team.**
    - **The token carries the whole vehicle,** not only its id, because the activity server has no
      connection to the store when a player joins.
    - **`match_queue` has no region.** There is one pool of machines.
    - **The clients run `fate-meta-spacetime`** (the dependency rules allow it since FATE-60): the
      player's own lobby is the SpacetimeDB SDK, as the servers' store is. The native client links it;
      the web client loads it as a second wasm module.
    - **The sign-in token is kept in a file** in the native client's save folder, not the OS keychain
      (ADR 0016's plan), and in `localStorage` on the web, not IndexedDB.
    - **`match_result` is a call, not a subscription**: the module has no view of a player's results.
      The results screen asks every 500 ms until the report is in.
    - **The web client's wasm budget is 7.2 MB gzip**, up from Phase 0's 6.8 MB, for the SpacetimeDB
      SDK the browser lobby needs. The SDK has since moved to the lobby module, which leaves 0.39 MB of
      it free ([the wasm diet](clients.md#fate-60-the-lobby-module)). 07b's ceiling is 8 MB brotli for
      the core wasm, and the deployed brotli size stays well under it.
    - **On the web a match is a page reload** with the join token in the URL (it is single-use and
      expires in 60 s), as the scene switches already are.
    - **The dev host delivers the reports from the servers' spool** (a server there has no store to
      send to), and counts a server as running for 3 s after it exits so the report lands before
      `close_match`.
