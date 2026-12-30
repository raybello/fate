# Matchmaking

FATE-60 (07b §7). A player queues with one vehicle; the orchestrator picks the players of a match,
starts an [activity server](server-activity.md) for them and hands each a signed join token.

!!! abstract "Status"
    The queue, the orchestrator and the token check work. No player can use a token yet: the activity
    server is not on the transport (FATE-55) yet, and the client has no queue screen.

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
  O->>S: start --match-id --players --orchestrator-key
  S-->>O: answers on its port
  O->>M: register_instance(server id, address, one token per player)
  M-->>C: my_ticket: address and token
  C->>S: connect with the token (not wired yet)
  S->>S: check the signature, match and expiry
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

## Running one

```sh
openssl rand -hex 32 > orchestrator.key && chmod 600 orchestrator.key
fate-tools admin register-server --server-id 3 --role orchestrator --key orchestrator.key \
  --url $URL --db $DB          # as the database's publisher
fate-tools orchestrator --server-id 3 --key orchestrator.key --host 203.0.113.7 --url $URL --db $DB
```

`--host` is the address players reach this machine at. The orchestrator runs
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
