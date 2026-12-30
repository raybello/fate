# 0017: Public access for hosted playtests

- **Status:** Proposed
- **Date:** 2026-12-30
- **Deciders:** Tiny (lead); the owner for the tunnel and its DNS names
- **Plane:** FATE-67 (gate rows 1, 6 and 7)

## Context

The 12-human playtest (gate row 7) needs testers on other machines, on desktop and in the browser, to sign in, queue and play a match hosted on the owner's machine. The web build is the Cloudflare Worker at <https://fate.raymondbello11.workers.dev/play/>: a public `https://` page, cross-origin isolated ([ADR 0014](0014-web-hosting.md)).

The dry run's browser testers could not reach anything. Probing that page from Chrome 159 on the host's network (evidence below) shows the cause:

- **Local Network Access.** A public page reaches no private or loopback address, `https` included, unless the tester allows Chrome's "devices on your local network" prompt. Once it is allowed, Chrome lets the page reach a plain `http://` store and `ws://` match too.
- **Mixed content.** Without that permission, and in browsers that have no such prompt (Safari, Firefox), an `https` page opens no `http://` or `ws://` connection.
- **Testers outside the host's network** cannot reach its UDP or TCP ports at all. Match servers take any free port, so there is no short list to forward.
- **WebTransport** needs a certificate the browser trusts, or a pinned `serverCertificateHashes` (a self-signed certificate of 14 days or less, which `playtest-host.sh` makes each session).

## Options

```mermaid
flowchart LR
    subgraph a["(a) Cloudflare Tunnel"]
        Ba[Browser] -->|wss / https| CF[Cloudflare edge] --> CD[cloudflared] --> Ca[Caddy<br/>127.0.0.1:8088] --> Sa[store, match ws]
    end
    subgraph b["(b) Caddy + Let's Encrypt"]
        Bb[Browser] -->|wss / https<br/>open TCP 443| Cb[Caddy] --> Sb[store, match ws]
        Bb -.->|WebTransport, UDP<br/>needs open ports| Sb
    end
    subgraph c["(c) LAN only"]
        Bc[Browser on the LAN] -->|allow local network<br/>or a dev CA| Sc[store, match]
    end
```

| Option | For | Against |
| --- | --- | --- |
| **(a) Cloudflare Tunnel** to a local Caddy, on `fate-store.DOMAIN` and `fate-play.DOMAIN` | No open port and no router change: cloudflared already runs on the Mac Pro for Plane. Cloudflare holds the certificate. Public names, so no Local Network Access prompt. Works for testers anywhere. | **No WebTransport**: a tunnel carries HTTP and WebSocket, not UDP, so browsers play on the WSS fallback (costs below). Needs the owner to create a tunnel and two DNS names once. The store is on the internet while a session runs. |
| **(b) Caddy with Let's Encrypt** on a machine with a public port | A real certificate, so WebTransport works without pinning (the orchestrator's `--cert` takes it), and WSS for the rest | Needs TCP 443 forwarded and, for WebTransport, a UDP range forwarded to the host. The servers' ports are random today, so it is the whole range until the orchestrator gets a fixed port range. The certificate has to be renewed. The machine's address is public. |
| **(c) LAN only**, with dev certificates | No accounts, nothing public. In Chrome, a tester who allows the local network prompt needs no certificate at all, and gets WebTransport with the pinned hash | Only testers on the host's network (or a VPN). Safari and Firefox need a dev CA installed on every tester's machine. The prompt has to be explained to each tester. |

## Decision

**(a)**: the playtest's own Cloudflare Tunnel, separate from Plane's, into a local Caddy that routes `fate-store.DOMAIN` to the store and `fate-play.DOMAIN/m/<port>/play-ws` to that match's WebSocket listener. `scripts/playtest-host.sh up --public DOMAIN` starts both and puts the addresses in the join link. Desktop testers on the host's network keep WebTransport to `--host`. The local network path of (c) stays available for Chrome testers on the LAN.

The join flow carries the addresses, and the code names no host:

| Join flow | Web page | Desktop | Tunnel value |
| --- | --- | --- | --- |
| Store | `meta=` | `--meta-url` | `https://fate-store.DOMAIN` |
| Match fallback (template) | `ws_url=` | `--join-ws-url` | `wss://fate-play.DOMAIN/m/{ws_port}/play-ws` |
| Try WebTransport first | `wt=0` turns it off | `--join-wt off` | off: there is no UDP through the tunnel |

`fate_transport::endpoint::match_urls` turns the store's `host:port` and that route into the two URLs. Its placeholders are `{host}`, `{port}` and `{ws_port}`.

### What the WSS fallback costs

