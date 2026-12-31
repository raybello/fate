# Transport

`fate-transport` (FATE-55, spec 07b §2) moves [fate-net](net-protocol.md)
datagrams and reliable events between clients and an activity server. It runs
on WebTransport over QUIC, falls back to a WebSocket, and offers an
in-process simulated pair for tests. The game loop talks to a `Transport` and
never blocks.

```rust
pub trait Transport {
    fn send_datagram(&self, bytes: &[u8]);   // unreliable, never blocks
    fn send_reliable(&self, e: &Event);      // in order
    fn poll(&mut self) -> Vec<Incoming>;     // Datagram, Event or Closed
    fn stats(&self) -> LinkStats;            // RTT, loss, jitter, bytes
}
```

| Implementation | Where | Notes |
| --- | --- | --- |
| `native::Server` | activity server, dev server | wtransport (quinn, TLS 1.3) on `/play`, tokio-tungstenite on `/play-ws`; one small tokio runtime |
| `native::NativeClient` | desktop client, bots, tests | WebTransport first, then the WebSocket after 3 s |
| `sim::SimTransport` | tests, headless runner | a pair over `fate_net::sim_link`: latency, jitter, loss |
| `web::WorkerTransport` | web client (wasm) | a module worker (`web/net-worker.js`) owns WebTransport or the WebSocket; two SharedArrayBuffer rings carry the bytes |

## Channels

```mermaid
flowchart LR
  subgraph wt["WebTransport session https://host:port/play"]
    dg["datagrams<br/>Input, Ping / Snapshot, OwnVehicleState, TimeSync"]
    bi["one bidirectional control stream<br/>client opens it with Join<br/>frames: u16 length + bincode Event"]
  end
  subgraph ws["WebSocket fallback ws://host:port/play-ws"]
    m0["binary message, byte 0 = 0<br/>then a datagram"]
    m1["binary message, byte 0 = 1<br/>then an Event"]
  end
```

- Datagrams carry the fate-net header (seq, ack, ack_bits) on both
  transports. The WebSocket delivers them in order and never loses one, but
  the protocol relies on neither, so nothing changes above the transport.
- The WebSocket listener speaks plain `ws://`. In production TLS ends at the
  proxy in front of the server (FATE-65). Browsers accept `ws://localhost`
  from a secure page.
- **Where a client connects** comes from the join flow, never from a host
  in the code: `endpoint::match_urls` builds the WebTransport and WebSocket
  URLs from the store's `host:port` and a `Route` (a WSS template such as
  `wss://fate-play.DOMAIN/m/{ws_port}/play-ws`, and whether to try
  WebTransport first). A hosted playtest puts the fallback behind a
  Cloudflare Tunnel and a local Caddy, with WebTransport off, since a tunnel
  carries no UDP: [ADR 0018](../adr/0018-playtest-public-access.md).
- The desktop client also connects to a `wss://` fallback: a tester off the
  host's network reaches a match only that way, through the playtest tunnel
  (FATE-67, ADR 0018), because a tunnel carries no UDP. It checks the
  proxy's certificate against the platform's roots, by rustls on ring as
  wtransport builds it, with no pinning and no switch to skip the check.
  `SSL_CERT_FILE` or `SSL_CERT_DIR` replace the roots, which is how a dev CA
  such as Caddy's `tls internal` root is trusted.
- A server that drops a client first waits, for at most 0.5 s, until the client
  has every event sent before it. Otherwise the `Kick` that says why could be
  lost with the connection.
- The desktop client also connects to a `wss://` fallback: a tester off the
  host's network reaches a match only that way, through the playtest tunnel
  (FATE-67, ADR 0018), because a tunnel carries no UDP. It checks the
  proxy's certificate against the platform's roots, by rustls on ring as
  wtransport builds it, with no pinning and no switch to skip the check.
  `SSL_CERT_FILE` or `SSL_CERT_DIR` replace the roots, which is how a dev CA
  such as Caddy's `tls internal` root is trusted.
- QUIC starts at 1,280 bytes of UDP payload, not quinn's 1,200, so a full
  1,200-byte fate-net datagram (plus about 35 bytes of QUIC and WebTransport
  framing) goes from the first packet. Path MTU discovery raises it from
  there.

## Connecting and falling back

