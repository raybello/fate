# 0014: Web hosting and cross-origin isolation

- **Status:** Accepted (B in effect since FATE-65's Cloudflare move, with A as the fallback)
- **Date:** 2026-12-29
- **Deciders:** Tiny (lead); the account question goes to the owner
- **Plane:** FATE-65; spec 07b §11

## Context

The web build needs cross-origin isolation: `Cross-Origin-Opener-Policy:
same-origin` and `Cross-Origin-Embedder-Policy: require-corp`. Without them
the browser hides `SharedArrayBuffer`, so neither the threaded build
([ADR 0003](0003-web-threads.md)) nor the browser network worker's rings
(FATE-55, PR 221) can run. Spec 07b §11
asks for a static host that can set headers (Cloudflare Pages or our own
Caddy, the cheaper one), brotli precompression, long cache headers on hashed
files, every asset from our own origin, and the menu before the full
download: core wasm 8 MB or less after brotli, cold load to the menu in 5 s
or less on 50 Mbps.

The build is hosted today at <https://raybello.github.io/fate/play/> on
GitHub Pages (FATE-116). Pages cannot set headers. It compresses with gzip
itself and sends `Cache-Control: max-age=600` on everything. FATE-116 added a
service worker, `coi-sw.js`, that re-serves each response with the headers.

## Options

| Option | For | Against |
| --- | --- | --- |
| A. GitHub Pages plus the service worker (today) | Free, no new account, deploys with the docs. Isolated in Chrome and Safari (measured below). | The first visit loads twice (one reload once the worker is active). gzip only: the wasm is 6.83 MB as Pages sends it, against 4.65 MB brotli. No control of cache headers. Isolation depends on service workers, which some private modes turn off. |
| B. Cloudflare Pages with a `_headers` file | Free plan. Headers from a file in the repo (`tools/deploy/web/_headers`), so the first load is isolated and never reloads. Brotli at the edge. Cache headers per path. Can deploy from GitHub Actions. | **Needs a Cloudflare account** (free) and an API token in the repo's secrets. A new public host. Files are capped at 25 MiB each: the raw wasm is 19.3 MiB, so that leaves 5.7 MiB of headroom. |
| C. Our own Caddy | Full control. Serves precompressed `.br` files. Can share an origin with the activity servers and their Let's Encrypt certificates. | A server to run and pay for (about $5 a month for the smallest VM), with uptime, TLS renewals and DDoS left to us. Phase 3's servers are not running in public yet. |

## Decision

!!! note "Update: the move to Cloudflare (Workers static assets)"
    The owner set up Cloudflare (2026-12-29) as a Worker named `fate` on
    their workers.dev subdomain, rather than a Pages project. `docs.yml` now
    deploys the site to it on every push to `main`, with `wrangler deploy` and
    `tools/deploy/web/wrangler.toml`: an assets-only Worker serving `site/`,
    with `tools/deploy/web/_headers` at the assets root. Workers static
    assets read `_headers` as Pages does. The headers cover `/play/` only:
    the docs pages load KaTeX and Vega from a CDN, which `require-corp` would
    block. The address is <https://fate.raymondbello11.workers.dev/play/>.
    `cloudflare isolation` checks it in headless Chrome after each deploy,
    isolated with no reload. GitHub Pages and the service worker stay as the
    fallback.

!!! note "Update: static assets ignore range requests (2026-12-30)"
    The live Worker answers a `Range` request with 200 and the whole file, and
    caps files at 25 MiB. GitHub Pages answers 206. A Worker script could cut
    ranges, but every asset request would then run it and count against the
    account's request quota. Instead `fate.pak` is split for the web into
    content-hashed volumes of about 256 KB, which the client reads whole on
    Cloudflare and by range on Pages
    ([asset pack](../specs/asset-pack.md)).

!!! warning "Differences from Plane (07b §11)"
    - **The web pack is an index plus content-hashed volumes of about
      256 KB,** where Plane asks for one `fate.pak` read by range requests.
      The client sends range requests only to a host that supports them. The
      desktop packages carry the single-file pack. Approved by Tiny,
      2026-12-30.

**Proposed: B, Cloudflare Pages, once the owner approves a Cloudflare
account. Until then, A stays.** A is not a stopgap that needs replacing in a
hurry: it is isolated today, and the test below keeps it that way.

- A's page code is fixed here. `coi.js` now waits for the worker to be
  active before its one reload. The FATE-116 code reloaded as soon as
  `register()` resolved, so the reloaded page was sometimes still
  uncontrolled, and the one-reload guard then let it run without isolation:
  2 of 37 cold visits measured (1 of 11 against the live site, 1 of 26 local).
- With a host that sends the headers (B or C), `coi.js` sees the page
  already isolated and does nothing. The same build serves all three hosts.
- C stays the option for the dev stack (docker-compose with Caddy, FATE-65's
  server part) and for a later single origin with the servers.
- COEP stays `require-corp`, not `credentialless`. Every asset is
  same-origin (spec 07b §11), and Safari does not support `credentialless`.
  WebTransport and WebSocket connections are not fetches, so COEP does not
  apply to them (checked below).

## Consequences

- **Test:** CI's `web isolation and sign-in (headless Chrome)` job (optional) runs
  `scripts/web-coi.mjs` on every code PR. It opens the packaged `/play/`
  and the threaded spike from a server that sends no headers, then from one
  that does. It checks `crossOriginIsolated`, `SharedArrayBuffer`, the
  client's first frame and the spike's worker pool. After each Pages deploy
  the docs workflow runs the play case against the live site.
- **To move to B** (one PR once the account exists): a Pages project, a
  `CLOUDFLARE_API_TOKEN` secret, a deploy step in `docs.yml` that copies
  `tools/deploy/web/_headers` to the site root, and the playtest links.
- **Follow-ups:**
  - Content-hashed file names with `Cache-Control: immutable` (B or C): done,
    see [Caching](../guides/running-web-and-native.md#caching).
  - `fate.pak` (spec 07b §11): done, see the
    [asset pack](../specs/asset-pack.md).

## Evidence

Measured on an M1 Pro, 2026-12-29, headless Chromium (Playwright's headless
shell 1259), WebGPU. "Local" is `scripts/web-coi.mjs --root`. That serves
main's CI build (`fate-client-web` from 8df02a5, packaged by
`scripts/web-play-package.sh`) with no isolation headers, as Pages does,
throttled to 50 Mbps with 20 ms per request.

**Download size of the core wasm** (`fate_client_web_bg.wasm`, 8df02a5; MB
here are 2^20 bytes, as `scripts/ci/wasm-size.sh` reports them, which now
adds the brotli column to CI's summary):

| Encoding | Size | Share of the 8 MB budget |
| --- | --- | --- |
| Raw | 19.33 MB | |
| gzip, as Pages sends it | 6.83 MB | 85% |
| gzip -9 | 6.75 MB | 84% |
| brotli -q 11 | 4.65 MB | 58% |

**Cold load to the title menu at 50 Mbps** (the playtest build's first
frame is its title menu; 5 cold visits each, local, throttled):

| Host as served | Encoding | Isolated | Reloads | First frame, median (range) | Bytes sent by then, median |
| --- | --- | --- | --- | --- | --- |
| No headers (A: Pages and the worker) | gzip | 5 of 5 | 1 | 2.08 s (2.04–2.84) | 8.94 MB |
| No headers, brotli | brotli | 5 of 5 | 1 | 1.71 s (1.67–2.12) | 7.27 MB |
| Headers sent (B or C) | gzip | 5 of 5 | 0 | 2.43 s (2.12–2.51) | |

All are under the 5 s budget. The run with headers was not faster than the
one with the worker's reload: the reload costs one small HTML fetch, since
the wasm is only fetched after it, and the spread between runs is larger
than that. The live site, unthrottled on the dev Mac's connection, reached
its first frame in 1.0 to 3.8 s over 10 cold visits.

```vegalite
{"width": "container", "height": 160,
 "title": "Cold load to the title menu at 50 Mbps (median of 5; budget 5 s)",
 "data": {"values": [
   {"host": "Pages + worker, gzip", "s": 2.08},
   {"host": "Pages + worker, brotli", "s": 1.71},
   {"host": "Headers sent, gzip", "s": 2.43}
 ]},
 "layer": [
   {"mark": {"type": "bar", "tooltip": true},
    "encoding": {"y": {"field": "host", "type": "nominal", "title": null},
                 "x": {"field": "s", "type": "quantitative", "title": "seconds", "scale": {"domain": [0, 5]}}}},
   {"mark": {"type": "rule", "color": "#a3261d", "strokeDash": [4, 3]},
    "encoding": {"x": {"datum": 5}}}
 ]}
```

**Isolation on a cold visit** (the page's first load in a new browser):

| Page code | Host | Cold visits | Isolated |
| --- | --- | --- | --- |
| FATE-116 (reload after `register()`) | live Pages | 11 | 10 |
| FATE-116 | local, no headers | 26 | 25 |
| This ADR (reload after `ready`) | local, no headers | 26 | 26 |
| This ADR | local, headers sent | 5 | 5, no reload |

**The threaded spike under the service worker** (mt-simd, `threads.html`,
no headers sent): pool of 6 workers, meshing 64 chunks in 51.5 ms against
242.6 ms on one thread (4.7×), so `SharedArrayBuffer` and wasm-bindgen-rayon
work through `coi-sw.js` as they do with real headers.

**The browser network worker under the service worker** (FATE-55's probe
from PR 221 at 1d38874, served by `devserve.py --no-isolation` with
`coi.js` imported first, against `fate-dev-server`; PR 221's own three
cases):

| Case | Transport | Connect | Snapshots | Entities | Isolated, worker in control |
| --- | --- | --- | --- | --- | --- |
| Pinned certificate hash | WebTransport | 53 ms | 62 | 30 | yes, yes |
| WebTransport hidden | WebSocket | 9 ms | 61 | 30 | yes, yes |
| QUIC never answers | WebSocket | 3,014 ms (≤ 3.5 s) | 60 | 30 | yes, yes |

The SharedArrayBuffer rings work with the worker's headers, and COEP
`require-corp` does not block WebTransport or the WebSocket fallback.