| Cost | Size | Why |
| --- | --- | --- |
| Extra round trip | About 5 to 30 ms, expected: tester → nearest Cloudflare site → the site the tunnel is connected to → cloudflared → Caddy → server | Not measured: measuring it needs the owner's tunnel. The playtest notes record each tester's RTT from the HUD |
| Head-of-line blocking | Under 2 % loss, a lost TCP segment holds up every later snapshot until it is resent, at least one RTT and often 200 ms or more. WebTransport datagrams drop one snapshot instead | TCP keeps order, and the fallback rides it |
| Join time | none: `wt=0` skips the 3 s WebTransport timeout. Without it a remote browser would wait 3 s, and could get a local network prompt for the host's private address | |
| The gate's mix | Gate row 1's test forces **3 of 15** browsers to WSS. In a tunnelled playtest **all** browsers are on WSS, a harder mix than the gate's. WebTransport in the browser is proved by the CI mixed-match test (#259) and by LAN testers, not by remote ones | |

## Consequences

- The owner runs the one-off commands in the [guide](../playtests/phase3-guide.md#browser-testers-over-the-internet): a tunnel, two DNS names, Caddy installed. Nothing touches the Plane tunnel, its config or its process. The playtest tunnel has its own config file in the session's `.host/` and stops at `down`.
- **The store is public while a session runs.** Caddy passes only what a client calls (`/v1/ping`, `/v1/identity`, `/v1/identity/websocket-token`, and the session database's `subscribe`). Publishing a module, SQL and every other database get 403. Anyone with the link can still make an account and queue, so the link stays in `join.txt`. The store is wiped each session.
- **The match route** passes only WebSocket upgrades to ports 32768 to 65535, where the servers' random ports come from (macOS uses 49152 up, Linux 32768 up). It cannot reach the store, Plane or another service on a fixed low port.
- **Follow-ups:**
    - Switch the clients to `match_urls` and parse `ws_url=` / `wt=` and `--join-ws-url` / `--join-wt` (two lines a client). The callers are on #240 and `fate-60-meta-direct`, so this lands after them.
    - **Desktop testers over the internet** need `wss://` in the native client: tokio-tungstenite's rustls feature, with one rustls crypto provider shared with wtransport. Until then they join over a VPN, as the guide says.
    - A fixed port range for the orchestrator's servers would narrow Caddy's route and make (b) possible.

## Evidence

Local stand-in, 2026-12-30, on the Mac Pro: Caddy 2.11.9 with its own dev CA (`--public localhost`, the stand-in for the tunnel), SpacetimeDB 2.19.0 standalone, `fate-dev-server` as the match (WebTransport UDP 50000, WebSocket 50001). The browser was a second, empty Chrome for Testing 159 profile (headless shell). It trusted only Caddy's CA, by `--ignore-certificate-errors-spki-list`, and loaded the **live Worker page**.

| From the live page (`crossOriginIsolated: true`) | No local network permission | Permission allowed |
| --- | --- | --- |
| `http://10.0.0.72:3999/v1/ping` (store over the LAN, before) | blocked (`ERR_BLOCKED_BY_LOCAL_NETWORK_ACCESS_CHECKS`, mixed content) | 200 |
| `ws://10.0.0.72:50001/play-ws` (match over the LAN, before) | blocked | open, 5 ms |
| `https://fate-store.localhost:8443/v1/ping` (through Caddy) | blocked: `*.localhost` is loopback, so this is the same check | 200 |
| `wss://fate-play.localhost:8443/m/50001/play-ws` (through Caddy) | blocked, same check | open, 9 ms; the server logs the connection over WebSocket |

A tunnel's names are public, so they are not subject to the local network check. The stand-in's `*.localhost` names are, which is why its rows needed the permission.

On an isolated `https://page.localhost` page (a local origin, which Chrome does not block): store through Caddy 200, match through Caddy open in 14 ms, and a match address outside the port range refused with 404.

The routes, by `curl` against the script's Caddy:

| Request | Answer |
| --- | --- |
| `GET /v1/ping`, `POST /v1/identity` | 200 (passed) |
| `GET /v1/database/fate-meta/subscribe` | 426 from the store (passed; it wants the upgrade) |
| `POST /v1/database`, `POST /v1/database/fate-meta/sql`, another database, `subscribe/../sql` | 403 |
| `/m/3999`, `/m/32767`, `/m/65536` (upgrade) | 404 |
| `/m/50001` (upgrade) | 101 |
| `/m/50001` without the upgrade headers | 404 |
| Tunnel mode (`http://` on 127.0.0.1:8088, `Host: fate-play.example.com`, as cloudflared forwards it) | 101; store 200 |

The rendered `cloudflared.yml` passes `cloudflared tunnel ingress validate`, and `ingress rule` sends both names to Caddy and anything else to 404. Nothing ran against Cloudflare.

**Not tested:** the real tunnel (it needs the owner), and the game client's own join through it: the network join is not on main yet (#240, `fate-60-meta-direct`).