```mermaid
sequenceDiagram
  participant C as Client
  participant S as Server
  C->>S: QUIC + TLS 1.3 handshake, pinned certificate hash in dev
  C->>S: CONNECT /play (WebTransport)
  C->>S: open control stream, Join
  Note over C,S: up to 3 s for all of the above
  alt WebTransport failed or timed out
    C->>S: WebSocket /play-ws, first message: Join
  end
  S-->>C: JoinAccepted, or Kick(VersionMismatch)
```

## Link stats

The HUD shows `LinkStats`, and warns when the RTT exceeds 200 ms.

| Field | Source |
| --- | --- |
| `rtt_ms` | WebTransport: quinn's smoothed RTT. WebSocket: a ping every second. Sim: twice the link latency. |
| `loss` | Over the last 256 seqs of the peer's datagrams, leaving out the newest 8, which may still be reordered |
| `jitter_ms` | RFC 3550 inter-arrival jitter: $J \leftarrow J + (\lvert D \rvert - J)/16$, where $D$ is the change between two consecutive arrival gaps |
| `wire_bytes_out` | WebTransport: UDP payload bytes sent, from quinn, so the overhead per datagram can be measured |

For example, at 30 Hz with arrivals alternating 4 ms early and on time, every
gap differs from the one before by 8 ms. $J$ climbs towards 8 ms, and a lost
datagram (a gap of 66 ms) adds a jump.

## Loopback numbers

From `cargo run --release -p fate-transport --example loopback_bench`: client
and server in one process on 127.0.0.1, M-series Mac, 1,200-byte datagrams.

| | WebTransport | WebSocket fallback | Budget (FATE-55) |
| --- | --- | --- | --- |
| Connect | 4 ms | 3,002 ms (3 s WebTransport timeout, then the switch) | 300 ms on LAN; 3.5 s for the switch |
| RTT, one in flight, p50 / p99 | 68 / 173 µs | 53 / 139 µs | |
| Throughput, 256 in flight | 39,700 datagrams/s (47.6 MB/s each way) | 124,000/s (149 MB/s) | |
| Overhead per datagram | 38.8 bytes (QUIC + WebTransport, acks included) | about 6 bytes (WebSocket header, channel byte) | 60 bytes |
| Lost of 20,000 | 0 | 0 | |

The loopback test (`crates/transport/tests/loopback.rs`) checks these in CI:

- 10,000 datagrams round trip over WebTransport, with matching counts;
- a 1,200-byte datagram gets through;
- RTT is under 50 ms and loss at most 1 %;
- overhead is 60 bytes or less;
- 200 events each way arrive in order;
- a kick closes the client;
- with nothing answering QUIC, the client is on the WebSocket within 3.5 s, and 10,000 datagrams round trip there;
- a wrong certificate hash or path is refused.

## Dev server and client

```sh
tools/dev/certs.sh   # once every 14 days: see the dev certificates guide
cargo run -p fate-transport --bin fate-dev-server -- \
  --cert tools/dev/certs/cert.pem --key tools/dev/certs/key.pem
cargo run -p fate-transport --bin fate-dev-client -- --hash <SHA-256 it printed>
```

`fate-dev-server` runs the whole protocol at 60 Hz over the synthetic
30-vehicle match: it checks each `Join` (`Kick(VersionMismatch)` on a
mismatch), answers pings with `TimeSync`, queues inputs, and sends each client
its own snapshots. The activity server (FATE-56) keeps that loop and swaps
the synthetic world for its replicated view. `fate-dev-client` joins, sends
inputs at 60 Hz and pings once a second, and prints what it holds:

```text
connected over WebTransport in 13 ms
WebTransport: 149 snapshots, 30 entities held, ping 16.1 ms, transport rtt 1.0 ms, loss 0.0 %, in 162 KB
```

Through a TLS front, as a tunnel tester connects, `--ws-url` skips
WebTransport and names the fallback. Against a local Caddy with the playtest
Caddyfile and `tls internal` (FATE-67):

```sh
SSL_CERT_FILE=<caddy data>/pki/authorities/local/root.crt \
  fate-dev-client --ws-url wss://localhost:18443/m/40434/play-ws
```

| Roots | Result |
| --- | --- |
| Caddy's local root in `SSL_CERT_FILE` | `connected over WebSocket in 10 ms`, then `JoinAccepted` |
| the platform's only | `invalid peer certificate: UnknownIssuer` |
| the right CA, URL host `127.0.0.1` (certificate for `localhost`) | refused: the name does not match (`tests/wss.rs`) |

