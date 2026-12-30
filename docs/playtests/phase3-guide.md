# Phase 3 playtest: Brawl and Quarry Rush

The 12-human playtest of both activities (FATE-67, gate row 7). Testers need only the first half of this page. [Hosting a session](#hosting-a-session) is for the one person who runs the servers. Notes from each session go in this folder, from the [template](TEMPLATE.md).

```mermaid
flowchart LR
    H[Host runs<br/>playtest-host.sh up] -->|join.txt| T[12 testers<br/>start the game]
    T --> Q[Play online<br/>pick an activity and a vehicle]
    Q --> B[Scrapyard Brawl<br/>10 min]
    Q --> R[Quarry Rush<br/>12 min]
    B --> F[Form: 2 minutes<br/>after each match]
    R --> F
    F --> N[Notes from the template]
    H -->|playtest-host.sh down| N
```

!!! warning "Before the first session"
    Not everything a session needs is on `main` yet. Both the servers and the testers' build must contain:

    | Needed | Branch |
    | --- | --- |
    | **Play online** on the real store (`--meta-url`, `?meta=`) | `fate-60-meta-direct` |
    | `fate-tools orchestrator --min-players`, and the server's summary after a match | `fate-60-join-tokens` |
    | Scrapyard Brawl, with each player's kills, damage and holds in that summary | `fate-62-scrapyard-brawl` |
    | Quarry Rush for people and bots on the server | #257 |
    | A `results:` section in `data/activities/quarry_rush.ron` | nobody has it yet |
    | Browser testers through the tunnel: the clients read `ws_url=` and `wt=0` ([ADR 0018](../adr/0018-playtest-public-access.md)) | the follow-up after #240 and `fate-60-meta-direct` |

    Without the last one, Quarry Rush does not appear under **Play online**, because the list only shows activities that report a result.

## Get the game

Everyone must run **the same build as the host**; a different one is refused when it connects. The host's message names the build.

=== "macOS"
    Download `fate-playtest-macos.zip` from the **playtest-…** pre-release the host names on the [releases page](https://github.com/raybello/fate/releases), and unzip it. The first time, right-click **Fate.app** and choose **Open**, then Open again. Quit it, and start it from Terminal with the options from the host's message:

    ```sh
    Fate.app/Contents/MacOS/Fate --menu --meta-url … --join-token NAME
    ```

=== "Windows"
    Download `fate-playtest-windows.zip` from the same place and unzip it. Open a terminal in the folder and start it with the options from the host's message:

    ```bat
    "Play Fate.bat" --menu --meta-url … --join-token NAME
    ```

    If SmartScreen warns, choose **More info**, then **Run anyway**.

=== "Linux"
    Download `fate-playtest-linux.tar.gz` from the same place, unpack it, and start it with the options from the host's message. It needs Vulkan drivers and libudev.

    ```sh
    ./play.sh --menu --meta-url … --join-token NAME
    ```

=== "Browser"
    Only if the host's message has a browser link. Use a recent Chrome or Edge, and open the whole link: it is <https://fate.raymondbello11.workers.dev/play/> with the session's address on the end. The page without that ending is the solo game, with no **Play online**.

    The page is always the newest `main`, so it only matches a host who runs the newest `main` too.

    A link that starts `…?menu=title&meta=https%3A%2F%2Ffate-store.` works from anywhere. With any other link you must be on the host's network: if Chrome asks to let the page **access other devices on your local network**, choose **Allow**.

**Your name.** Put your own in place of `NAME`: 3 to 20 characters. There is no password. The first start makes a new player and saves its sign-in on your machine, so if you restart during the session you are the same player. Every session starts with an empty garage store: drops do not carry over to the next one.

## Play a match

1. On the title, choose **Play online**.
2. Choose **Scrapyard Brawl** or **Quarry Rush**, whichever the host calls. Everyone picks the same one.
3. Choose a vehicle. Brawl only takes one with a weapon.
4. Wait in the queue. The match starts when everyone is in, or after 60 seconds with whoever is there. To leave, choose **Cancel**; closing the game leaves you in the queue, and the match starts with an empty seat.
5. Play to the end, and look at the results: placement, contribution and drops.
6. Fill in the [form](#tell-us) before the next match.

If you drop out, you have 30 seconds to get back to the same place in the match.

!!! note "Your own vehicle is not the one you drive yet"
    Everyone drives a stock pickup in this build. In Brawl, the vehicle you **chose** is still the one at stake: if you are wrecked, it is wrecked for good, and comes back as parts.

Driving, camera and the other controls are on [Playtest](../guides/playtest.md#controls).

## What to try

Play each activity at least twice, with a different job the second time.

=== "Scrapyard Brawl"
    Six against six. A wreck is a point for your team; first to 50, or most after 10 minutes. You come back 5 seconds after being wrecked.

    | Play as | Do this | We want to know |
    | --- | --- | --- |
    | **Striker** | Hunt, and finish vehicles off | Does it feel fair to be wrecked? Who did it? |
    | **Breaker** | Shoot engines and wheels, and leave the kill to others | Do assists feel worth it? |
    | **Holder** | Stay in the middle zone. A team alone there for 15 s earns a hold | Is holding worth it, or too good? |

    Two players of each team take each style, and say which in the form.

=== "Quarry Rush"
    Everyone against the clock: mine ore in the pit and deliver it to the refinery in 12 minutes, while Hollow drones come over the rim.

    | Play as | Do this | We want to know |
    | --- | --- | --- |
    | **Digger** | Stop on ore in the pit and hold **E** | Is it clear where to dig, and when you are full? |
    | **Hauler** | Stop beside a pile to load, and drive it to the refinery | Is there always something to carry? |
    | **Guard** | Shoot drones near the others | Is there enough to shoot between waves? |

    Four players take each role. The game decides your role from what you did most.

**In both:** drive into each other at speed, shoot at long range, and watch other players' vehicles closely. Once in the session, one player at a time closes the game mid-match and starts it again within 30 seconds.

## Tell us

Copy this form, fill it in after **each match**, and send it to the host.

```text
Name:
Activity and match time:
I played as:        striker / breaker / holder / digger / hauler / guard
Machine:            system, graphics card, desktop or browser, wifi or cable

Crashes:            none / what you were doing, and what it said
Desync:             none / someone jumped, a hit did not count, I snapped back (when?)
Frame drops:        none / a few / constant (when? what was on screen?)
Fun:                1 2 3 4 5
My role was worth it: 1 2 3 4 5   (did you earn what you deserved?)
Best moment:
Worst moment:
Anything else:
```

Three words, so that everyone means the same thing:

| Word | What you see | Usual cause |
| --- | --- | --- |
| **Frame drop** | The whole picture stutters | Your machine |
| **Desync** | The picture is smooth, but vehicles jump, or yours snaps back | The network or the server |
| **Crash** | The window closes, or a message says you were disconnected | Tell us the message |

On the desktop, **F8** also saves a note with a screenshot. Its folder is under [Send feedback](../guides/playtest.md#send-feedback); send it with the form.

## Hosting a session

One machine runs everything: the store, the orchestrator, and one server process for each match.

```mermaid
flowchart LR
    subgraph host[Host machine]
        S[(SpacetimeDB<br/>TCP 3012)]
        O[Orchestrator]
        A1[Match server<br/>UDP p, TCP p+1]
        O -->|claims matches| S
        O -->|starts, up to cores − 1| A1
        A1 -->|signed report| S
    end
    P[Testers] -->|sign in, queue| S
    P -->|play| A1
    host --> D[Session folder<br/>logs, replays, reports]
```

### Start

```sh
scripts/playtest-host.sh up                        # 12 players a match, on the local network
scripts/playtest-host.sh up --host 100.64.0.7      # testers come in over a VPN
```

The first run builds the servers and takes a while; do it the day before. It ends by printing the message for the testers, which is also in the session folder as `join.txt`.

| Option | What it does |
| --- | --- |
| `--host ADDR` | The address testers reach this machine at. Default: its address on the local network |
| `--players N` | How many a match waits for, before the 60 s limit (default 12) |
| `--web-store URL` | An `https://` address that leads to the store on port 3012; adds a browser link |
| `--public DOMAIN` | Browser testers from anywhere: starts Caddy and the playtest tunnel, and puts `https://fate-store.DOMAIN` and `wss://fate-play.DOMAIN` in the link ([below](#browser-testers-over-the-internet)). `--public localhost` is the local stand-in, with no tunnel |
| `--tunnel ID` | The playtest tunnel's id, if `FATE_TUNNEL_ID` is not set |
| `--bin-dir DIR` | Use servers that are already built |

Without `--players`, 12 testers would be split: Brawl's own minimum is 8, so the first 8 would start and the other 4 would wait.

!!! warning "The network"
    - **Desktop testers outside your network need a VPN** (Tailscale, for example), and `--host` with your address on it. Browser testers can use [the tunnel](#browser-testers-over-the-internet) instead. Match servers use any free port, over UDP and TCP, so there is no short list to forward.
    - **Never forward port 3012 to the internet.** The store there is plain HTTP and lets anybody make an account.
    - **The firewall** must let `spacetimedb-standalone` and `fate-server-activity` accept connections. macOS asks the first time.

### Browser testers over the internet

The web page is public `https://`, so it can reach neither a plain `http://` store nor a machine on your network. `--public` puts both behind public TLS names: the playtest's own Cloudflare Tunnel carries `fate-store.DOMAIN` and `fate-play.DOMAIN` to a Caddy on this machine, which sends them to the store and to each match's WebSocket. A tunnel carries no UDP, so browser testers play over the WSS fallback, not WebTransport: a few ms more, and a stall when a packet is lost. Desktop testers on your network still use WebTransport. The choice and its costs are in [ADR 0018](../adr/0018-playtest-public-access.md).

```mermaid
flowchart LR
    B[Browser tester] -->|https / wss| CF[Cloudflare] -->|playtest tunnel| C[Caddy<br/>127.0.0.1:8088]
    C -->|fate-store.DOMAIN| S[(store :3012)]
    C -->|fate-play.DOMAIN/m/port| A[match server<br/>its WebSocket port]
    D[Desktop tester, LAN] -->|WebTransport| A
```

**Once, by the owner.** Replace `DOMAIN` with a domain on the Cloudflare account. This makes a new tunnel. It does not touch the Plane tunnel, its config file or its process:

```sh
brew install caddy
ls ~/.cloudflared/cert.pem || cloudflared tunnel login   # the account login, if this machine has none yet
cloudflared tunnel create fate-playtest                 # prints the tunnel's id and writes ~/.cloudflared/<id>.json
cloudflared tunnel route dns fate-playtest fate-store.DOMAIN
cloudflared tunnel route dns fate-playtest fate-play.DOMAIN
```

**Each session:**

```sh
export FATE_TUNNEL_ID=<id>                 # from `cloudflared tunnel list`
scripts/playtest-host.sh up --public DOMAIN
```

It prints the two public addresses and a browser link with them in it, checks that `https://fate-store.DOMAIN/v1/ping` answers through the tunnel, and stops the tunnel and Caddy at `down`. To check the path from the real web page, in a fresh browser profile, with a match running (its WebSocket port is in `logs/match-*.log`):

```sh
node scripts/playtest-access-probe.mjs --store https://fate-store.DOMAIN --ws wss://fate-play.DOMAIN/m/<port>/play-ws
``` The tunnel's config is written to `.host/cloudflared.yml` from `tools/playtest/cloudflared.yml`, and Caddy runs `tools/playtest/Caddyfile`.

!!! warning "The store is on the internet while the tunnel runs"
    Caddy lets through only what a player's client calls: a sign-in token and one WebSocket to the session's database. Publishing, SQL and any other database get 403. The match route takes only WebSocket upgrades to the servers' random ports (32768 to 65535). Anyone with the link can still make an account and queue, so send `join.txt` only to the testers. The store is wiped each session.

**Before the session, try it yourself** with `scripts/playtest-host.sh up --public localhost`: the same Caddy, with its own dev CA on `https://fate-store.localhost:8443`, and no tunnel. Chrome asks for local network access from the web page then, because `*.localhost` is this machine.

**Desktop testers outside your network** still need a VPN for now. The desktop transport can reach a match over `wss://` through the tunnel, with the certificate checked (#265; `fate-dev-client --ws-url` tries it), but the desktop join does not take the tunnel's address until the `match_urls` follow-up (`fate-67-join-urls`) lands (ADR 0018, follow-ups).

### During the session

```sh
scripts/playtest-host.sh status    # what is running, the matches, and the message again
```

| Time | What |
| --- | --- |
| 0:00 | Everyone starts the game and reaches **Play online** |
| 0:10 | Brawl 1, then the form |
| 0:25 | Brawl 2 with other styles, then the form |
| 0:40 | Quarry Rush 1, then the form |
| 0:57 | Quarry Rush 2 with other roles, then the form |
| 1:15 | Talk: the best and worst moment of each activity |

!!! note "Check the queue before each match"
    In one of four trial runs with two scripted clients, one of them signed in but never queued, and the match started without it after 60 s. Ask everyone to say when they see the queue screen. Anyone who does not should go back to the title and choose **Play online** again.

The gate asks for one completed match of **each** activity with 12 or more people. If someone cannot get in, play on, but the match does not count.

### Finish

Ask everyone to quit the game first: this build closes with an error when the store goes away, which would look like a crash.

```sh
scripts/playtest-host.sh down
```

It refuses while a match is running, because stopping one loses its replay and its report (`--force` does it anyway). Then everything is in `~/fate-playtests/<date-time>/`:

| In the folder | What |
| --- | --- |
| `session.txt`, `join.txt` | The build, the machine, the times, and the testers' message |
| `balance.md`, `players.csv` | The tables the [template](TEMPLATE.md) asks for; one row per player and match |
| `reports/match-N.json` | The server's own numbers: ticks, packets, scores |
| `replays/match-N.fatereplay` and `.hashes` | The match, to play again with the same build |
| `logs/` | The store, the orchestrator, each match, and each tick's time |
| `accounts.txt` | Which account number is whose name |
| `spool/` | Reports the store never took; normally empty |
| `feedback/` | Empty: put the testers' forms and F8 folders here |

There are no keys in it, so it can be shared with the team; it does have the names testers chose. The keys and the store are in `~/fate-playtests/.host/`. Never share that one.

Then copy [the template](TEMPLATE.md) to `docs/playtests/<date>-<activity>.md` and fill it in.

!!! info "Not the same as the dev stack in Docker"
    The containers of #247 are for developers: they publish no match ports, name `localhost` as the address, keep the store in memory, and run the test build of its module. A playtest needs people to reach it, and accounts that last, so this script runs the same programs directly, with the production module. The store is emptied when a session starts; otherwise players still queued when the last one ended would be drafted into its first match.
