# Matchmaking

FATE-60 (07b §7). A player queues with one vehicle; the orchestrator picks the players of a match,
starts an [activity server](server-activity.md) for them and hands each a signed join token.

!!! abstract "Status"
    A queued player gets a server, joins it with the token over WebTransport, plays, and has the
    vehicle back when the match closes. A test does all of it with two headless clients. The client
    has no queue screen yet, so players join by address (see
    [Play a networked match](../guides/run-server.md#play-a-networked-match)).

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
    - **The vehicle in the token is not spawned yet.** Every slot still has the scene's own vehicle,
      until the activities get loadouts (FATE-62, FATE-63).
    - **`match_queue` has no region.** There is one pool of machines.