The ping includes the server's tick wait, up to 16.7 ms, because the
answer goes out on the next tick.

## In the browser

```mermaid
flowchart LR
  subgraph main["main thread (wasm)"]
    game["game loop"] -->|"send_datagram, send_reliable"| outR[("outbound ring")]
    inR[("inbound ring")] -->|"poll: every record that arrived"| game
  end
  subgraph worker["net-worker.js (module worker)"]
    pump["pump: Atomics.waitAsync on the outbound head"] --> wt["WebTransport<br/>datagrams + control stream"]
    wt --> push["push records"]
    ws["WebSocket fallback"] --> push
    pump --> ws
  end
  outR --> pump
  push --> inR
```

- The rings (`ring.rs` and its twin `web/ring.js`) are single-producer,
  single-consumer byte rings in a SharedArrayBuffer. A record is a u32 word,
  `kind << 24 | length`, then the payload padded to 4 bytes. Kinds: 0 is a
  datagram, 1 the bytes of an event, 2 a status message (JSON: connected,
  fallback, closed, rtt). The writer stores the new head with
  `Atomics.store` and wakes the reader with `Atomics.notify`. A full ring
  drops the record and counts it.
- The worker uses the browser's WebTransport API directly. web-sys's
  bindings would need `--cfg web_sys_unstable_apis` for the whole wasm
  build. Datagram writers come from `datagrams.createWritable()` where the
  browser has it (Safari 26 has only that), or else `datagrams.writable`.
- SharedArrayBuffer needs a cross-origin isolated page (COOP and COEP),
  which the game page is (07b §11). `WorkerTransport::start` refuses to run
  on a page that is not.

### Browser results

`scripts/transport-web.mjs` drives the wasm probe (`examples/web_probe.rs`,
`web/probe.html`) against `fate-dev-server`. The workflow `web-transport.yml`
runs it in headless Chrome on changes to the protocol or the transport.

| Browser | Case | Transport | Connect | Snapshots in about 2 s | Entities held |
| --- | --- | --- | --- | --- | --- |
| Chromium (headless shell), macOS | pinned hash | WebTransport | 26 ms | 65 | 30 |
| | WebTransport hidden | WebSocket | 5 ms | 60 | 30 |
| | QUIC never answers | WebSocket | 3,009 ms | 61 | 30 |
| Safari 26.6.2, macOS, by hand | pinned hash | WebTransport | 41 ms | 249 (over 8 s) | 30 |
| Firefox | | | | not installed here: still to check | |

Safari runs WebTransport with `serverCertificateHashes`, but it reports no
`getStats` RTT, so the client takes the RTT from its own pings there.


### Mixed match (FATE-67)

`scripts/mixed-match.mjs` puts desktop and browser players in one real match. One
`fate-server-activity --listen` hosts `activity.yard_skirmish`. The desktop players are
`fate-dev-client --token desktop-N --summary`. The browser players are the probe page with
`token=browser-N`, and the first few have `nowt=1`, so they join over the WebSocket. Players stay
for 60 s. The script reads each player's snapshot rate, and the server's tick rate from its
`/metrics` (`fate_tick_seconds_count`). The `mixed match` job in `web-transport.yml` runs it.

| Players (desktop + browser, WSS) | Snapshots per player | Server tick | Connected | Server out | Per player |
| --- | --- | --- | --- | --- | --- |
| 6 + 6 (2) | 29.99 to 30 Hz | 59.99 Hz | 12 | 22.5 KB/s | 1.87 KB/s |
| 15 + 15 (3), `FATE_GATE_FULL=1` | 29.98 to 30 Hz | 59.99 Hz | 30 | 196.5 KB/s | 6.55 KB/s |

Bytes out come from the server's `fate_bytes_out_total`. The script fails if the bytes per player,
times 30, pass 07b's 1.2 MB/s an instance. Each player costs more when more vehicles move: in the
6 + 6 run, the 18 unclaimed vehicles stay parked and their records barely change. These players
drive with little contact, so 0.2 MB/s at 30 is a light case. The synthetic worst case of
`net_bench` (every vehicle changing every snapshot, 1,087 B at 30 Hz) is about 0.98 MB/s.

Local runs, M1 Pro, release.
